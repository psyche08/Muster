// Portions of this file are ported from Flowbar's
// Sources/Flowbar/Displays/DisplayController.swift (a disconnected display
// left out of the display list and reconciled on every refresh) under the
// MIT License; the copyright notice and license text are in
// docs/third-party/flowbar-MIT.txt.

//! This Mac's display brightness (ADR 0432) and the displays it
//! disconnected (ADR 0434). One actor owns everything
//! `muster-monitors` decides with: the controller, the quiet rules, the
//! restore record, the display inventory and the monitors helper
//! (`muster-panel --monitors`). It is the only writer of the monitors
//! records (desk-and-displays §7.8) and the only caller of the helper.
//!
//! - **Supervision** ([`helper`]): the helper's main thread is pinged every
//!   1 s with a 2 s deadline (10 s during a display configuration). A missed
//!   echo SIGKILLs it and takes the crash path: a DDC operation in flight
//!   counts as a breaker failure and is not replayed, gamma tables reverted,
//!   so the record says what each display needs, and the helper restarts
//!   with a backoff (§7.2, §10).
//! - **Records** ([`record`]): kv `monitors.desired`, `monitors.restore` and
//!   `monitors.ask_before_dim`. A committed level is recorded when it
//!   arrives; a restore still pending after a revert finishes once the
//!   displays have settled.
//! - **Quiet rules**: session signals (ADR 0427), the display list and the
//!   covers feed [`Quiet`]; no DDC request goes out while it pauses DDC.
//! - **Covers** (§7.4): before the privacy cover, Locked Use or a blackout
//!   goes up, [`Monitors::raise`] stops the helper and waits for it to exit.
//!   After the last cover is released and the displays have been steady for
//!   3 s the helper restarts and the levels are put back.
//! - **Flowbar** (§10): while Flowbar runs with its brightness sync on, the
//!   status says so and nothing is written automatically; what a person asks
//!   for is still written.
//! - **Disconnect and reconnect** (ADR 0434, §7.6): local only. musterd
//!   checks its own list, records the display in kv `monitors.disconnected`
//!   (by UUID, the last ID as a hint) and only then asks the helper, which
//!   reads the active list again and runs the configuration in one
//!   main-thread turn, for the login session only. A disconnected display
//!   is listed as disconnected, not as a panel, and is not controlled until
//!   a display list shows it active again. The ping allows 10 s while a
//!   configuration runs, and no DDC request goes out from the moment one is
//!   queued until 3 s after the last one ends (§7.3).
//! - **Recovery** ([`recover`], ADR 0448): when a list shows no display
//!   active and a display this Mac disconnected could come back, musterd
//!   reconnects one by itself once someone is at the Mac, within bounds.
//! - **Local operations**: Request/Response 347 `MonitorsRequest`, and
//!   Event 347 streaming `MonitorsStatus`. All are the local owner's.
//!
//! Every DDC request musterd sends (a level, a refresh read, a restore's
//! step) is logged under [`DDC_LOG_TARGET`] and kept in a short ring; the
//! helper's own per-transaction records are logged under
//! `muster_platform::monitors::ddc` (device step M2 reads both).

mod helper;
mod record;
mod recover;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use muster_monitors::Mono;
use muster_monitors::control::{
    Appeared, Caps, Controller, DdcOp, Failure, Method, Phase, Refused, Saved, Write, WriteResult,
    WriteState, encode_saved,
};
use muster_monitors::disconnect::{self, Disconnected};
use muster_monitors::inventory::{Change, Coalescer, DisplayRecord, Inventory, interesting};
use muster_monitors::outcome::RestoreOutcome;
use muster_monitors::quiet::{Quiet, ReadDecision, Signal as QuietSignal};
use muster_monitors::restore::{
    Answer, DdcReach, Entry, Hardware, Origin, Reach, Reapply, Record, RestoreRun, Step, Written,
};
use muster_platform::monitors_wire::{
    Body, CallError, Configuration, ConfigurationStep, ConfigureError, Display, Read, Refusal,
    Value, configured, write_result, written,
};
use muster_platform::session_signals::{Observed, Signal as SessionSignal};
use muster_proto::v1;
use muster_rpc::EventSink;
use muster_store::Store;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::Error;
use helper::{Helper, Launcher, Notice, Started, Watched};
use record::{Loaded, Records};
use recover::Recovering;

pub(crate) use muster_monitors::quiet::Cover;

/// Where musterd logs each DDC request it sends.
pub(crate) const DDC_LOG_TARGET: &str = "musterd::monitors::ddc";
/// How long a cover waits for the helper to exit before it goes up anyway.
const COVER_WAIT: Duration = Duration::from_secs(2);
/// The first restart delay after a crash; it doubles up to [`RESTART_MAX`].
const RESTART_MIN: Duration = Duration::from_secs(1);
const RESTART_MAX: Duration = Duration::from_secs(30);
/// A helper that ran this long before it crashed restarts after
/// [`RESTART_MIN`] again.
const RESTART_RESET: Duration = Duration::from_secs(60);
/// How often Flowbar's brightness sync is looked at.
const FLOWBAR_POLL: Duration = Duration::from_secs(5);
/// How soon an unfinished restore or a failed dim reapply is tried again.
const RETRY: Duration = Duration::from_secs(30);
/// DDC requests kept in the in-memory log.
const DDC_LOG_LEN: usize = 256;

/// What the actor reads from the system besides the helper.
pub(crate) trait Env: Send + Sync + 'static {
    /// Whether Flowbar runs with its brightness sync on. It may block.
    fn flowbar_brightness_sync(&self) -> bool;
    /// How long ago the last keyboard or pointer event was, at most
    /// [`muster_monitors::recover::IDLE_CAP`] (ADR 0448). It must not block.
    fn input_idle(&self) -> Duration;
}

#[cfg(target_os = "macos")]
struct System;

// The recovery reads an idle time at the adapter's cap as no input, not as a
// touch a day ago (ADR 0448).
#[cfg(target_os = "macos")]
const _: () = assert!(
    muster_platform::macos::input::USER_INPUT_IDLE_CAP.as_secs()
        == muster_monitors::recover::IDLE_CAP.as_secs()
);

#[cfg(target_os = "macos")]
impl Env for System {
    fn flowbar_brightness_sync(&self) -> bool {
        muster_platform::macos::flowbar::brightness_sync_running()
    }

    fn input_idle(&self) -> Duration {
        muster_platform::macos::input::user_input_idle()
    }
}

/// Why musterd sent a DDC request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DdcCause {
    /// The controller's write of a person's or a stored level.
    Level,
    /// A refresh read.
    Refresh,
    /// A step of a restore.
    Restore,
}

/// One DDC request musterd sent to the helper.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DdcEntry {
    pub seq: u64,
    /// The helper generation it went to.
    pub generation: u64,
    /// musterd's monotonic clock, in milliseconds since the actor started.
    pub mono_ms: u64,
    pub unix_ms: u64,
    pub uuid: String,
    pub op: DdcOp,
    pub cause: DdcCause,
    /// `None` while it is in flight.
    pub result: Option<Result<(), Failure>>,
}

impl std::fmt::Display for DdcEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "ddc request {} helper={} mono_ms={} unix_ms={} uuid={} op={:?} cause={:?} result={}",
            self.seq,
            self.generation,
            self.mono_ms,
            self.unix_ms,
            self.uuid,
            self.op,
            self.cause,
            match &self.result {
                None => "in-flight".to_owned(),
                Some(Ok(())) => "ok".to_owned(),
                Some(Err(failure)) => format!("{failure:?}"),
            }
        )
    }
}

type Reply = oneshot::Sender<Result<v1::MonitorsStatus, Error>>;

enum Msg {
    Request(v1::monitors_request::Op, Reply),
    Session(SessionSignal),
    Observed(Observed),
    Cover {
        cover: Cover,
        raised: bool,
        ack: Option<oneshot::Sender<()>>,
    },
    Flowbar(bool),
    Launched {
        generation: u64,
        started: Result<Started, String>,
    },
    Notice {
        generation: u64,
        notice: Notice,
    },
    Hung {
        generation: u64,
    },
    Stopped {
        generation: u64,
    },
    Listed {
        generation: u64,
        displays: Result<Vec<Display>, CallError>,
    },
    Wrote {
        generation: u64,
        write: Write,
        seq: Option<u64>,
        answer: Result<Body, CallError>,
    },
    DdcRead {
        generation: u64,
        uuid: String,
        seq: u64,
        answer: Result<Read, CallError>,
    },
    DimWrote {
        generation: u64,
        uuid: String,
        answer: Result<Body, CallError>,
    },
    Run {
        id: u64,
        reply: RunReply,
    },
    Configured {
        id: u64,
        answer: Result<Body, CallError>,
    },
    DdcLog(oneshot::Sender<Vec<DdcEntry>>),
    RecoveryText(oneshot::Sender<String>),
    Shutdown(oneshot::Sender<()>),
}

