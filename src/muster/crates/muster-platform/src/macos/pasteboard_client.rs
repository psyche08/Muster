//! musterd's side of the desk pasteboard helper, `muster-panel
//! --desk-pasteboard` (ADR 0431): it starts the helper, polls the board's
//! change count, reads a changed board, writes clips from other Macs, and
//! turns what it reads into the copies this Mac sends. The protocol is
//! [`crate::pasteboard_wire`]; the helper is [`super::pasteboard`].
//!
//! Everything here runs on musterd's tokio runtime, never on its main
//! thread (ADR 0164), and never touches the pasteboard: the helper does, on
//! its own main thread. Which copies are sent, and that a remote write is
//! never sent back, is `muster_desk::clipboard::Watcher`'s. What the client
//! guarantees:
//!
//! - it asks for the change count every [`POLL_INTERVAL`] and reads the
//!   board only when it changed and reading is on; a new copy arrives as
//!   [`Notice::Copied`]. Reading starts off, and musterd turns it on with
//!   [`PasteboardClient::set_reading`] only while a copy could be sent
//!   (desk-and-displays §6.3). While it is off the board is never read, and
//!   a copy made then is never reported later;
//! - a clip written with [`PasteboardClient::apply`] carries the remote
//!   marker, and the change count after the write is taken as seen, so it is
//!   never reported as a copy;
//! - every call ends within [`DEADLINE`]. A call past it means a pasteboard
//!   owner stalled the helper's main thread: the helper is killed,
//!   [`Notice::Stalled`] is sent if there is room, and every call ends with
//!   [`CallError::Gone`] from then on (desk-and-displays §10). Input never
//!   waits on any of it;
//! - [`Notice::Exited`] follows when the helper's stdout closes, however the
//!   helper ended;
//! - [`PasteboardClient::stop`] closes stdin and kills the helper if it has
//!   not exited after [`STOP_GRACE`]. Dropping the client kills it.
//!
//! When to run the helper (`muster_desk::clipboard::helper_wanted`) and
//! where a copy goes (`SendGate`) are musterd's decisions.

use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use muster_desk::clipboard::{Clip, ClipError, Watcher};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{Mutex, mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::Instant;

pub use crate::pasteboard_wire::{DEADLINE, POLL_INTERVAL, STOP_GRACE};
use crate::pasteboard_wire::{
    FLAG, MAX_FRAME, Op, PROTOCOL, READY_DEADLINE, Reply, Request, decode_reply, encode_request,
    frame_len,
};

/// Notices waiting for musterd. A full queue holds the poller back, so
/// copies never pile up.
const NOTICES: usize = 8;

/// What the helper says when it started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ready {
    pub pid: u32,
}

/// What the client reports on its own, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// The person copied something this desk sends: a new copy, never a
    /// remote write, checked by `Clip::check`.
    Copied(Clip),
    /// A call missed [`DEADLINE`] and the helper was killed. Abort the
    /// transfer it was for; [`Notice::Exited`] follows.
    Stalled,
    /// The helper's stdout closed: it exited or was killed. Every call
    /// ends with [`CallError::Gone`] from now on.
    Exited,
}

/// Why a call did not get its answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallError {
    /// The helper is gone, or a call before this one left the pipe
    /// unusable.
    Gone,
    /// No answer within [`DEADLINE`]; the helper was killed.
    Timeout,
    /// An answer of the wrong kind.
    Protocol(String),
    /// A clip a desk does not apply.
    Invalid(ClipError),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CallError::Gone => f.write_str("the pasteboard helper is gone"),
            CallError::Timeout => f.write_str("the pasteboard helper did not answer in time"),
            CallError::Protocol(what) => write!(f, "the pasteboard helper answered {what}"),
            CallError::Invalid(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for CallError {}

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
            StartError::Spawn(error) => {
                write!(f, "could not start the pasteboard helper: {error}")
            }
            StartError::NotReady => f.write_str("the pasteboard helper did not become ready"),
            StartError::Protocol(version) => write!(
                f,
                "the pasteboard helper speaks protocol {version}, not {PROTOCOL}"
            ),
        }
    }
}

impl std::error::Error for StartError {}

/// A running pasteboard helper.
pub struct PasteboardClient {
    inner: Arc<Inner>,
    poller: JoinHandle<()>,
    ready: Ready,
}

