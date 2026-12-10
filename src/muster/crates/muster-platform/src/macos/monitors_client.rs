//! musterd's side of the monitors helper, `muster-panel --monitors`
//! (ADR 0432): it starts the helper, matches replies to requests, pings the
//! helper's main thread, and turns answers into the values
//! `muster-monitors` decides with. The protocol is
//! [`crate::monitors_wire`]; the helper is [`super::monitors_helper`].
//!
//! This client keeps no display state and makes no decision: musterd's
//! monitors actor (slice S12, part 2) owns supervision (when to ping, when to
//! kill and restart), the controller, the quiet rules and the restore
//! record. What the client guarantees:
//!
//! - every call ends: with the helper's answer, [`CallError::Gone`] when the
//!   helper's stdout closes, or [`CallError::Timeout`] after the operation's
//!   own deadline ([`Op::deadline`]) plus a margin. A DDC call also waits
//!   for the DDC calls queued ahead of it on the helper's one worker;
//! - [`MonitorsClient::ping`] is answered by the helper's main thread and
//!   fails after [`PING_DEADLINE`];
//! - [`MonitorsClient::stop`] closes stdin and kills the helper if it has
//!   not exited after [`STOP_GRACE`] (desk-and-displays §7.4);
//! - every DDC/I2C transaction the helper reports is written to musterd's
//!   log (target `muster_platform::monitors::ddc`) and passed on as
//!   [`Notice::Ddc`].

use std::collections::HashMap;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use muster_monitors::control::{Method, Write, WriteResult};
use muster_monitors::restore::{Hardware, Written};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};

use crate::monitors_wire::{
    Body, Event, EventLine, FLAG, Line, Op, PING_DEADLINE, PROTOCOL, READY_DEADLINE, Read, Request,
    STOP_GRACE, Value, decode_line, encode, write_result, written,
};
pub use crate::monitors_wire::{
    CONFIGURATION_PING_DEADLINE, CallError, Configuration, DdcRecord, Display, PING_INTERVAL,
    Refusal, Wrote,
};

/// How long past an operation's own deadline the client still waits for
/// the helper's answer.
pub const CALL_MARGIN: Duration = Duration::from_secs(1);

/// Log target of the DDC transaction log.
pub const DDC_LOG_TARGET: &str = "muster_platform::monitors::ddc";

/// What the helper says when it started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ready {
    pub pid: u32,
    /// The reconfiguration callback is registered.
    pub watching: bool,
    /// DisplayServices could be loaded.
    pub display_services: bool,
    /// The IOAVService I2C calls could be loaded.
    pub ddc: bool,
    /// The display configuration call could be found (ADR 0434).
    pub configuration: bool,
}

/// What the helper reports on its own, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    /// The reconfiguration callback fired. Read the list again once
    /// `muster_monitors::inventory::Coalescer` says so, if
    /// `muster_monitors::inventory::interesting(flags)`.
    Reconfigured { display: u32, flags: u32 },
    /// One DDC/I2C transaction (already in musterd's log).
    Ddc(DdcRecord),
    /// The helper is stopping in order; `watching` is false once its
    /// callback is removed.
    Stopped { watching: bool },
    /// The helper's stdout closed: it exited or was killed. Every call
    /// still waiting ended with [`CallError::Gone`]. Without a
    /// [`Notice::Stopped`] before it, the helper crashed.
    Exited,
}

/// Why the helper could not be started.
#[derive(Debug)]
pub enum StartError {
    Spawn(std::io::Error),
    /// No `Ready` within [`READY_DEADLINE`].
    NotReady,
    /// The helper speaks another protocol version.
    Protocol(u32),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::Spawn(error) => write!(f, "could not start the monitors helper: {error}"),
            StartError::NotReady => f.write_str("the monitors helper did not become ready"),
            StartError::Protocol(version) => write!(
                f,
                "the monitors helper speaks protocol {version}, not {PROTOCOL}"
            ),
        }
    }
}

impl std::error::Error for StartError {}

/// A running monitors helper.
pub struct MonitorsClient {
    child: tokio::sync::Mutex<Child>,
    stdin: tokio::sync::Mutex<Option<ChildStdin>>,
    calls: Arc<Calls>,
    next_id: AtomicU64,
    ready: Ready,
}

/// Calls waiting for their reply.
#[derive(Default)]
struct Calls {
    waiting: Mutex<Waiting>,
    /// DDC calls sent and not answered, for the deadline of the next one.
    ddc_outstanding: AtomicUsize,
}

#[derive(Default)]
struct Waiting {
    replies: HashMap<u64, oneshot::Sender<Body>>,
    gone: bool,
}

impl Calls {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answer(&self, id: u64, body: Body) {
        if let Some(reply) = self.lock().replies.remove(&id) {
            let _ = reply.send(body);
        }
    }