/// The handle musterd keeps: the actor's mailbox and its published status.
#[derive(Clone)]
pub(crate) struct Monitors {
    tx: mpsc::UnboundedSender<Msg>,
    status: watch::Receiver<v1::MonitorsStatus>,
    tasks: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl Monitors {
    /// Starts the actor with the bundle's helper. The helper itself starts
    /// in the background; until it lists the displays the status is empty.
    #[cfg(target_os = "macos")]
    pub(crate) fn start(store: Arc<Store>) -> Monitors {
        Monitors::with(store, Arc::new(helper::PanelLauncher), Arc::new(System))
    }

    pub(crate) fn with(
        store: Arc<Store>,
        launcher: Arc<dyn Launcher>,
        env: Arc<dyn Env>,
    ) -> Monitors {
        let (tx, rx) = mpsc::unbounded_channel();
        let records = Records::new(store);
        let loaded = records.load();
        let (published, status) = watch::channel(v1::MonitorsStatus::default());
        let actor = Actor::new(
            records,
            loaded,
            launcher,
            env.clone(),
            tx.downgrade(),
            published,
        );
        let flowbar = tokio::spawn(watch_flowbar(env, tx.downgrade()));
        let actor = tokio::spawn(actor.run(rx));
        Monitors {
            tx,
            status,
            tasks: Arc::new(Mutex::new(vec![flowbar, actor])),
        }
    }

    /// A session signal, from the signals thread (ADR 0427).
    pub(crate) fn session(&self, signal: SessionSignal) {
        let _ = self.tx.send(Msg::Session(signal));
    }

    /// The session as last read, when the signals thread starts.
    pub(crate) fn observed(&self, observed: Observed) {
        let _ = self.tx.send(Msg::Observed(observed));
    }

    /// Stops the helper before `cover` goes up and holds every monitor write
    /// until the returned hold is dropped (§7.4). Waits for the helper to
    /// exit, at most [`COVER_WAIT`]; the cover goes up either way.
    pub(crate) async fn raise(&self, cover: Cover) -> CoverHold {
        let (ack, stopped) = oneshot::channel();
        let sent = self.tx.send(Msg::Cover {
            cover,
            raised: true,
            ack: Some(ack),
        });
        if sent.is_ok() && tokio::time::timeout(COVER_WAIT, stopped).await.is_err() {
            log::warn!(
                "monitors: the helper did not stop within {COVER_WAIT:?}; raising {cover:?}"
            );
        }
        CoverHold {
            tx: self.tx.clone(),
            cover,
        }
    }

    /// One of the local owner's operations, except `watch: true`.
    pub(crate) async fn request(
        &self,
        op: v1::monitors_request::Op,
    ) -> Result<v1::MonitorsStatus, Error> {
        let (reply, answer) = oneshot::channel();
        self.tx
            .send(Msg::Request(op, reply))
            .map_err(|_| stopped())?;
        answer.await.map_err(|_| stopped())?
    }

    /// Streams the status on every change until the caller cancels.
    pub(crate) async fn watch(&self, events: &EventSink) -> Result<(), Error> {
        let mut status = self.status.clone();
        let mut sent = None;
        loop {
            let now = status.borrow_and_update().clone();
            if sent != Some(now.rev) {
                sent = Some(now.rev);
                events.send(v1::event::Ev::Monitors(now)).await?;
            }
            tokio::select! {
                _ = events.cancelled().cancelled() => break,
                changed = status.changed() => if changed.is_err() { break },
            }
        }
        Ok(())
    }

    /// The DDC requests musterd sent lately, oldest first.
    pub(crate) async fn ddc_log(&self) -> Vec<DdcEntry> {
        let (reply, log) = oneshot::channel();
        if self.tx.send(Msg::DdcLog(reply)).is_err() {
            return Vec::new();
        }
        log.await.unwrap_or_default()
    }

    /// The recovery's state and latest events (ADR 0448), as
    /// `muster debug monitors-recovery` prints them.
    pub(crate) async fn recovery_text(&self) -> String {
        let (reply, text) = oneshot::channel();
        if self.tx.send(Msg::RecoveryText(reply)).is_err() {
            return String::new();
        }
        text.await.unwrap_or_default()
    }

    /// Stops the helper and the actor.
    pub(crate) async fn shutdown(&self) {
        let (ack, done) = oneshot::channel();
        if self.tx.send(Msg::Shutdown(ack)).is_ok() {
            let _ = tokio::time::timeout(COVER_WAIT, done).await;
        }
        let tasks = std::mem::take(&mut *self.tasks.lock().unwrap());
        for task in tasks {
            task.abort();
            let _ = task.await;
        }
    }
}

fn stopped() -> Error {
    Error::Unavailable(muster_agent::display!(
        daemon_errors::BRIGHTNESS_CONTROL_STOPPED
    ))
}

/// A cover that holds the helper stopped; dropping it releases the cover.
pub(crate) struct CoverHold {
    tx: mpsc::UnboundedSender<Msg>,
    cover: Cover,
}

impl Drop for CoverHold {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Cover {
            cover: self.cover,
            raised: false,
            ack: None,
        });
    }
}

async fn watch_flowbar(env: Arc<dyn Env>, tx: mpsc::WeakUnboundedSender<Msg>) {
    let mut last = None;
    loop {
        let check = env.clone();
        let on = tokio::task::spawn_blocking(move || check.flowbar_brightness_sync())
            .await
            .unwrap_or(false);
        if last != Some(on) {
            let Some(tx) = tx.upgrade() else { return };
            if tx.send(Msg::Flowbar(on)).is_err() {
                return;
            }
            last = Some(on);
        }
        tokio::time::sleep(FLOWBAR_POLL).await;
        if tx.upgrade().is_none() {
            return;
        }
    }
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Sends `msg` to the actor if it still runs.
fn post(tx: &mpsc::WeakUnboundedSender<Msg>, msg: Msg) {
    if let Some(tx) = tx.upgrade() {
        let _ = tx.send(msg);
    }
}

enum HelperState {
    Down,
    Starting,
    Running {
        helper: Arc<dyn Helper>,
        since: Mono,
        ping: JoinHandle<()>,
    },
    Stopping,
}

/// The session as the signals report it.
#[derive(Clone, Copy, Debug)]
struct Session {
    on_console: bool,
    login_done: bool,
    screen_locked: bool,
    system_asleep: bool,
    screens_asleep: bool,
}

impl Default for Session {
    fn default() -> Session {
        Session {
            on_console: true,
            login_done: true,
            screen_locked: false,
            system_asleep: false,
            screens_asleep: false,
        }
    }
}

impl Session {
    fn locked(self) -> bool {
        !self.on_console || !self.login_done || self.screen_locked
    }

    fn asleep(self) -> bool {
        self.system_asleep || self.screens_asleep
    }
}

/// Display list reads and who waits for them.
#[derive(Default)]
struct Lists {
    /// A read was asked for and has not started.
    wanted: bool,
    /// A read is in flight; `true` when the coalescer started it.
    running: Option<bool>,
    /// Waiting for the next read to finish.
    next: Vec<Reply>,
    /// Waiting for the read in flight.
    current: Vec<Reply>,
    /// DDC reads to make after the next read.
    refresh_all: bool,
    refresh: BTreeSet<String>,
}

/// A dim's gamma 0 to put back after a revert.
#[derive(Clone, Copy, Debug, Default)]
struct DimNeed {
    in_flight: bool,
    retry_at: Option<Mono>,
}

/// The restore being finished. It lives only as long as the helper it
/// started with: when that helper stops or is lost the run is cut
/// ([`Actor::cut_run`]), so no step of it ever reaches another helper.
struct ActiveRun {
    id: u64,
    generation: u64,
    uuid: String,
    run: RestoreRun,
    /// The record's entry when the run started. A commit goes in only over
    /// that same entry.
    start: Option<Entry>,
    /// A DDC write waiting for the controller's spacing; it is checked
    /// against the quiet rules again when it is due.
    ddc_due: Option<(Mono, Hardware)>,
}

/// Why a restore ended before its last step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cut {
    /// The helper crashed or was killed. As for a step past its deadline
    /// (`RESTORE_UNVERIFIED`, §7.2) the record keeps the restore, which is
    /// tried again after [`RETRY`].
    Lost,
    /// The helper stopped before a cover. The record keeps the restore; it
    /// finishes once the cover is gone and the displays have settled (§7.4).
    Covered,
    /// A person's level arrived for the display and replaced the restore
    /// (§7.8): nothing of the run is committed or tried again.
    Superseded,
}

/// A disconnect (`enabled` false) or reconnect asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ConfigRequest {
    uuid: String,
    enabled: bool,
    /// A reconnect the recovery asked for, and its episode (ADR 0448).
    recover: Option<u64>,
}

impl ConfigRequest {
    fn verb(&self) -> &'static str {
        if self.enabled {
            "reconnect"
        } else {
            "disconnect"
        }
    }
}

/// The display configuration the helper is running. One at a time, so the
/// next disconnect's guard counts this one's display as gone.
struct InFlight {
    id: u64,
    request: ConfigRequest,
    reply: Reply,
}

/// What a restore step's call returned.
struct RunReply {
    /// The helper generation and display the step went to: the controller
    /// hears about it even after the run was cut.
    generation: u64,
    uuid: String,
    answer: Answer,
    /// The DDC request it made: its log entry and result.
    ddc: Option<(u64, Result<(), Failure>)>,
    /// A level read from or verified on the display.
    observed: Option<f32>,
    /// A software scale written, and whether it verified.
    gamma: Option<(f32, bool)>,
}

struct Actor {
    records: Records,
    launcher: Arc<dyn Launcher>,
    env: Arc<dyn Env>,
    tx: mpsc::WeakUnboundedSender<Msg>,
    published: watch::Sender<v1::MonitorsStatus>,
    started: Instant,

    controller: Controller,
    quiet: Quiet,
    record: Record,
    desired: BTreeMap<String, Saved>,
    desired_bytes: Option<Vec<u8>>,
    ask_before_dim: bool,

    inventory: Inventory,
    caps: BTreeMap<String, Caps>,
    read_unix: BTreeMap<String, u64>,
    coalescer: Coalescer,
    listed_once: bool,
    lists: Lists,

    helper: HelperState,
    generation: u64,
    restart_at: Option<Mono>,
    backoff: Duration,
    /// The helper was stopped for a cover: it restarts once the displays
    /// have settled after the release.
    stopped_for_cover: bool,
    configuring: Arc<AtomicBool>,

    session: Session,
    quiet_asleep: bool,
    covers: BTreeMap<Cover, usize>,
    cover_acks: Vec<oneshot::Sender<()>>,
    flowbar: bool,
    /// Flowbar has been looked at once: nothing is written before that.
    flowbar_known: bool,

    dim_needs: BTreeMap<String, DimNeed>,
    run: Option<ActiveRun>,
    runs: u64,
    restore_retry: BTreeMap<String, Mono>,

    ddc_log: VecDeque<DdcEntry>,
    ddc_seq: u64,

    /// Displays this Mac disconnected (kv `monitors.disconnected`).
    disconnected: Vec<Disconnected>,
    /// The UUID of every display the latest list showed, disconnected ones
    /// included.
    shown: BTreeSet<String>,
    /// The last helper found the display configuration call.
    can_configure: bool,
    configs: VecDeque<(ConfigRequest, Reply)>,
    config: Option<InFlight>,
    config_seq: u64,
    recovering: Recovering,