struct Inner {
    child: Mutex<Child>,
    /// Held for a whole call, and for a whole poll: one request at a time,
    /// and the watcher sees every write before the next read.
    pipe: Mutex<Pipe>,
    notices: mpsc::Sender<Notice>,
    /// Whether a changed board is read; the poller hands it to the watcher.
    reading: AtomicBool,
}

struct Pipe {
    stdin: Option<ChildStdin>,
    replies: mpsc::UnboundedReceiver<Reply>,
    watcher: Watcher,
    next_id: u64,
    /// A request may be half written, or the helper was killed: no call
    /// can use the pipe again.
    broken: bool,
}

impl PasteboardClient {
    /// Starts `helper --desk-pasteboard` on the general pasteboard and waits
    /// for it to be ready. The notices arrive on the returned receiver until
    /// [`Notice::Exited`].
    pub async fn spawn(
        helper: &Path,
    ) -> Result<(PasteboardClient, mpsc::Receiver<Notice>), StartError> {
        let mut command = Command::new(helper);
        command.arg(FLAG);
        PasteboardClient::start(command).await
    }

    /// Starts `command` as the helper: the real one, on another board in
    /// tests, or a stand-in. Its stdin and stdout are taken; stderr is
    /// inherited.
    pub async fn start(
        mut command: Command,
    ) -> Result<(PasteboardClient, mpsc::Receiver<Notice>), StartError> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command.spawn().map_err(StartError::Spawn)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.start_kill();
            return Err(StartError::Spawn(std::io::Error::other("no pipes")));
        };
        let (notices, receiver) = mpsc::channel(NOTICES);
        let (replies_sender, replies) = mpsc::unbounded_channel();
        let (ready_sender, ready) = oneshot::channel();
        tokio::spawn(read_replies(
            stdout,
            replies_sender,
            ready_sender,
            notices.clone(),
        ));
        let ready = match tokio::time::timeout(READY_DEADLINE, ready).await {
            Ok(Ok((protocol, ..))) if protocol != PROTOCOL => Err(StartError::Protocol(protocol)),
            Ok(Ok((_, pid, change))) => Ok((Ready { pid }, change)),
            Ok(Err(_)) | Err(_) => Err(StartError::NotReady),
        };
        let (ready, change) = match ready {
            Ok(ready) => ready,
            Err(error) => {
                let _ = child.start_kill();
                let _ = child.wait().await;
                return Err(error);
            }
        };
        // What is on the board when the helper starts is no copy, and
        // nothing is read until musterd turns reading on.
        let mut watcher = Watcher::new(change);
        watcher.set_reading(false);
        let inner = Arc::new(Inner {
            child: Mutex::new(child),
            pipe: Mutex::new(Pipe {
                stdin: Some(stdin),
                replies,
                watcher,
                next_id: 0,
                broken: false,
            }),
            notices,
            reading: AtomicBool::new(false),
        });
        let poller = tokio::spawn(poll(Arc::clone(&inner)));
        Ok((
            PasteboardClient {
                inner,
                poller,
                ready,
            },
            receiver,
        ))
    }

    pub fn ready(&self) -> Ready {
        self.ready
    }

    /// Turns reading on or off; it starts off. While it is off the helper
    /// is asked for the change count alone, and a copy made then is never
    /// reported, not even once reading is back on.
    pub fn set_reading(&self, reading: bool) {
        self.inner.reading.store(reading, Ordering::Relaxed);
    }

    /// Whether a copy made now would be reported: reading is on, and the
    /// board was polled since it turned on.
    pub async fn reading(&self) -> bool {
        self.inner.pipe.lock().await.watcher.reading()
    }

    /// Writes a clip received from another Mac to the board, with the
    /// remote marker. `Ok(false)` if the board refused it. The watcher takes
    /// the write as seen, so it is never reported as a copy.
    pub async fn apply(&self, clip: &Clip) -> Result<bool, CallError> {
        clip.check().map_err(CallError::Invalid)?;
        let mut pipe = self.inner.pipe.lock().await;
        match self.inner.call(&mut pipe, Op::Write(clip.clone())).await? {
            Reply::Wrote { ok, change, .. } => {
                pipe.watcher.wrote(clip, ok, change);
                Ok(ok)
            }
            other => Err(unexpected(&other)),
        }
    }

    /// Copies reported and clips applied so far.
    pub async fn counts(&self) -> (u64, u64) {
        let pipe = self.inner.pipe.lock().await;
        (pipe.watcher.copied(), pipe.watcher.applied())
    }

    /// Stops the helper: stops polling, closes its stdin, then kills it if
    /// it has not exited after [`STOP_GRACE`]. Returns once it has exited.
    pub async fn stop(&self) -> Option<ExitStatus> {
        self.poller.abort();
        if let Ok(mut pipe) = tokio::time::timeout(STOP_GRACE, self.inner.pipe.lock()).await {
            pipe.stdin = None;
            pipe.broken = true;
        }
        let mut child = self.inner.child.lock().await;
        match tokio::time::timeout(STOP_GRACE, child.wait()).await {
            Ok(status) => status.ok(),
            Err(_) => {
                let _ = child.start_kill();
                child.wait().await.ok()
            }
        }
    }

    /// Kills the helper at once and waits for it to exit.
    pub async fn kill(&self) -> Option<ExitStatus> {
        self.poller.abort();
        let mut child = self.inner.child.lock().await;
        let _ = child.start_kill();
        child.wait().await.ok()
    }
}