    /// The helper's stdout closed: every waiting call ends with `Gone`.
    fn gone(&self) {
        let mut waiting = self.lock();
        waiting.gone = true;
        waiting.replies.clear();
    }
}

/// Forgets a call when it ends, however it ends.
struct Pending<'a> {
    calls: &'a Calls,
    id: u64,
    ddc: bool,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.calls.lock().replies.remove(&self.id);
        if self.ddc {
            self.calls.ddc_outstanding.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

impl MonitorsClient {
    /// Starts `helper --monitors` and waits for it to be ready. The notices
    /// arrive on the returned receiver until [`Notice::Exited`].
    pub async fn spawn(
        helper: &Path,
    ) -> Result<(MonitorsClient, mpsc::UnboundedReceiver<Notice>), StartError> {
        let mut command = Command::new(helper);
        command.arg(FLAG);
        MonitorsClient::start(command).await
    }

    /// Starts `command` as the helper: the real one, or a stand-in in tests.
    /// Its stdin and stdout are taken; stderr is inherited.
    pub async fn start(
        mut command: Command,
    ) -> Result<(MonitorsClient, mpsc::UnboundedReceiver<Notice>), StartError> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command.spawn().map_err(StartError::Spawn)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.start_kill();
            return Err(StartError::Spawn(std::io::Error::other("no pipes")));
        };
        let calls = Arc::new(Calls::default());
        let (notices, receiver) = mpsc::unbounded_channel();
        let (ready_sender, ready) = oneshot::channel();
        tokio::spawn(read_lines(
            stdout,
            Arc::clone(&calls),
            notices,
            ready_sender,
        ));
        let ready = match tokio::time::timeout(READY_DEADLINE, ready).await {
            Ok(Ok((protocol, _))) if protocol != PROTOCOL => Err(StartError::Protocol(protocol)),
            Ok(Ok((_, ready))) => Ok(ready),
            Ok(Err(_)) | Err(_) => Err(StartError::NotReady),
        };
        let ready = match ready {
            Ok(ready) => ready,
            Err(error) => {
                let _ = child.start_kill();
                let _ = child.wait().await;
                return Err(error);
            }
        };
        Ok((
            MonitorsClient {
                child: tokio::sync::Mutex::new(child),
                stdin: tokio::sync::Mutex::new(Some(stdin)),
                calls,
                next_id: AtomicU64::new(0),
                ready,
            },
            receiver,
        ))
    }

    pub fn ready(&self) -> Ready {
        self.ready
    }

    /// Echoed by the helper's main thread. Returns the round trip, or
    /// [`CallError::Timeout`] after [`PING_DEADLINE`]: the main thread is
    /// stuck, and musterd kills the helper (desk-and-displays §7.2).
    pub async fn ping(&self) -> Result<Duration, CallError> {
        let started = Instant::now();
        match self.call_within(Op::Ping, PING_DEADLINE).await? {
            Body::Pong => Ok(started.elapsed()),
            other => Err(unexpected(&other)),
        }
    }

    /// Every online display, with DisplayServices levels read again. Sends
    /// no DDC request. Feed it to `Inventory::replace` (records),
    /// `Controller::attach` (caps), `Controller::observed` (levels) and
    /// `Quiet::signal` (screens).
    pub async fn list(&self) -> Result<Vec<Display>, CallError> {
        match self.call(Op::List).await? {
            Body::Displays(displays) => Ok(displays
                .into_iter()
                .filter(|display| muster_monitors::valid_uuid(&display.uuid))
                .collect()),
            other => Err(unexpected(&other)),
        }
    }

    /// One display's level by `method`. A DDC read sends DDC traffic: ask
    /// `Controller::ddc_read` first, and bracket it with `ddc_started` and
    /// `ddc_finished`.
    pub async fn read(&self, uuid: &str, method: Method) -> Result<Read, CallError> {
        let op = Op::Read {
            uuid: uuid.to_owned(),
            method,
        };
        match self.call(op).await? {
            Body::Read(read) if read_matches(read, method) => Ok(read),
            Body::Failed(failure) => Err(CallError::Failed(failure)),
            Body::Refused(refusal) => Err(CallError::Refused(refusal)),
            other => Err(unexpected(&other)),
        }
    }

    /// A run's `Step::ReadHardware(method)`.
    pub async fn read_hardware(&self, uuid: &str, method: Method) -> Result<Hardware, CallError> {
        let read = self.read(uuid, method).await?;
        read.hardware()
            .ok_or_else(|| CallError::Protocol(format!("{read:?} is no hardware level")))
    }

    /// A run's `Step::ReadGamma`: the software scale in effect.
    pub async fn read_gamma(&self, uuid: &str) -> Result<f32, CallError> {
        Ok(self.read(uuid, Method::Gamma).await?.level())
    }

    /// Sets `value` on `uuid`, read back when `verify`.
    pub async fn set(&self, uuid: &str, value: Value, verify: bool) -> Result<Body, CallError> {
        let op = Op::Write {
            uuid: uuid.to_owned(),
            value,
            verify,
        };
        match self.call(op).await? {
            body @ (Body::Wrote { .. } | Body::Failed(_) | Body::Refused(_)) => Ok(body),
            other => Err(unexpected(&other)),
        }
    }

    /// A controller [`Write`], answered for `Controller::finished`.
    pub async fn write(&self, write: &Write) -> WriteResult {
        write_result(
            self.set(&write.uuid, Value::of_write(write), write.verify)
                .await,
        )
    }

    /// A run's `Step::WriteHardware`, answered for `Answer::Written`.
    pub async fn write_hardware(&self, uuid: &str, hardware: Hardware) -> Written {
        written(self.set(uuid, Value::of_hardware(hardware), true).await)
    }

    /// Disconnects or reconnects a display (ADR 0434). The helper's main
    /// thread runs the last-display guard and the call in one turn and may
    /// stay busy for seconds: while this is in flight, musterd allows
    /// [`CONFIGURATION_PING_DEADLINE`] for a ping's echo. Read the answer
    /// with [`crate::monitors_wire::configured`].
    pub async fn configure(&self, configuration: &Configuration) -> Result<Body, CallError> {
        match self.call(Op::Configure(configuration.clone())).await? {
            body @ (Body::Configured { .. } | Body::NotConfigured { .. } | Body::Refused(_)) => {
                Ok(body)
            }
            other => Err(unexpected(&other)),
        }
    }

    /// A run's `Step::WriteGamma`, answered for `Answer::Written`.
    pub async fn write_gamma(&self, uuid: &str, scale: f32) -> Written {
        written(self.set(uuid, Value::Gamma(scale), true).await)
    }

    /// Stops the helper: closes its stdin, then kills it if it has not
    /// exited after [`STOP_GRACE`]. Returns once it has exited.
    pub async fn stop(&self) -> Option<ExitStatus> {
        drop(self.stdin.lock().await.take());
        let mut child = self.child.lock().await;
        match tokio::time::timeout(STOP_GRACE, child.wait()).await {
            Ok(status) => status.ok(),
            Err(_) => {
                let _ = child.start_kill();
                child.wait().await.ok()
            }
        }
    }

    /// Kills the helper at once (a missed ping) and waits for it to exit.
    pub async fn kill(&self) -> Option<ExitStatus> {
        drop(self.stdin.lock().await.take());
        let mut child = self.child.lock().await;
        let _ = child.start_kill();
        child.wait().await.ok()
    }

    async fn call(&self, op: Op) -> Result<Body, CallError> {
        let ahead = if op.uses_ddc() {
            self.calls.ddc_outstanding.load(Ordering::Acquire)
        } else {
            0
        };
        let ahead = u32::try_from(ahead).unwrap_or(u32::MAX).saturating_add(1);
        let limit = op.deadline().saturating_mul(ahead) + CALL_MARGIN;
        self.call_within(op, limit).await
    }

    async fn call_within(&self, op: Op, limit: Duration) -> Result<Body, CallError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let ddc = op.uses_ddc();
        let (reply, answer) = oneshot::channel();
        {
            let mut waiting = self.calls.lock();
            if waiting.gone {
                return Err(CallError::Gone);
            }
            waiting.replies.insert(id, reply);
        }
        if ddc {
            self.calls.ddc_outstanding.fetch_add(1, Ordering::AcqRel);
        }
        let _pending = Pending {
            calls: &self.calls,
            id,
            ddc,
        };
        let line = encode(&Request { id, op });
        {
            let mut stdin = self.stdin.lock().await;
            let Some(pipe) = stdin.as_mut() else {
                return Err(CallError::Gone);
            };
            if pipe.write_all(&line).await.is_err() || pipe.flush().await.is_err() {
                return Err(CallError::Gone);
            }
        }
        match tokio::time::timeout(limit, answer).await {
            Ok(Ok(body)) => Ok(body),
            Ok(Err(_)) => Err(CallError::Gone),
            Err(_) => Err(CallError::Timeout),
        }
    }
}