    replies: Vec<Reply>,
    rev: u64,
    last: Option<v1::MonitorsStatus>,
}

impl Actor {
    fn new(
        records: Records,
        loaded: Loaded,
        launcher: Arc<dyn Launcher>,
        env: Arc<dyn Env>,
        tx: mpsc::WeakUnboundedSender<Msg>,
        published: watch::Sender<v1::MonitorsStatus>,
    ) -> Actor {
        let mut actor = Actor {
            records,
            launcher,
            env,
            tx,
            published,
            started: Instant::now(),
            controller: Controller::default(),
            quiet: Quiet::new(Mono(0)),
            record: loaded.record,
            desired: loaded.desired,
            desired_bytes: None,
            ask_before_dim: loaded.ask_before_dim,
            inventory: Inventory::default(),
            caps: BTreeMap::new(),
            read_unix: BTreeMap::new(),
            coalescer: Coalescer::default(),
            listed_once: false,
            lists: Lists::default(),
            helper: HelperState::Down,
            generation: 0,
            restart_at: None,
            backoff: RESTART_MIN,
            stopped_for_cover: false,
            configuring: Arc::new(AtomicBool::new(false)),
            session: Session::default(),
            quiet_asleep: false,
            covers: BTreeMap::new(),
            cover_acks: Vec::new(),
            flowbar: false,
            flowbar_known: false,
            dim_needs: BTreeMap::new(),
            run: None,
            runs: 0,
            restore_retry: BTreeMap::new(),
            ddc_log: VecDeque::new(),
            ddc_seq: 0,
            disconnected: loaded.disconnected,
            shown: BTreeSet::new(),
            can_configure: false,
            configs: VecDeque::new(),
            config: None,
            config_seq: 0,
            recovering: Recovering::default(),
            replies: Vec::new(),
            rev: 0,
            last: None,
        };
        // The previous helper's gamma tables went with it.
        actor.revert_record();
        actor
    }