impl Drop for PasteboardClient {
    fn drop(&mut self) {
        // The poller holds the last other reference; once it is gone the
        // child is dropped, and killed.
        self.poller.abort();
    }
}

impl Inner {
    /// One request and its reply, within [`DEADLINE`].
    async fn call(&self, pipe: &mut Pipe, op: Op) -> Result<Reply, CallError> {
        if pipe.broken {
            return Err(CallError::Gone);
        }
        pipe.next_id += 1;
        let id = pipe.next_id;
        let frame = encode_request(&Request { id, op });
        let deadline = Instant::now() + DEADLINE;
        // Until the request is whole on the pipe: a call dropped half-way
        // leaves a torn frame behind.
        pipe.broken = true;
        let Some(stdin) = pipe.stdin.as_mut() else {
            return Err(CallError::Gone);
        };
        let written = async {
            stdin.write_all(&frame).await?;
            stdin.flush().await
        };
        match tokio::time::timeout_at(deadline, written).await {
            Ok(Ok(())) => pipe.broken = false,
            Ok(Err(_)) => return Err(CallError::Gone),
            Err(_) => {
                self.stalled().await;
                return Err(CallError::Timeout);
            }
        }
        loop {
            match tokio::time::timeout_at(deadline, pipe.replies.recv()).await {
                Ok(Some(reply)) if reply.id() == Some(id) => return Ok(reply),
                // The answer to a call that was dropped while it waited.
                Ok(Some(_)) => {}
                Ok(None) => {
                    pipe.broken = true;
                    return Err(CallError::Gone);
                }
                Err(_) => {
                    pipe.broken = true;
                    self.stalled().await;
                    return Err(CallError::Timeout);
                }
            }
        }
    }

    /// The helper's main thread is stuck: kill it.
    async fn stalled(&self) {
        log::warn!("pasteboard helper: a call missed its deadline; killing the helper");
        let _ = self.notices.try_send(Notice::Stalled);
        let _ = self.child.lock().await.start_kill();
    }
}

/// Polls the change count and reads the board when it changed and reading
/// is on, until the helper is gone or nobody listens.
async fn poll(inner: Arc<Inner>) {
    let mut tick = tokio::time::interval(POLL_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let copied = {
            let mut pipe = inner.pipe.lock().await;
            match poll_once(&inner, &mut pipe).await {
                Ok(copied) => copied,
                Err(error) => {
                    log::debug!("pasteboard helper: polling ends ({error})");
                    return;
                }
            }
        };
        if let Some(clip) = copied
            && inner.notices.send(Notice::Copied(clip)).await.is_err()
        {
            return;
        }
    }
}

async fn poll_once(inner: &Inner, pipe: &mut Pipe) -> Result<Option<Clip>, CallError> {
    let change = match inner.call(pipe, Op::Count).await? {
        Reply::Count { change, .. } => change,
        other => return Err(unexpected(&other)),
    };
    pipe.watcher
        .set_reading(inner.reading.load(Ordering::Relaxed));
    if !pipe.watcher.changed(change) {
        return Ok(None);
    }
    match inner.call(pipe, Op::Read).await? {
        Reply::Read { read, .. } => Ok(pipe.watcher.read(read)),
        other => Err(unexpected(&other)),
    }
}