fn read_matches(read: Read, method: Method) -> bool {
    matches!(
        (read, method),
        (Read::DisplayServices(_), Method::DisplayServices)
            | (Read::Ddc { .. }, Method::Ddc)
            | (Read::Gamma(_), Method::Gamma)
    )
}

fn unexpected(body: &Body) -> CallError {
    CallError::Protocol(format!("unexpected reply {body:?}"))
}

/// Reads the helper's stdout until it closes.
async fn read_lines(
    stdout: ChildStdout,
    calls: Arc<Calls>,
    notices: mpsc::UnboundedSender<Notice>,
    ready: oneshot::Sender<(u32, Ready)>,
) {
    let mut ready = Some(ready);
    let mut lines = BufReader::new(stdout).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let event = match decode_line(&line) {
            Ok(Line::Reply(reply)) => {
                calls.answer(reply.id, reply.body);
                continue;
            }
            Ok(Line::Event(EventLine { event })) => event,
            Err(error) => {
                log::warn!("monitors helper: unreadable line ({error})");
                continue;
            }
        };
        let notice = match event {
            Event::Ready {
                protocol,
                pid,
                watching,
                display_services,
                ddc,
                configuration,
            } => {
                if let Some(ready) = ready.take() {
                    let _ = ready.send((
                        protocol,
                        Ready {
                            pid,
                            watching,
                            display_services,
                            ddc,
                            configuration,
                        },
                    ));
                }
                continue;
            }
            Event::Reconfigured { display, flags } => Notice::Reconfigured { display, flags },
            Event::Ddc(record) => {
                log::info!(target: DDC_LOG_TARGET, "{record}");
                Notice::Ddc(record)
            }
            Event::Stopped { watching } => Notice::Stopped { watching },
        };
        let _ = notices.send(notice);
    }
    calls.gone();
    let _ = notices.send(Notice::Exited);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in helper: a shell script that announces itself and then
    /// does what `script` says with the requests on its stdin.
    async fn stand_in(script: &str) -> (MonitorsClient, mpsc::UnboundedReceiver<Notice>) {
        let ready = r#"{"event":{"ready":{"protocol":3,"pid":1,"watching":true,"display_services":true,"ddc":false,"configuration":true}}}"#;
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg(format!("echo '{ready}'; {script}"));
        MonitorsClient::start(command).await.unwrap()
    }

    #[tokio::test]
    async fn replies_are_matched_to_their_calls() {
        // Answers each request with a pong carrying its id.
        let (client, _notices) = stand_in(
            r#"while read -r line; do id=${line#*\"id\":}; id=${id%%,*}; echo "{\"id\":$id,\"body\":\"pong\"}"; done"#,
        )
        .await;
        assert!(client.ready().watching && client.ready().configuration);
        assert!(client.ping().await.unwrap() < PING_DEADLINE);
        assert!(client.ping().await.is_ok());
        client.stop().await;
        assert_eq!(client.ping().await, Err(CallError::Gone));
    }

    #[tokio::test]
    async fn a_stuck_main_thread_misses_the_ping_and_a_dead_helper_ends_every_call() {
        // Reads requests and never answers.
        let (client, mut notices) = stand_in("while read -r line; do :; done").await;
        let started = Instant::now();
        assert_eq!(client.ping().await, Err(CallError::Timeout));
        let waited = started.elapsed();
        assert!(waited >= PING_DEADLINE && waited < PING_DEADLINE + Duration::from_secs(1));

        let client = Arc::new(client);
        let waiting = {
            let client = Arc::clone(&client);
            tokio::spawn(async move { client.list().await })
        };
        tokio::time::sleep(Duration::from_millis(100)).await;
        client.kill().await;
        assert_eq!(waiting.await.unwrap(), Err(CallError::Gone));
        // Killed, so no orderly stop came first.
        assert_eq!(notices.recv().await, Some(Notice::Exited));
    }

    #[tokio::test]
    async fn a_helper_that_never_says_ready_is_not_started() {
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg("echo '{\"event\":{\"ready\":{\"protocol\":99,\"pid\":1,\"watching\":true,\"display_services\":true,\"ddc\":true}}}'; exec sleep 30");
        assert!(matches!(
            MonitorsClient::start(command).await,
            Err(StartError::Protocol(99))
        ));
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg("exit 0");
        assert!(matches!(
            MonitorsClient::start(command).await,
            Err(StartError::NotReady)
        ));
    }

    #[tokio::test]
    async fn ddc_records_and_reconfigurations_arrive_as_notices() {
        let (client, mut notices) = stand_in(concat!(
            r#"echo '{"event":{"reconfigured":{"display":5,"flags":16}}}'; "#,
            r#"echo '{"event":{"ddc":{"mono_ms":1,"unix_ms":2,"uuid":"0E000000-0000-4000-8000-0000000000E1","transfer":"write","request":"get","result":"sent"}}}'; "#,
            r#"echo '{"event":{"stopped":{"watching":false}}}'"#,
        ))
        .await;
        assert_eq!(
            notices.recv().await,
            Some(Notice::Reconfigured {
                display: 5,
                flags: 16
            })
        );
        assert!(matches!(notices.recv().await, Some(Notice::Ddc(record)) if record.mono_ms == 1));
        assert_eq!(
            notices.recv().await,
            Some(Notice::Stopped { watching: false })
        );
        assert_eq!(notices.recv().await, Some(Notice::Exited));
        client.stop().await;
    }
}