    fn now(&self) -> Mono {
        Mono(u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX))
    }

    fn instant(&self, at: Mono) -> Instant {
        self.started + Duration::from_millis(at.0)
    }

    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Msg>) {
        loop {
            let now = self.now();
            self.pump(now);
            self.save_desired();
            let status = self.publish(now);
            for reply in self.replies.drain(..) {
                let _ = reply.send(Ok(status.clone()));
            }
            let wake = self.next_wake(now).map(|at| self.instant(at));
            let msg = tokio::select! {
                msg = rx.recv() => msg,
                () = async {
                    match wake {
                        Some(at) => tokio::time::sleep_until(at).await,
                        None => std::future::pending().await,
                    }
                } => continue,
            };
            match msg {
                None => break,
                Some(Msg::Shutdown(ack)) => {
                    self.shutdown().await;
                    let _ = ack.send(());
                    break;
                }
                Some(msg) => {
                    let now = self.now();
                    self.handle(msg, now);
                }
            }
        }
    }

    async fn shutdown(&mut self) {
        if let HelperState::Running { helper, ping, .. } =
            std::mem::replace(&mut self.helper, HelperState::Down)
        {
            ping.abort();
            helper.stop().await;
        }
        for ack in self.cover_acks.drain(..) {
            let _ = ack.send(());
        }
    }

    fn handle(&mut self, msg: Msg, now: Mono) {
        match msg {
            Msg::Request(op, reply) => match self.apply(op, now) {
                Ok(Wait::Now) => self.replies.push(reply),
                Ok(Wait::List) => self.lists.next.push(reply),
                Ok(Wait::Configure(request)) => self.queue_config(request, reply, now),
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            },
            Msg::Session(signal) => self.session_signal(signal, now),
            Msg::Observed(observed) => {
                self.session = Session {
                    on_console: observed.on_console,
                    login_done: observed.login_done,
                    screen_locked: observed.screen_locked,
                    system_asleep: false,
                    screens_asleep: observed.screens_asleep,
                };
                self.recovering.session_known = true;
                self.apply_session(now);
            }
            Msg::Cover { cover, raised, ack } => self.cover(cover, raised, ack, now),
            Msg::Flowbar(on) => {
                self.flowbar_known = true;
                if on != self.flowbar {
                    log::info!(
                        "monitors: Flowbar's brightness sync is {}; automatic writes {}",
                        if on { "on" } else { "off" },
                        if on { "stop" } else { "resume" }
                    );
                    // Dims and restores wait while it syncs; they stay in
                    // the record and go back once it stops.
                    if on {
                        for uuid in self.dim_needs.keys() {
                            log::info!("monitors: the dim on {uuid} waits for Flowbar's sync");
                        }
                    }
                    self.flowbar = on;
                }
            }
            Msg::Launched {
                generation,
                started,
            } => self.launched(generation, started, now),
            Msg::Notice { generation, notice } => self.notice(generation, notice, now),
            Msg::Hung { generation } => {
                if generation == self.generation {
                    self.crashed("missed a ping and was killed", now);
                }
            }
            Msg::Stopped { generation } => {
                if generation == self.generation && matches!(self.helper, HelperState::Stopping) {
                    log::info!("monitors: helper {generation} stopped");
                    self.lost(now);
                    self.restart_at = None;
                    self.set_down();
                }
            }
            Msg::Listed {
                generation,
                displays,
            } => self.listed(generation, displays, now),
            Msg::Wrote {
                generation,
                write,
                seq,
                answer,
            } => self.wrote(generation, write, seq, answer, now),
            Msg::DdcRead {
                generation,
                uuid,
                seq,
                answer,
            } => {
                let result = answer.as_ref().map(|_| ()).map_err(CallError::failure);
                self.log_end(seq, result);
                if self.live(generation) {
                    self.controller.ddc_finished(&uuid, result, now);
                    if let Ok(read) = answer {
                        self.observed(&uuid, read.level(), now);
                    }
                }
            }
            Msg::DimWrote {
                generation,
                uuid,
                answer,
            } => self.dim_wrote(generation, uuid, answer, now),
            Msg::Run { id, reply } => self.run_reply(id, reply, now),
            Msg::Configured { id, answer } => self.configured(id, answer, now),
            Msg::DdcLog(reply) => {
                let _ = reply.send(self.ddc_log.iter().cloned().collect());
            }
            Msg::RecoveryText(reply) => {
                let _ = reply.send(self.recovery_text(now));
            }
            Msg::Shutdown(ack) => {
                let _ = ack.send(());
            }
        }
    }

    /// Whether answers from helper `generation` still count: it is the
    /// current one and has not been reverted for.
    fn live(&self, generation: u64) -> bool {
        generation == self.generation
            && matches!(
                self.helper,
                HelperState::Running { .. } | HelperState::Stopping
            )
    }

    // ---- requests

    fn apply(&mut self, op: v1::monitors_request::Op, now: Mono) -> Result<Wait, Error> {
        use v1::monitors_request::Op;
        match op {
            Op::Watch(_) => Ok(Wait::Now),
            Op::List(_) => Ok(self.want_list()),
            Op::Refresh(uuid) => {
                if uuid.is_empty() {
                    self.lists.refresh_all = true;
                } else if self.inventory.get(&uuid).is_some() {
                    self.lists.refresh.insert(uuid);
                } else {
                    return Err(unknown(&uuid));
                }
                Ok(self.want_list())
            }
            Op::SetLevel(request) => {
                self.set_level(request, now)?;
                Ok(Wait::Now)
            }
            Op::SetDdc(request) => {
                if !self.caps.contains_key(&request.uuid) {
                    return Err(unknown(&request.uuid));
                }
                self.controller
                    .set_ddc(&request.uuid, request.enabled, &self.record);
                Ok(Wait::Now)
            }
            Op::SetAskBeforeDim(ask) => {
                self.records.save_ask_before_dim(ask)?;
                self.ask_before_dim = ask;
                Ok(Wait::Now)
            }
            Op::Disconnect(uuid) | Op::Connect(uuid) if !muster_monitors::valid_uuid(&uuid) => {
                Err(unknown(&uuid))
            }
            Op::Disconnect(uuid) => Ok(Wait::Configure(ConfigRequest {
                uuid,
                enabled: false,
                recover: None,
            })),
            Op::Connect(uuid) => Ok(Wait::Configure(ConfigRequest {
                uuid,
                enabled: true,
                recover: None,
            })),
            Op::Forget(uuid) => {
                if self.configuring_display(&uuid) {
                    return Err(Error::Busy(muster_agent::display!(
                        daemon_errors::DISPLAY_RECONNECTING,
                        uuid = uuid
                    )));
                }
                let mut list = self.disconnected.clone();
                if !disconnect::forget(&mut list, &uuid) {
                    return Err(not_disconnected(&uuid));
                }
                self.records.save_disconnected(&list)?;
                log::info!("monitors: display {uuid} is no longer listed as disconnected");
                self.disconnected = list;
                // If it is still online it is a panel again after the read.
                Ok(self.want_list())
            }
        }
    }

    fn want_list(&mut self) -> Wait {
        if matches!(self.helper, HelperState::Running { .. }) {
            self.lists.wanted = true;
            Wait::List
        } else {
            Wait::Now
        }
    }

    fn set_level(&mut self, request: v1::MonitorSetLevel, now: Mono) -> Result<(), Error> {
        let uuid = request.uuid;
        let phase = if request.commit {
            Phase::Commit
        } else {
            Phase::Preview
        };
        self.controller
            .set_level(&uuid, request.level, phase, now)
            .map_err(|refused| match refused {
                Refused::UnknownDisplay => unknown(&uuid),
                Refused::InvalidLevel => {
                    Error::Invalid(muster_agent::display!(daemon_errors::LEVEL_IS_FRACTION))
                }
                Refused::NoControl => Error::Conflict(muster_agent::display!(
                    daemon_errors::BRIGHTNESS_UNCHANGEABLE
                )),
                Refused::PreviewNeedsContinuous => Error::Invalid(muster_agent::display!(
                    daemon_errors::DISPLAY_LEVEL_WRITTEN_ONLY_WHEN_SLIDER
                )),
            })?;
        if request.commit {
            // Latest wins by arrival: the person's level replaces a dim still
            // in effect and drops a restore still waiting (§7.5), the one
            // being finished included: none of its steps follow, and it
            // commits nothing over the person's level (§7.8).
            if self.run.as_ref().is_some_and(|active| active.uuid == uuid) {
                self.cut_run(Cut::Superseded, now);
            }
            if let Some(method) = self.controller.method(&uuid) {
                if self
                    .record
                    .slider_committed(&uuid, method, request.level, unix_ms())
                {
                    self.commit_record();
                }
            }
            self.dim_needs.remove(&uuid);
            self.restore_retry.remove(&uuid);
        }
        Ok(())
    }

    // ---- session, covers, Flowbar

    fn session_signal(&mut self, signal: SessionSignal, now: Mono) {
        let session = &mut self.session;
        // A wake, a return to the console or a finished login: the displays
        // are read again, and a recovery needs input from after it.
        let woke = match signal {
            SessionSignal::WillSleep => {
                session.system_asleep = true;
                false
            }
            SessionSignal::DidWake => {
                session.system_asleep = false;
                true
            }
            SessionSignal::ScreenLocked => {
                session.screen_locked = true;
                false
            }
            SessionSignal::ScreenUnlocked => {
                session.screen_locked = false;
                false
            }
            SessionSignal::ScreensDidSleep => {
                session.screens_asleep = true;
                false
            }
            SessionSignal::ScreensDidWake => {
                session.screens_asleep = false;
                true
            }
            SessionSignal::SessionResignedActive => {
                session.on_console = false;
                false
            }
            SessionSignal::SessionBecameActive => {
                session.on_console = true;
                true
            }
            SessionSignal::LoginDone => {
                session.login_done = true;
                true
            }
            SessionSignal::LoginEnded => {
                session.login_done = false;
                false
            }
            // An idle sleep that was only asked about, and the early part of a
            // wake: neither changes what the displays do.
            SessionSignal::SleepCancelled | SessionSignal::WillPowerOn => false,
        };
        if woke {
            self.lists.wanted = true;
            self.recovery_woke(now);
        }
        self.apply_session(now);
    }

    fn apply_session(&mut self, now: Mono) {
        let locked = self.session.locked();
        if locked != self.quiet.locked() {
            let signal = if locked {
                QuietSignal::Locked
            } else {
                QuietSignal::Unlocked
            };
            self.quiet.signal(signal, now);
        }
        let asleep = self.session.asleep();
        if asleep != self.quiet_asleep {
            self.quiet_asleep = asleep;
            let signal = if asleep {
                QuietSignal::WillSleep
            } else {
                QuietSignal::Woke
            };
            self.quiet.signal(signal, now);
        }
    }

    fn cover(&mut self, cover: Cover, raised: bool, ack: Option<oneshot::Sender<()>>, now: Mono) {
        let count = self.covers.entry(cover).or_default();
        if raised {
            *count += 1;
            if *count == 1 {
                log::info!("monitors: {cover:?} rises; stopping the helper first");
                self.quiet.signal(QuietSignal::Cover { cover, raised }, now);
            }
            // Whatever state the helper is in, it starts again only once the
            // displays have settled after the release (§7.4).
            self.stopped_for_cover = true;
            if matches!(self.helper, HelperState::Running { .. }) {
                self.stop_helper(now);
            }
            if let Some(ack) = ack {
                if matches!(self.helper, HelperState::Down) {
                    let _ = ack.send(());
                } else {
                    self.cover_acks.push(ack);
                }
            }
        } else {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.covers.remove(&cover);
                log::info!("monitors: {cover:?} released");
                self.quiet.signal(QuietSignal::Cover { cover, raised }, now);
                self.recovery_woke(now);
            }
        }
    }

    // ---- the helper

    fn launch(&mut self) {
        self.generation += 1;
        let generation = self.generation;
        self.helper = HelperState::Starting;
        self.stopped_for_cover = false;
        let launcher = self.launcher.clone();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let started = launcher.launch().await;
            match tx.upgrade() {
                Some(tx) => {
                    let _ = tx.send(Msg::Launched {
                        generation,
                        started,
                    });
                }
                None => {
                    if let Ok((helper, _)) = started {
                        helper.stop().await;
                    }
                }
            }
        });
    }

    fn launched(&mut self, generation: u64, started: Result<Started, String>, now: Mono) {
        if generation != self.generation || !matches!(self.helper, HelperState::Starting) {
            if let Ok((helper, _)) = started {
                tokio::spawn(async move { helper.stop().await });
            }
            return;
        }
        let (helper, mut notices) = match started {
            Ok(started) => started,
            Err(error) => {
                log::warn!("monitors: the helper did not start: {error}");
                self.schedule_restart(now);
                self.set_down();
                return;
            }
        };
        let tx = self.tx.clone();
        tokio::spawn(async move {
            while let Some(notice) = notices.recv().await {
                let Some(tx) = tx.upgrade() else { break };
                if tx.send(Msg::Notice { generation, notice }).is_err() {
                    break;
                }
            }
        });
        let ping = {
            let (helper, configuring, tx) =
                (helper.clone(), self.configuring.clone(), self.tx.clone());
            tokio::spawn(async move {
                if helper::watch(helper, configuring).await == Watched::Hung {
                    post(&tx, Msg::Hung { generation });
                }
            })
        };
        log::info!("monitors: helper {generation} running");
        self.can_configure = helper.configuration();
        self.helper = HelperState::Running {
            helper,
            since: now,
            ping,
        };
        if self.quiet.frozen().is_some() {
            // A cover rose while it started: `cover` already marked it.
            self.stop_helper(now);
            return;
        }
        self.lists.wanted = true;
    }

    /// Closes the helper's stdin before a cover; it is killed if it has not
    /// exited after `STOP_GRACE`. [`Msg::Stopped`] follows once it has
    /// exited. A restore being finished stops here: nothing more is sent.
    fn stop_helper(&mut self, now: Mono) {
        let state = std::mem::replace(&mut self.helper, HelperState::Stopping);
        let HelperState::Running { helper, ping, .. } = state else {
            self.helper = state;
            return;
        };
        ping.abort();
        self.cut_run(Cut::Covered, now);
        let (tx, generation) = (self.tx.clone(), self.generation);
        tokio::spawn(async move {
            helper.stop().await;
            post(&tx, Msg::Stopped { generation });
        });
    }

    /// The helper exited by itself or missed a ping (and was killed).
    fn crashed(&mut self, why: &str, now: Mono) {
        let state = std::mem::replace(&mut self.helper, HelperState::Stopping);
        let HelperState::Running { since, ping, .. } = state else {
            // Already stopping or gone: the exit or the kill was expected.
            self.helper = state;
            return;
        };
        ping.abort();
        log::warn!(
            "monitors: helper {} {why}; reverting and restarting",
            self.generation
        );
        if now.since(since) >= RESTART_RESET {
            self.backoff = RESTART_MIN;
        }
        self.lost(now);
        self.schedule_restart(now);
        self.set_down();
    }

    fn schedule_restart(&mut self, now: Mono) {
        self.restart_at = Some(now.after(self.backoff));
        self.backoff = (self.backoff * 2).min(RESTART_MAX);
    }

    fn set_down(&mut self) {
        self.helper = HelperState::Down;
        for ack in self.cover_acks.drain(..) {
            let _ = ack.send(());
        }
    }

    /// The helper is gone, stopped or crashed: its gamma tables reverted to
    /// ColorSync. A DDC request in flight counts as a breaker failure and is
    /// not replayed (§7.2); the record says what each display needs. A
    /// restore still running ends here (a helper stopped for a cover has cut
    /// it already) and keeps its record entry.
    fn lost(&mut self, now: Mono) {
        self.cut_run(Cut::Lost, now);
        self.controller.helper_lost(&self.record, now);
        self.revert_record();
        let generation = self.generation;
        for entry in &mut self.ddc_log {
            if entry.generation == generation && entry.result.is_none() {
                entry.result = Some(Err(Failure::Deadline));
                log::warn!(target: DDC_LOG_TARGET, "{entry}");
            }
        }
        for need in self.dim_needs.values_mut() {
            *need = DimNeed::default();
        }
        if let Some(coalesced) = self.lists.running.take() {
            if coalesced {
                self.coalescer.finished();
            }
        }
        self.replies.append(&mut self.lists.current);
        self.replies.append(&mut self.lists.next);
        self.lists.wanted = false;
        // A configuration in flight is answered by its call, which ends
        // with the helper; the ones waiting are not sent.
        self.configuring.store(false, Ordering::Release);
        for (request, reply) in self.configs.drain(..) {
            let _ = reply.send(Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::MONITORS_HELPER_STOPPED,
                verb = request.verb(),
                uuid = request.uuid
            ))));
        }
        self.sync_configuring(now);
    }

    /// Gamma tables went back to ColorSync: the record marks nothing applied
    /// and says what each display needs. Persisted before anything is
    /// written again.
    fn revert_record(&mut self) {
        let before = self.record.clone();
        for (uuid, need) in self.record.reverted() {
            log::info!("monitors: after the gamma revert {uuid} needs {need:?}");
            if need == Reapply::Dim {
                self.dim_needs.entry(uuid).or_default();
            }
        }
        if self.record != before {
            self.commit_record();
        }
    }

    fn commit_record(&mut self) -> bool {
        self.records.commit(&self.record)
    }

    fn save_desired(&mut self) {
        for uuid in self.caps.keys() {
            if let Some(saved) = self.controller.saved(uuid) {
                self.desired.insert(uuid.clone(), saved);
            }
        }
        let bytes = encode_saved(&self.desired);
        if self.desired_bytes.as_ref() == Some(&bytes) {
            return;
        }
        match self.records.save_desired(&self.desired) {
            Ok(()) => self.desired_bytes = Some(bytes),
            Err(error) => log::warn!("monitors: cannot save the desired levels: {error}"),
        }
    }

    fn notice(&mut self, generation: u64, notice: Notice, now: Mono) {
        match notice {
            Notice::Ddc(record) => {
                log::info!(target: DDC_LOG_TARGET, "helper {generation}: {record}");
                if let Err(pause) = self.quiet.ddc(now) {
                    log::warn!(
                        target: DDC_LOG_TARGET,
                        "helper {generation}: a DDC transaction while DDC is paused ({pause:?}): {record}"
                    );
                }
            }
            _ if generation != self.generation => {}
            Notice::Reconfigured { flags } => {
                if interesting(flags) {
                    self.coalescer.changed(now);
                    let screens = self.inventory.screens();
                    self.quiet.signal(QuietSignal::Reconfigured(screens), now);
                }
            }
            Notice::Stopped => {}
            Notice::Exited => self.crashed("exited", now),
        }
    }

    // ---- the display list

    fn start_list(&mut self, helper: &Arc<dyn Helper>, coalesced: bool) {
        self.lists.wanted = false;
        self.lists.running = Some(coalesced);
        self.lists.current.append(&mut self.lists.next);
        let (helper, tx, generation) = (helper.clone(), self.tx.clone(), self.generation);
        tokio::spawn(async move {
            let displays = helper.list().await;
            post(
                &tx,
                Msg::Listed {
                    generation,
                    displays,
                },
            );
        });
    }

    fn listed(&mut self, generation: u64, displays: Result<Vec<Display>, CallError>, now: Mono) {
        if !self.live(generation) {
            return;
        }
        let Some(coalesced) = self.lists.running.take() else {
            return;
        };
        if coalesced {
            self.coalescer.finished();
        }
        match displays {
            Ok(displays) => self.apply_list(displays, now),
            Err(error) => {
                log::warn!("monitors: cannot list the displays: {error}");
                self.recovery_list_failed(now);
            }
        }
        self.replies.append(&mut self.lists.current);
        self.refresh_reads(now);
    }

    fn apply_list(&mut self, displays: Vec<Display>, now: Mono) {
        self.shown = displays
            .iter()
            .map(|display| display.uuid.clone())
            .collect();
        // The disconnected list against every display the system lists
        // active: one seen gone and active again came back (§7.6).
        let active: BTreeSet<String> = displays
            .iter()
            .filter(|display| display.active)
            .map(|display| display.uuid.clone())
            .collect();
        let reconciled = disconnect::reconcile(&self.disconnected, &active);
        let mut changed = reconciled != self.disconnected;
        if changed {
            for gone in &self.disconnected {
                if !disconnect::hidden(&reconciled, &gone.uuid) {
                    log::info!("monitors: disconnected display {} came back", gone.uuid);
                }
            }
            self.disconnected = reconciled;
        }
        // Every display listed, the disconnected ones included, decides
        // whether one must come back (ADR 0448).
        changed |= self.recovery_listed(&displays, now);
        if changed {
            self.save_disconnected();
        }
        // A display this Mac disconnected is listed only as disconnected,
        // and not controlled, even while the system still lists it.
        let displays: Vec<Display> = displays
            .into_iter()
            .filter(|display| !disconnect::hidden(&self.disconnected, &display.uuid))
            .collect();
        let appeared = if self.listed_once {
            Appeared::Plugged
        } else {
            Appeared::AtStart
        };
        self.listed_once = true;
        let changes = self
            .inventory
            .replace(displays.iter().map(Display::record).collect());
        for change in &changes {
            match change {
                Change::Removed(uuid) => {
                    log::info!("monitors: display {uuid} went away");
                    self.detach(uuid);
                }
                Change::Added(uuid) => log::info!("monitors: display {uuid} is online"),
                Change::Updated(_) => {}
            }
        }
        let unix = unix_ms();
        for display in &displays {
            let uuid = display.uuid.as_str();
            if self.inventory.get(uuid).is_none() {
                continue;
            }
            let caps = display.caps();
            match self.caps.get(uuid) {
                Some(known) if *known == caps => {}
                // What can change it changed (DDC found or lost): a reconnect.
                Some(_) => {
                    self.detach(uuid);
                    self.attach(uuid, caps, Appeared::Plugged);
                }
                None => self.attach(uuid, caps, appeared),
            }
            if let Some(level) = display.level() {
                self.controller.observed(uuid, level, now);
                self.read_unix.insert(uuid.to_owned(), unix);
            }
        }
        self.quiet
            .signal(QuietSignal::Screens(self.inventory.screens()), now);
    }

    fn attach(&mut self, uuid: &str, caps: Caps, appeared: Appeared) {
        let saved = self.desired.get(uuid).copied().unwrap_or_default();
        self.controller
            .attach(uuid, caps, saved, appeared, &self.record);
        self.caps.insert(uuid.to_owned(), caps);
    }

    fn detach(&mut self, uuid: &str) {
        if let Some(saved) = self.controller.detach(uuid) {
            self.desired.insert(uuid.to_owned(), saved);
        }
        self.caps.remove(uuid);
        self.read_unix.remove(uuid);
        self.restore_retry.remove(uuid);
    }

    fn observed(&mut self, uuid: &str, level: f32, now: Mono) {
        self.controller.observed(uuid, level, now);
        self.read_unix.insert(uuid.to_owned(), unix_ms());
    }

    /// The DDC reads a refresh asked for, where the quiet rules, the breaker
    /// and the 60 s read budget allow one.
    fn refresh_reads(&mut self, now: Mono) {
        let all = std::mem::take(&mut self.lists.refresh_all);
        let some = std::mem::take(&mut self.lists.refresh);
        let HelperState::Running { helper, .. } = &self.helper else {
            return;
        };
        let helper = helper.clone();
        let targets: Vec<String> = if all {
            self.caps.keys().cloned().collect()
        } else {
            some.into_iter().collect()
        };
        for uuid in targets {
            if !matches!(
                self.controller.ddc_read(&uuid, &self.quiet, now),
                Some(ReadDecision::Read)
            ) {
                continue;
            }
            self.controller.ddc_started(&uuid, DdcOp::Read, now);
            let seq = self.log_start(&uuid, DdcOp::Read, DdcCause::Refresh, now);
            let (helper, tx, generation) = (helper.clone(), self.tx.clone(), self.generation);
            tokio::spawn(async move {
                let answer = helper.read(&uuid, Method::Ddc).await;
                post(
                    &tx,
                    Msg::DdcRead {
                        generation,
                        uuid,
                        seq,
                        answer,
                    },
                );
            });
        }
    }

    // ---- writes

    fn send_write(&mut self, helper: &Arc<dyn Helper>, write: Write, now: Mono) {
        let seq = (write.method == Method::Ddc)
            .then(|| self.log_start(&write.uuid, DdcOp::Write, DdcCause::Level, now));
        let (helper, tx, generation) = (helper.clone(), self.tx.clone(), self.generation);
        tokio::spawn(async move {
            let answer = helper
                .set(&write.uuid, Value::of_write(&write), write.verify)
                .await;
            post(
                &tx,
                Msg::Wrote {
                    generation,
                    write,
                    seq,
                    answer,
                },
            );
        });
    }

    fn wrote(
        &mut self,
        generation: u64,
        write: Write,
        seq: Option<u64>,
        answer: Result<Body, CallError>,
        now: Mono,
    ) {
        let result = write_result(answer);
        if let Some(seq) = seq {
            self.log_end(seq, result_of(result));
        }
        if !self.live(generation) {
            // `lost` already settled it.
            return;
        }
        self.controller.finished(write.id, result, now);
        if result != WriteResult::Verified || !write.verify {
            return;
        }
        if write.method == Method::Gamma {
            // A software level put back after a revert is applied again.
            if write.level < 1.0 && !self.record.decides_level(&write.uuid) {
                let before = self.record.clone();
                self.record.gamma_reapplied(&write.uuid);
                if self.record != before {
                    self.commit_record();
                }
            }
        } else {
            self.read_unix.insert(write.uuid, unix_ms());
        }
    }

    /// Puts a dim's gamma 0 back on the displays a revert took it from, once
    /// the displays have settled.
    fn reapply_dims(&mut self, helper: &Arc<dyn Helper>, now: Mono) {
        let due: Vec<String> = self
            .dim_needs
            .iter()
            .filter(|(_, need)| !need.in_flight && need.retry_at.is_none_or(|at| at <= now))
            .map(|(uuid, _)| uuid.clone())
            .collect();
        for uuid in due {
            let still = self.record.get(&uuid).is_some_and(|entry| {
                matches!(entry.origin, Origin::DeskDim { .. })
                    && entry.gamma_scale.is_some()
                    && entry.pending_restore.is_none()
            });
            let caps = self.caps.get(&uuid).copied();
            if !still || caps.is_some_and(|caps| !caps.gamma) {
                self.dim_needs.remove(&uuid);
                continue;
            }
            if caps.is_none() {
                // Offline: it goes back when the display does.
                continue;
            }
            if let Some(need) = self.dim_needs.get_mut(&uuid) {
                need.in_flight = true;
            }
            let (helper, tx, generation) = (helper.clone(), self.tx.clone(), self.generation);
            tokio::spawn(async move {
                let answer = helper.set(&uuid, Value::Gamma(0.0), true).await;
                post(
                    &tx,
                    Msg::DimWrote {
                        generation,
                        uuid,
                        answer,
                    },
                );
            });
        }
    }

    fn dim_wrote(
        &mut self,
        generation: u64,
        uuid: String,
        answer: Result<Body, CallError>,
        now: Mono,
    ) {
        if !self.live(generation) {
            return;
        }
        let verified = written(answer) == Written::Verified;
        self.controller.gamma_written(&uuid, 0.0, verified);
        if verified {
            self.dim_needs.remove(&uuid);
            log::info!("monitors: the dim is back on {uuid}");
            self.record.gamma_reapplied(&uuid);
            self.commit_record();
        } else if let Some(need) = self.dim_needs.get_mut(&uuid) {
            need.in_flight = false;
            need.retry_at = Some(now.after(RETRY));
        }
    }

    // ---- pending restores

    /// Finishes one restore the record still holds, once the displays have
    /// settled; DDC-only ones wait for the quiet window.
    fn start_restore(&mut self, now: Mono) {
        if self.run.is_some() {
            return;
        }
        for (uuid, pending) in self.record.pending_restores() {
            if self.restore_retry.get(&uuid).is_some_and(|at| *at > now) {
                continue;
            }
            let Some(caps) = self.caps.get(&uuid).copied() else {
                continue;
            };
            // A person's level waiting for this display wins by arrival.
            if self
                .controller
                .state(&uuid, &self.quiet, now)
                .is_some_and(|state| state.target.is_some())
            {
                continue;
            }
            let reach = Reach {
                display_services: caps.display_services,
                ddc: self.controller.ddc_reach(&uuid, &self.quiet, now),
                gamma: caps.gamma,
            };
            if pending.ddc_only && reach.ddc != DdcReach::Ready {
                continue;
            }
            log::info!("monitors: finishing the restore on {uuid}");
            let start = self.record.get(&uuid).copied();
            let mut run = RestoreRun::new(
                start.as_ref(),
                pending.requester,
                pending.request,
                reach,
                self.quiet.frozen().is_some(),
                unix_ms(),
            );
            let step = run.start();
            self.runs += 1;
            self.run = Some(ActiveRun {
                id: self.runs,
                generation: self.generation,
                uuid,
                run,
                start,
                ddc_due: None,
            });
            self.drive(step, now);
            return;
        }
    }

    /// Ends the restore being finished before its last step. Its record
    /// entry stays as it was; a step still in flight is accounted for when
    /// its reply comes ([`Actor::run_reply`]) or when the helper is lost.
    fn cut_run(&mut self, cut: Cut, now: Mono) {
        let Some(active) = self.run.take() else {
            return;
        };
        log::info!(
            "monitors: the restore on {} stops: {}",
            active.uuid,
            match cut {
                Cut::Lost => "the helper was lost; it is tried again later",
                Cut::Covered => "a cover rises; it finishes after the cover",
                Cut::Superseded => "a person's level replaced it",
            }
        );
        if cut == Cut::Lost {
            self.restore_retry.insert(active.uuid, now.after(RETRY));
        }
    }

    /// The running helper, if it is generation `generation`.
    fn helper_of(&self, generation: u64) -> Option<Arc<dyn Helper>> {
        match &self.helper {
            HelperState::Running { helper, .. } if generation == self.generation => {
                Some(helper.clone())
            }
            _ => None,
        }
    }

    fn drive(&mut self, mut step: Step<RestoreOutcome>, now: Mono) {
        loop {
            let Some(mut active) = self.run.take() else {
                return;
            };
            match step {
                Step::Commit(entry) => {
                    let before = self.record.get(&active.uuid).copied();
                    if before != active.start {
                        // Only this run writes its entry while it runs; a
                        // change from elsewhere wins, and the run ends.
                        log::warn!(
                            "monitors: the record of {} changed during its restore; the restore stops",
                            active.uuid
                        );
                        return;
                    }
                    self.record.set(&active.uuid, entry);
                    let committed = self.commit_record();
                    if committed {
                        active.start = entry;
                    } else {
                        self.record.set(&active.uuid, before);
                    }
                    step = active.run.next(Answer::Committed(committed));
                    self.run = Some(active);
                }
                Step::Done(outcome) => {
                    log::info!("monitors: the restore on {} ended {outcome:?}", active.uuid);
                    if matches!(
                        outcome,
                        RestoreOutcome::Deferred | RestoreOutcome::RestoreUnverified
                    ) {
                        self.restore_retry.insert(active.uuid, now.after(RETRY));
                    }
                    return;
                }
                io => {
                    let Some(helper) = self.helper_of(active.generation) else {
                        // A run is cut when its helper stops, so this does not
                        // happen; if it did, no step goes to another helper.
                        log::warn!("monitors: the restore on {} lost its helper", active.uuid);
                        self.restore_retry.insert(active.uuid, now.after(RETRY));
                        return;
                    };
                    let answered = self.run_io(&mut active, &helper, io, now);
                    match answered {
                        Some(answer) => step = active.run.next(answer),
                        None => {
                            self.run = Some(active);
                            return;
                        }
                    }
                    self.run = Some(active);
                }
            }
        }
    }

    /// Sends a restore step that reaches the display, or answers it here
    /// when it may not go. The controller hears about each one: DDC steps
    /// are bracketed, a DDC write keeps the 250 ms spacing, and a gamma write
    /// is reported.
    fn run_io(
        &mut self,
        active: &mut ActiveRun,
        helper: &Arc<dyn Helper>,
        step: Step<RestoreOutcome>,
        now: Mono,
    ) -> Option<Answer> {
        let (id, generation, uuid, helper, tx) = (
            active.id,
            active.generation,
            active.uuid.clone(),
            helper.clone(),
            self.tx.clone(),
        );
        match step {
            Step::ReadHardware(method) => {
                let ddc = method == Method::Ddc;
                if ddc && !self.ddc_ready(&uuid, now) {
                    return Some(Answer::Hardware(None));
                }
                let seq = ddc.then(|| {
                    self.controller.ddc_started(&uuid, DdcOp::Read, now);
                    self.log_start(&uuid, DdcOp::Read, DdcCause::Restore, now)
                });
                tokio::spawn(async move {
                    let answer = helper.read(&uuid, method).await;
                    let reply = RunReply {
                        generation,
                        answer: Answer::Hardware(answer.as_ref().ok().and_then(|r| r.hardware())),
                        ddc: seq.map(|seq| {
                            (seq, answer.as_ref().map(|_| ()).map_err(CallError::failure))
                        }),
                        observed: answer.ok().map(Read::level),
                        gamma: None,
                        uuid,
                    };
                    post(&tx, Msg::Run { id, reply });
                });
            }
            Step::ReadGamma => {
                tokio::spawn(async move {
                    let answer = helper.read(&uuid, Method::Gamma).await;
                    let reply = RunReply {
                        generation,
                        uuid,
                        answer: Answer::Gamma(answer.ok().map(Read::level)),
                        ddc: None,
                        observed: None,
                        gamma: None,
                    };
                    post(&tx, Msg::Run { id, reply });
                });
            }
            Step::WriteHardware(hardware) if hardware.method() == Method::Ddc => {
                return self.write_run_ddc(active, &helper, hardware, now);
            }
            Step::WriteHardware(hardware) => {
                tokio::spawn(async move {
                    let written =
                        written(helper.set(&uuid, Value::of_hardware(hardware), true).await);
                    let reply = RunReply {
                        generation,
                        uuid,
                        answer: Answer::Written(written),
                        ddc: None,
                        observed: (written == Written::Verified).then(|| hardware.level()),
                        gamma: None,
                    };
                    post(&tx, Msg::Run { id, reply });
                });
            }
            Step::WriteGamma(scale) => {
                tokio::spawn(async move {
                    let written = written(helper.set(&uuid, Value::Gamma(scale), true).await);
                    let reply = RunReply {
                        generation,
                        uuid,
                        answer: Answer::Written(written),
                        ddc: None,
                        observed: None,
                        gamma: Some((scale, written == Written::Verified)),
                    };
                    post(&tx, Msg::Run { id, reply });
                });
            }
            Step::Commit(_) | Step::Done(_) => {}
        }
        None
    }

    /// Whether a run may send a DDC request to `uuid` now: the quiet rules
    /// and the breaker as they are at the moment it would go (§7.3), not as
    /// they were when the run started.
    fn ddc_ready(&self, uuid: &str, now: Mono) -> bool {
        let ready = self.controller.ddc_reach(uuid, &self.quiet, now) == DdcReach::Ready;
        if !ready {
            log::info!("monitors: DDC is paused on {uuid}; the restore's DDC step waits");
        }
        ready
    }

    /// A run's DDC write: checked against the quiet rules and the breaker,
    /// held until the controller's spacing allows it (the actor wakes for
    /// it and checks again), then bracketed and sent. A write that may not
    /// go is answered as not written, so the run keeps the restore in the
    /// record for later.
    fn write_run_ddc(
        &mut self,
        active: &mut ActiveRun,
        helper: &Arc<dyn Helper>,
        hardware: Hardware,
        now: Mono,
    ) -> Option<Answer> {
        let uuid = active.uuid.clone();
        if !self.ddc_ready(&uuid, now) {
            return Some(Answer::Written(Written::Failed));
        }
        let at = self.controller.ddc_write_at(&uuid, now);
        if at > now {
            active.ddc_due = Some((at, hardware));
            return None;
        }
        self.controller.ddc_started(&uuid, DdcOp::Write, now);
        let seq = self.log_start(&uuid, DdcOp::Write, DdcCause::Restore, now);
        let (id, generation, helper, tx) = (
            active.id,
            active.generation,
            helper.clone(),
            self.tx.clone(),
        );
        tokio::spawn(async move {
            let body = helper.set(&uuid, Value::of_hardware(hardware), true).await;
            let result = result_of(write_result(body.clone()));
            let written = written(body);
            let reply = RunReply {
                generation,
                uuid,
                answer: Answer::Written(written),
                ddc: Some((seq, result)),
                observed: (written == Written::Verified).then(|| hardware.level()),
                gamma: None,
            };
            post(&tx, Msg::Run { id, reply });
        });
        None
    }

    /// Sends the run's DDC write that waited for its spacing, once it is due.
    fn run_due(&mut self, now: Mono) {
        let Some(mut active) = self.run.take() else {
            return;
        };
        let due = match active.ddc_due {
            Some((at, hardware)) if at <= now => hardware,
            _ => {
                self.run = Some(active);
                return;
            }
        };
        active.ddc_due = None;
        let Some(helper) = self.helper_of(active.generation) else {
            self.run = Some(active);
            self.cut_run(Cut::Lost, now);
            return;
        };
        match self.write_run_ddc(&mut active, &helper, due, now) {
            Some(answer) => {
                let step = active.run.next(answer);
                self.run = Some(active);
                self.drive(step, now);
            }
            None => self.run = Some(active),
        }
    }

    fn run_reply(&mut self, id: u64, reply: RunReply, now: Mono) {
        if let Some((seq, result)) = reply.ddc {
            self.log_end(seq, result);
        }
        // The controller hears about every step its helper answered, also
        // one of a run that has since been cut. A lost helper's steps were
        // settled by `helper_lost`.
        if self.live(reply.generation) {
            if let Some((_, result)) = reply.ddc {
                self.controller.ddc_finished(&reply.uuid, result, now);
            }
            if let Some(level) = reply.observed {
                self.observed(&reply.uuid, level, now);
            }
            if let Some((scale, verified)) = reply.gamma {
                self.controller.gamma_written(&reply.uuid, scale, verified);
            }
        }
        let Some(mut active) = self.run.take() else {
            return;
        };
        if active.id != id {
            self.run = Some(active);
            return;
        }
        let step = active.run.next(reply.answer);
        self.run = Some(active);
        self.drive(step, now);
    }

    // ---- disconnect and reconnect (§7.6)

    /// Queues a disconnect or reconnect. None is sent while a cover is up
    /// (a display change would count against it, ADR 0223) or without a
    /// running helper. DDC pauses from here (§7.3).
    fn queue_config(&mut self, request: ConfigRequest, reply: Reply, now: Mono) {
        let refused = if self.quiet.frozen().is_some() {
            Some(Error::Conflict(muster_agent::display!(
                daemon_errors::DISPLAYS_NOT_CHANGED_WHILE_COVER_UP
            )))
        } else if !matches!(self.helper, HelperState::Running { .. }) {
            Some(Error::Unavailable(muster_agent::display!(
                daemon_errors::MONITORS_HELPER_NOT_RUNNING
            )))
        } else {
            None
        };
        match refused {
            Some(error) => {
                let _ = reply.send(Err(error));
            }
            None => self.configs.push_back((request, reply)),
        }
        self.sync_configuring(now);
    }

    /// A reconfiguration Muster issues pauses DDC from before it is sent,
    /// as a Muster-issued lock does, not from its callback: from the moment
    /// a configuration is queued until the last one is answered, and then
    /// for the settle time (§7.3).
    fn sync_configuring(&mut self, now: Mono) {
        let running = self.config.is_some() || !self.configs.is_empty();
        self.quiet.signal(QuietSignal::Configuring(running), now);
    }

    /// Whether a DDC request sent to this helper is unanswered.
    fn ddc_in_flight(&self) -> bool {
        self.ddc_log
            .iter()
            .any(|entry| entry.generation == self.generation && entry.result.is_none())
    }

    /// Whether a disconnect or reconnect of `uuid` is waiting or running.
    fn configuring_display(&self, uuid: &str) -> bool {
        self.config
            .as_ref()
            .is_some_and(|flight| flight.request.uuid == uuid)
            || self.configs.iter().any(|(request, _)| request.uuid == uuid)
    }

    /// The displays that stay active: the active ones listed, less those
    /// this Mac disconnected.
    fn staying(&self) -> BTreeSet<String> {
        self.inventory
            .active()
            .into_iter()
            .filter(|uuid| !disconnect::hidden(&self.disconnected, uuid))
            .collect()
    }

    /// Sends the next configuration, one at a time, once no DDC request is
    /// unanswered: none is sent while one waits, and one already sent
    /// finishes before the display configuration starts, so no I2C
    /// transaction runs during it (§7.3).
    fn start_config(&mut self, helper: &Arc<dyn Helper>, now: Mono) {
        while self.config.is_none() && !self.configs.is_empty() && !self.ddc_in_flight() {
            let Some((request, reply)) = self.configs.pop_front() else {
                break;
            };
            let configuration = match self.prepare_config(&request) {
                Ok(configuration) => configuration,
                Err(error) => {
                    log::info!(
                        "monitors: not going to {} display {}: {error}",
                        request.verb(),
                        request.uuid
                    );
                    let _ = reply.send(Err(error));
                    continue;
                }
            };
            log::info!(
                "monitors: asking the helper to {} display {}{} (last id {}, gone {:?})",
                request.verb(),
                request.uuid,
                if configuration.recover {
                    " as a recovery"
                } else {
                    ""
                },
                configuration.last_id,
                configuration.gone
            );
            self.config_seq += 1;
            let id = self.config_seq;
            // The ping allows the longer deadline from before the request
            // reaches the helper's main thread.
            self.configuring.store(true, Ordering::Release);
            self.config = Some(InFlight { id, request, reply });
            let (helper, tx) = (helper.clone(), self.tx.clone());
            tokio::spawn(async move {
                let answer = helper.configure(configuration).await;
                post(&tx, Msg::Configured { id, answer });
            });
        }
        self.sync_configuring(now);
    }

    /// Checks a request against musterd's own list and, for a disconnect,
    /// records the display before the helper is asked, so a display that
    /// goes away is never left with nothing to reconnect it from.
    fn prepare_config(&mut self, request: &ConfigRequest) -> Result<Configuration, Error> {
        if !self.can_configure {
            return Err(no_configuration());
        }
        let uuid = &request.uuid;
        if request.enabled {
            let Some(last_id) = self
                .disconnected
                .iter()
                .find(|d| d.uuid == *uuid)
                .map(|d| d.last_id)
            else {
                return Err(not_disconnected(uuid));
            };
            if let Some(episode) = request.recover {
                self.recovery_sending(episode, uuid)?;
            }
            return Ok(Configuration {
                uuid: uuid.clone(),
                enabled: true,
                last_id,
                gone: Vec::new(),
                recover: request.recover.is_some(),
            });
        }
        if disconnect::hidden(&self.disconnected, uuid) {
            return Err(Error::Conflict(muster_agent::display!(
                daemon_errors::DISPLAY_ALREADY_DISCONNECTED,
                uuid = uuid
            )));
        }
        let Some(display) = self.inventory.get(uuid).cloned() else {
            return Err(unknown(uuid));
        };
        disconnect::check(uuid, &self.staying(), true).map_err(|_| last_display())?;
        let mut list = self.disconnected.clone();
        disconnect::remember(
            &mut list,
            Disconnected::new(
                uuid,
                display.id,
                display.name.as_deref().unwrap_or_default(),
                display.built_in,
            ),
        );
        self.records.save_disconnected(&list)?;
        self.disconnected = list;
        // Only a remembered display the latest list showed can still be
        // listed active without having come back; one it did not show was
        // away, so if the helper finds it active it is back and does stay.
        // That also keeps `gone` within the helper's limit however many
        // displays are remembered.
        Ok(Configuration {
            uuid: uuid.clone(),
            enabled: false,
            last_id: display.id,
            gone: self
                .disconnected
                .iter()
                .filter(|d| d.uuid != *uuid && self.shown.contains(&d.uuid))
                .map(|d| d.uuid.clone())
                .collect(),
            recover: false,
        })
    }

    fn configured(&mut self, id: u64, answer: Result<Body, CallError>, now: Mono) {
        let Some(InFlight { request, reply, .. }) = self.config.take_if(|flight| flight.id == id)
        else {
            return;
        };
        self.configuring.store(false, Ordering::Release);
        self.sync_configuring(now);
        let uuid = request.uuid.as_str();
        let answer = configured(answer);
        if let Some(episode) = request.recover {
            self.recovery_answered(episode, uuid, answer.as_ref().copied(), now);
        }
        match answer {
            Ok(display) => {
                if request.enabled {
                    log::info!(
                        "monitors: display {uuid} (id {display}) reconnected; it leaves the list once a display list shows it active"
                    );
                    // A call that succeeded does not prove the display came
                    // back (an ID the system no longer gives it). Marked seen
                    // gone, the next list drops it if it shows the display
                    // active, and keeps it for Try Again or Forget if not.
                    if let Some(entry) = self.disconnected.iter_mut().find(|d| d.uuid == uuid) {
                        if !entry.seen_gone || entry.last_id != display {
                            entry.seen_gone = true;
                            entry.last_id = display;
                            self.save_disconnected();
                        }
                    }
                } else {
                    log::info!(
                        "monitors: display {uuid} (id {display}) disconnected for this session"
                    );
                    // The ID it was configured under is the reconnect's hint.
                    if let Some(entry) = self.disconnected.iter_mut().find(|d| d.uuid == uuid) {
                        if entry.last_id != display {
                            entry.last_id = display;
                            self.save_disconnected();
                        }
                    }
                }
                // Answered once the list shows the change.
                match self.want_list() {
                    Wait::List => self.lists.next.push(reply),
                    _ => self.replies.push(reply),
                }
            }
            Err(error) => {
                if request.recover.is_some() {
                    // The recovery logged it; the next list decides what
                    // comes next.
                    self.want_list();
                } else {
                    log::warn!(
                        "monitors: could not {} display {uuid}: {error}",
                        request.verb()
                    );
                }
                if !request.enabled {
                    if error.may_have_changed() {
                        log::warn!(
                            "monitors: display {uuid} may be disconnected; it stays listed so it can be reconnected"
                        );
                    } else if disconnect::forget(&mut self.disconnected, uuid) {
                        self.save_disconnected();
                    }
                }
                let _ = reply.send(Err(configuration_error(&request, error)));
            }
        }
    }

    fn save_disconnected(&self) {
        if let Err(error) = self.records.save_disconnected(&self.disconnected) {
            log::warn!("monitors: cannot save the disconnected displays: {error}");
        }
    }

    /// Whether `uuid` can be disconnected now, as the panel shows it.
    fn disconnect_state(&self, uuid: &str, staying: &BTreeSet<String>) -> v1::MonitorDisconnect {
        match disconnect::check(uuid, staying, self.can_configure) {
            Ok(()) => v1::MonitorDisconnect::Allowed,
            Err(disconnect::Refused::LastDisplay) => v1::MonitorDisconnect::LastDisplay,
            Err(disconnect::Refused::Unavailable) => v1::MonitorDisconnect::Unavailable,
        }
    }

    // ---- the DDC log

    fn log_start(&mut self, uuid: &str, op: DdcOp, cause: DdcCause, now: Mono) -> u64 {
        self.ddc_seq += 1;
        let entry = DdcEntry {
            seq: self.ddc_seq,
            generation: self.generation,
            mono_ms: now.0,
            unix_ms: unix_ms(),
            uuid: uuid.to_owned(),
            op,
            cause,
            result: None,
        };
        log::info!(target: DDC_LOG_TARGET, "{entry}");
        if self.ddc_log.len() == DDC_LOG_LEN {
            self.ddc_log.pop_front();
        }
        self.ddc_log.push_back(entry);
        self.ddc_seq
    }

    fn log_end(&mut self, seq: u64, result: Result<(), Failure>) {
        if let Some(entry) = self
            .ddc_log
            .iter_mut()
            .find(|entry| entry.seq == seq && entry.result.is_none())
        {
            entry.result = Some(result);
            log::info!(target: DDC_LOG_TARGET, "{entry}");
        }
    }

    // ---- the loop

    /// Everything that may happen now without a message.
    fn pump(&mut self, now: Mono) {
        if matches!(self.helper, HelperState::Down) && self.may_start(now) {
            self.launch();
        }
        if self.flowbar {
            // Stored levels are dropped. Dims and restores stay in the record
            // and wait (below), so they go back once the sync stops.
            for uuid in self.controller.drop_reapplies() {
                log::info!("monitors: Flowbar syncs brightness; not putting {uuid}'s level back");
            }
        }
        // Before the list and the configuration it may ask for (ADR 0448).
        self.recover(now);
        let HelperState::Running { helper, .. } = &self.helper else {
            return;
        };
        let helper = helper.clone();
        if self.lists.running.is_none() {
            let coalesced = self.coalescer.poll(now);
            if coalesced || self.lists.wanted {
                self.start_list(&helper, coalesced);
            }
        }
        if self.listed_once {
            self.start_config(&helper, now);
        }
        if !self.flowbar_known {
            // The first look at Flowbar takes moments; until then nothing is
            // written, so no stored level goes back over Flowbar's sync.
            return;
        }
        self.run_due(now);
        for write in self.controller.next_writes(&self.quiet, now) {
            self.send_write(&helper, write, now);
        }
        if !self.flowbar && self.quiet.settled(now) {
            self.reapply_dims(&helper, now);
            self.start_restore(now);
        }
    }

    /// Whether a stopped helper may start: never under a cover; after one,
    /// once the displays have been steady for the settle time (§7.4), asleep
    /// or not: it only lists them, and nothing is put back until they have
    /// settled awake. While no display is active the ones this Mac
    /// disconnected may read asleep for as long as that lasts, and the
    /// recovery needs the helper (ADR 0448). After a crash, once the backoff
    /// has passed.
    fn may_start(&self, now: Mono) -> bool {
        self.quiet.frozen().is_none()
            && (!self.stopped_for_cover || now >= self.quiet.steady_at())
            && self.restart_at.is_none_or(|at| at <= now)
    }

    /// The next time something may happen without a message.
    fn next_wake(&self, now: Mono) -> Option<Mono> {
        // The settle end also lets a helper stopped for a cover start again.
        let mut wakes = vec![
            self.quiet.opens_at(now),
            self.quiet.settles_at(now),
            self.recovering.wake,
        ];
        match &self.helper {
            HelperState::Down => {
                if self.quiet.frozen().is_none() {
                    wakes.push(self.restart_at);
                    if self.stopped_for_cover {
                        wakes.push(Some(self.quiet.steady_at()));
                    }
                }
            }
            HelperState::Running { .. } => {
                wakes.push(self.controller.next_due(&self.quiet, now));
                if self.lists.running.is_none() {
                    wakes.push(self.coalescer.due());
                }
                if let Some(active) = &self.run {
                    wakes.push(active.ddc_due.map(|(at, _)| at));
                }
                if !self.flowbar {
                    wakes.extend(self.dim_needs.values().map(|need| need.retry_at));
                    if self.run.is_none() {
                        wakes.extend(self.restore_retry.values().map(|at| Some(*at)));
                    }
                }
            }
            HelperState::Starting | HelperState::Stopping => {}
        }
        wakes.into_iter().flatten().filter(|at| *at > now).min()
    }

    /// Publishes the status if it changed, and returns it.
    fn publish(&mut self, now: Mono) -> v1::MonitorsStatus {
        let mut status = self.project(now);
        if self.last.as_ref() != Some(&status) {
            self.last = Some(status.clone());
            self.rev += 1;
            status.rev = self.rev;
            self.published.send_replace(status.clone());
        } else {
            status.rev = self.rev;
        }
        status
    }

    fn project(&self, now: Mono) -> v1::MonitorsStatus {
        let staying = self.staying();
        v1::MonitorsStatus {
            panels: self
                .inventory
                .displays()
                .iter()
                .filter(|display| !disconnect::hidden(&self.disconnected, &display.uuid))
                .map(|display| self.panel(display, &staying, now))
                .collect(),
            disconnected: self
                .disconnected
                .iter()
                .map(|display| v1::MonitorPanel {
                    uuid: display.uuid.clone(),
                    name: display.name.clone(),
                    built_in: display.built_in,
                    ..v1::MonitorPanel::default()
                })
                .collect(),
            ask_before_dim: self.ask_before_dim,
            rev: 0,
            flowbar_brightness_sync: self.flowbar,
            listed: self.listed_once,
        }
    }

    fn panel(
        &self,
        display: &DisplayRecord,
        staying: &BTreeSet<String>,
        now: Mono,
    ) -> v1::MonitorPanel {
        let state = self.controller.state(&display.uuid, &self.quiet, now);
        let method = state.as_ref().and_then(|state| state.method);
        let block = if self.quiet.frozen().is_some() {
            v1::MonitorBlock::Covered
        } else if self.quiet.locked() {
            v1::MonitorBlock::Locked
        } else if self.session.asleep() || display.asleep {
            v1::MonitorBlock::Asleep
        } else if method.is_none() {
            v1::MonitorBlock::NoControl
        } else {
            v1::MonitorBlock::None
        };
        let applied = state.as_ref().and_then(|state| state.applied);
        let target = state.as_ref().and_then(|state| state.target);
        let write = match state.as_ref().map_or(WriteState::Idle, |state| state.write) {
            WriteState::Idle => v1::MonitorWrite::Idle,
            WriteState::Pending => v1::MonitorWrite::Pending,
            WriteState::Deferred => v1::MonitorWrite::Deferred,
            WriteState::Failed => v1::MonitorWrite::Failed,
            WriteState::Stale => v1::MonitorWrite::Stale,
        };
        v1::MonitorPanel {
            uuid: display.uuid.clone(),
            name: display.name.clone().unwrap_or_default(),
            built_in: display.built_in,
            main: display.main,
            method: match method {
                None => v1::MonitorMethod::None,
                Some(Method::DisplayServices) => v1::MonitorMethod::DisplayServices,
                Some(Method::Ddc) => v1::MonitorMethod::Ddc,
                Some(Method::Gamma) => v1::MonitorMethod::Software,
            } as i32,
            has_level: applied.is_some(),
            level: applied.unwrap_or_default(),
            has_target: target.is_some(),
            target: target.unwrap_or_default(),
            write: write as i32,
            block: block as i32,
            dimmed: self
                .record
                .get(&display.uuid)
                .is_some_and(|entry| matches!(entry.origin, Origin::DeskDim { .. })),
            ddc_available: state.as_ref().is_some_and(|state| state.ddc_available),
            ddc_enabled: state.as_ref().is_some_and(|state| state.ddc_enabled),
            points_w: display.points.width,
            points_h: display.points.height,
            pixels_w: display.pixels.width,
            pixels_h: display.pixels.height,
            refresh_hz: display.refresh_hz,
            width_mm: display.physical_mm.width,
            height_mm: display.physical_mm.height,
            read_unix_ms: self
                .read_unix
                .get(&display.uuid)
                .copied()
                .unwrap_or_default(),
            disconnect: self.disconnect_state(&display.uuid, staying) as i32,
        }
    }
}