fn unexpected(reply: &Reply) -> CallError {
    CallError::Protocol(format!("{reply:?}"))
}

/// Reads the helper's stdout until it closes or says something that is not
/// this protocol.
async fn read_replies(
    stdout: ChildStdout,
    replies: mpsc::UnboundedSender<Reply>,
    ready: oneshot::Sender<(u32, u32, i64)>,
    notices: mpsc::Sender<Notice>,
) {
    let mut ready = Some(ready);
    let mut stdout = BufReader::new(stdout);
    loop {
        let reply = match read_reply(&mut stdout).await {
            Ok(Some(reply)) => reply,
            Ok(None) => break,
            Err(error) => {
                log::warn!("pasteboard helper: unreadable reply ({error})");
                break;
            }
        };
        match reply {
            Reply::Ready {
                protocol,
                pid,
                change,
            } => {
                if let Some(ready) = ready.take() {
                    let _ = ready.send((protocol, pid, change));
                }
            }
            reply => {
                if replies.send(reply).is_err() {
                    break;
                }
            }
        }
    }
    // Every waiting call ends with `Gone` before `Exited` is reported.
    drop(replies);
    let _ = notices.send(Notice::Exited).await;
}

async fn read_reply(stdout: &mut BufReader<ChildStdout>) -> std::io::Result<Option<Reply>> {
    let mut prefix = [0u8; 4];
    match stdout.read_exact(&mut prefix).await {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let len = frame_len(prefix)?;
    debug_assert!(len <= MAX_FRAME);
    let mut body = vec![0u8; len];
    stdout.read_exact(&mut body).await?;
    Ok(Some(decode_reply(&body)?))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// A stand-in helper: announces itself, then runs `script`.
    fn stand_in(script: &str) -> Command {
        // The Ready frame: a 17-byte body, tag 0x80, protocol 1, pid 1,
        // change count 0.
        let ready =
            r"\000\000\000\021\200\000\000\000\001\000\000\000\001\000\000\000\000\000\000\000\000";
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(format!("/usr/bin/printf '{ready}'; {script}"));
        command
    }

    #[tokio::test]
    async fn a_helper_that_never_says_ready_is_not_started() {
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg("exit 0");
        assert!(matches!(
            PasteboardClient::start(command).await,
            Err(StartError::NotReady)
        ));
        let mut command = Command::new("/bin/sh");
        // Protocol 9.
        command.arg("-c").arg(
            r"/usr/bin/printf '\000\000\000\021\200\000\000\000\011\000\000\000\001\000\000\000\000\000\000\000\000'; exec sleep 30",
        );
        assert!(matches!(
            PasteboardClient::start(command).await,
            Err(StartError::Protocol(9))
        ));
    }

    #[tokio::test]
    async fn a_stalled_helper_is_killed_and_every_call_ends() {
        // Announces itself, then never answers.
        let started = Instant::now();
        let (client, mut notices) = PasteboardClient::start(stand_in("exec sleep 30"))
            .await
            .unwrap();
        assert_eq!(client.ready(), Ready { pid: 1 });
        // The first poll's count call misses its deadline.
        assert_eq!(notices.recv().await, Some(Notice::Stalled));
        let waited = started.elapsed();
        assert!(waited >= DEADLINE && waited < DEADLINE + Duration::from_secs(1));
        assert_eq!(notices.recv().await, Some(Notice::Exited));
        assert_eq!(
            client.apply(&Clip::text("late")).await,
            Err(CallError::Gone)
        );
        // A clip a desk never applies is refused before any call.
        let empty = Clip::default();
        assert!(matches!(
            client.apply(&empty).await,
            Err(CallError::Invalid(_))
        ));
        client.stop().await;
    }

    #[tokio::test]
    async fn a_helper_that_exits_ends_every_call() {
        let (client, mut notices) = PasteboardClient::start(stand_in("exit 0")).await.unwrap();
        assert_eq!(notices.recv().await, Some(Notice::Exited));
        assert_eq!(
            client.apply(&Clip::text("late")).await,
            Err(CallError::Gone)
        );
        assert!(client.stop().await.is_some());
    }
}