/// When a request is answered.
enum Wait {
    Now,
    /// After the next display list read.
    List,
    /// After the display configuration, then the next list read.
    Configure(ConfigRequest),
}

fn unknown(uuid: &str) -> Error {
    Error::NotFound(muster_agent::display!(
        daemon_errors::NO_DISPLAY_ON_MAC,
        uuid = uuid
    ))
}

fn not_disconnected(uuid: &str) -> Error {
    Error::NotFound(muster_agent::display!(
        daemon_errors::DISPLAY_NOT_LISTED_DISCONNECTED,
        uuid = uuid
    ))
}

fn last_display() -> Error {
    Error::Conflict(muster_agent::display!(daemon_errors::KEEP_ONE_DISPLAY))
}

fn no_configuration() -> Error {
    Error::Unavailable(muster_agent::display!(
        daemon_errors::NO_DISPLAY_CONFIGURATION_CALL
    ))
}

/// The answer to a disconnect or reconnect that did not complete.
fn configuration_error(request: &ConfigRequest, error: ConfigureError) -> Error {
    let uuid = &request.uuid;
    match error {
        ConfigureError::Refused(Refusal::LastDisplay) => last_display(),
        ConfigureError::Refused(Refusal::UnknownDisplay) => Error::NotFound(
            muster_agent::display!(daemon_errors::DISPLAY_NOT_FOUND, uuid = uuid),
        ),
        ConfigureError::Refused(Refusal::NoControl) => no_configuration(),
        ConfigureError::Refused(Refusal::DisplayActive) => Error::Conflict(muster_agent::display!(
            daemon_errors::DISPLAY_NOT_RECONNECTED_OTHER_ACTIVE,
            uuid = uuid
        )),
        ConfigureError::Failed {
            step: ConfigurationStep::Complete,
            ..
        }
        | ConfigureError::Unanswered(_) => Error::UnknownOutcome(muster_agent::display!(
            daemon_errors::DISPLAY_CHANGE_UNKNOWN,
            verb = request.verb(),
            uuid = uuid,
            error = error
        )),
        error => Error::Unavailable(muster_agent::display!(
            daemon_errors::DISPLAY_CHANGE_FAILED,
            verb = request.verb(),
            uuid = uuid,
            error = error
        )),
    }
}

fn result_of(result: WriteResult) -> Result<(), Failure> {
    match result {
        WriteResult::Verified => Ok(()),
        WriteResult::Failed(failure) => Err(failure),
    }
}
