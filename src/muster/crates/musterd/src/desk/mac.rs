//! The desk engine's side of the macOS input adapter (ADR 0429).
//!
//! The target engine and the shim handle live on the engine thread of
//! `muster_platform::macos::desk_input` (ADR 0424), the only thread that
//! uses the handle (R37). The desk engine reaches them through jobs
//! ([`Runner`]), and the engine thread reports back through one channel
//! ([`Message`]). This module does the hand-offs ADR 0424 left to the desk
//! layer:
//!
//! - **Lifecycle and readiness (R143).** The engine thread starts with the
//!   desk service, whether or not sharing is on, so this Mac's displays are
//!   known; it posts nothing without a visitor and runs no tap until this
//!   Mac's capture is armed. Displays and Secure Input are polled whenever
//!   the engine thread runs, paused or not, so a display change on a Mac
//!   whose sharing is off or stopped still reaches its peers (ADR 0451).
//!   Which displays are built in is read from the shim's display list on
//!   the engine thread at the start and after every display change
//!   (`built_in_flags`); the engine thread's panels do not say. It starts
//!   preparing; a job replays the crash record (R144), applies a recorded
//!   inhibit (R94) and measures the capabilities, which make it ready.
//!   Five seconds without readiness are reported once. A failure ends the
//!   thread, which destroys the handle and restores local control; only
//!   the owner restarts it, by turning sharing off and on, never a loop.
//!   A thread that ends without reporting (a panic, whose unwinding
//!   destroys the handle) is the same failure: the end of its sink tells
//!   this side ([`ThreadEnd`]).
//! - **Inbound input (R32).** One `InboundQueue` per stream between PeerLink
//!   and the engine thread, moved with one job when it goes from empty to
//!   non-empty; at most one such job per stream is pending. A pointer-only
//!   visitor's placements (R92) travel the same way: only the latest is
//!   kept, and it moves with the stream's buffer.
//! - **The tap retry (R87).** `TAP_REENABLE_FAILED` stops the tap and
//!   starts it again after 3 s, at most three times a minute; then it is an
//!   adapter failure.
//! - **Exit (R144).** An orderly stop joins the engine thread, which
//!   destroys the handle (`muster_input_destroy`) before the daemon exits.
//! - **Permissions (R102, R104, R105).** The engine thread reads the grants
//!   for musterd itself when it prepares, every [`PERMISSIONS_EVERY`] and
//!   after a request; the last read is kept for `DeviceState` and
//!   `DeskStatus`. It never prompts by itself.
//! - **This Mac's capture (S9 part 3).** Arming, disarming, the view and
//!   recalls travel as jobs. A disarm, the arm asked for after it, the
//!   latest view and a recall that a full job queue refused wait here, in
//!   that order, and are queued again at the next tick: an arm never
//!   overtakes a disarm (R96), and a view equal to the one queued last is
//!   not queued again. The engine thread's answers, its outputs and its
//!   samples of this Mac's own use come back as [`Effect`]s; the answer to
//!   an arm that a later disarm overtook is dropped. A visitor's stream is
//!   seated in the engine thread's arbitration when it opens and unseated
//!   when it closes, so this Mac's own input takes it back (R8 item 1,
//!   R149).
//! - **The desk engine's end.** A desk engine that ends without its orderly
//!   stop (its task panicked) drops this side, which stops the engine
//!   thread: it must not keep this Mac's capture armed, and its input
//!   suppressed, with nobody reading what it reports.
//!
//! The same wiring drives the fake adapter on an engine thread of the same
//! kind ([`Spawner::Fake`]), so tests cover it without a tap, a posted
//! event or a permission.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use muster_core::DeviceId;
use muster_desk::doc::InventoryPanel;
use muster_desk::event::{DeskEvent, DeskPoint, Epoch};
use muster_desk::policy::{
    self, AdapterFailure, Clock, Inhibit, InhibitAck, InputCapabilities, Member, Readiness,
    ReadinessState, Recovery, Report, TapRetry, TapRetryPlan,
};
use muster_desk::rate::{Enqueued, InboundQueue};
use muster_desk::shim::{InputPermissions, Shim, ShimError, ShimResult};
use muster_desk::source::{EscapeKind, Outgoing};
use muster_desk::validate::{Gates, MAX_MESSAGE_BYTES};
use muster_desk::{Panel, Refusal, ReleaseTrigger, TargetConfig, TargetEngine, Topology};
use muster_platform::macos::desk_input::{
    self, CallError, EngineConfig, EngineEvent, EngineShim, EngineThread, JOB_CAPACITY, UptimeClock,
};
use tokio::sync::mpsc;

use super::capture::{CaptureAck, CaptureView, LocalSample};
use super::fake::{FakeAdapter, FakeDisplay, Injected};
use super::held::HeldFile;
use super::session::Feed;

/// How often the engine thread reads the input permissions again (R105:
/// at least every 5 s while Settings shows them).
const PERMISSIONS_EVERY: Duration = Duration::from_secs(5);

/// What a job may use on the engine thread.
pub(crate) trait Side {
    /// The target engine and the shim it injects through.
    fn parts(&mut self) -> (&mut TargetEngine, &mut dyn Shim);
    /// The engine thread's clock, which the target engine's times use.
    fn now_ns(&mut self) -> u64;
    /// Readiness: permissions and, when `capture`, the filtering tap (R143).
    fn prepare(&mut self, capture: bool) -> ShimResult<InputCapabilities>;
    /// Secure Input and displays are polled while `active` (R73, R133).
    /// This side keeps it true for the whole run of the engine thread,
    /// whatever the desk's run state (ADR 0451).
    fn set_active(&mut self, active: bool);
    /// An adapter failure: the thread stops and destroys the handle.
    fn fail(&mut self, failure: AdapterFailure);
    /// The tap retry: the filtering tap starts again (R87).
    fn start_tap(&mut self) -> ShimResult<u64>;
    /// A filtering tap runs (a second `tap_start` would be refused).
    fn tap_running(&self) -> bool;
    /// This Mac's capture (S9 part 3); see `desk_input::Engine`.
    fn capture_arm(&mut self, epoch: Epoch, topology: Topology, members: &[Member], fresh: bool);
    fn capture_disarm(&mut self, trigger: ReleaseTrigger, stop_tap: bool);
    fn set_view(&mut self, topology: Topology, members: &[Member]);
    fn recall(&mut self, from: &DeviceId, trigger: ReleaseTrigger);
    /// Seats a visitor whose stream opened here (R149); false if refused.
    fn seat(&mut self, visitor: &DeviceId, at: DeskPoint) -> bool;
    fn unseat(&mut self, visitor: &DeviceId);
    fn unseat_all(&mut self);
    /// Reports this Mac's own use of its input at home (R151).
    fn local_use(&mut self);
    /// Before a visitor's events are processed (R114, R115).
    fn sync_dissociated(&mut self);
}

impl<S: EngineShim + 'static, C: Clock + 'static> Side for desk_input::Engine<S, C> {
    fn parts(&mut self) -> (&mut TargetEngine, &mut dyn Shim) {
        (&mut self.target, &mut self.shim)
    }

    fn now_ns(&mut self) -> u64 {
        desk_input::Engine::now_ns(self)
    }

    fn prepare(&mut self, capture: bool) -> ShimResult<InputCapabilities> {
        desk_input::Engine::prepare(self, capture)
    }

    fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    fn fail(&mut self, failure: AdapterFailure) {
        desk_input::Engine::fail(self, failure);
    }

    fn start_tap(&mut self) -> ShimResult<u64> {
        desk_input::Engine::start_tap(self)
    }

    fn tap_running(&self) -> bool {
        desk_input::EngineShim::tap_running(&self.shim)
    }

    fn capture_arm(&mut self, epoch: Epoch, topology: Topology, members: &[Member], fresh: bool) {
        desk_input::Engine::capture_arm(self, epoch, topology, members, fresh);
    }

    fn capture_disarm(&mut self, trigger: ReleaseTrigger, stop_tap: bool) {
        desk_input::Engine::capture_disarm(self, trigger, stop_tap);
    }

    fn set_view(&mut self, topology: Topology, members: &[Member]) {
        desk_input::Engine::set_view(self, topology, members);
    }

    fn recall(&mut self, from: &DeviceId, trigger: ReleaseTrigger) {
        desk_input::Engine::recall(self, from, trigger);
    }

    fn seat(&mut self, visitor: &DeviceId, at: DeskPoint) -> bool {
        desk_input::Engine::seat(self, visitor, at)
    }

    fn unseat(&mut self, visitor: &DeviceId) {
        desk_input::Engine::unseat(self, visitor);
    }

    fn unseat_all(&mut self) {
        desk_input::Engine::unseat_all(self);
    }

    fn local_use(&mut self) {
        desk_input::Engine::local_use(self);
    }

    fn sync_dissociated(&mut self) {
        desk_input::Engine::sync_dissociated(self);
    }
}

/// A job for the engine thread.
pub(crate) type Job = Box<dyn FnOnce(&mut dyn Side) + Send>;

/// An engine thread, as the desk engine and the will-sleep hook drive it.
pub(crate) trait Runner: Send + Sync {
    /// Queues `job`; never blocks. `Full` when the thread is behind.
    fn run(&self, job: Job) -> Result<(), CallError>;
    /// Stops the thread and waits until it destroyed the handle (R144).
    fn stop(&self);
}

/// Runs `job` on the engine thread and waits up to `timeout` for its
/// result: the will-sleep release and the Locked Use inhibit (R94).
pub(crate) fn call<R: Send + 'static>(
    runner: &dyn Runner,
    job: impl FnOnce(&mut dyn Side) -> R + Send + 'static,
    timeout: Duration,
) -> Result<R, CallError> {
    let (answer, answered) = std_mpsc::sync_channel(1);
    runner.run(Box::new(move |side| {
        let _ = answer.send(job(side));
    }))?;
    answered.recv_timeout(timeout).map_err(|error| match error {
        std_mpsc::RecvTimeoutError::Timeout => CallError::TimedOut,
        std_mpsc::RecvTimeoutError::Disconnected => CallError::Stopped,
    })
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The macOS input adapter's engine thread.
struct Real(Mutex<Option<EngineThread>>);

impl Runner for Real {
    fn run(&self, job: Job) -> Result<(), CallError> {
        match lock(&self.0).as_ref() {
            Some(thread) => thread.run(move |engine| job(engine)),
            None => Err(CallError::Stopped),
        }
    }

    fn stop(&self) {
        let thread = lock(&self.0).take();
        if let Some(thread) = thread {
            if thread.stop().is_err() {
                log::warn!("desk: the input engine thread panicked; its handle was destroyed");
            }
        }
    }
}

type FakeJob = desk_input::Job<FakeAdapter, UptimeClock>;

/// The fake adapter on an engine thread that runs the same loop as the
/// macOS adapter's (`Engine::start`, `serve`, `shutdown`), without a handle.
struct FakeThread {
    jobs: std_mpsc::SyncSender<FakeJob>,
    stop: Arc<AtomicBool>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl FakeThread {
    fn spawn(
        device: DeviceId,
        shim: FakeAdapter,
        sink: desk_input::Sink,
        mut stopped: impl FnMut(EngineEvent) + Send + 'static,
    ) -> Result<FakeThread, String> {
        let (jobs, receiver) = std_mpsc::sync_channel::<FakeJob>(JOB_CAPACITY);
        let stop = Arc::new(AtomicBool::new(false));
        let (started, started_rx) = std_mpsc::sync_channel(1);
        let stopping = stop.clone();
        let join = std::thread::Builder::new()
            .name("muster-desk-fake-input".into())
            .spawn(move || {
                let mut engine = desk_input::Engine::new(
                    device,
                    TargetConfig::default(),
                    shim,
                    UptimeClock,
                    sink,
                );
                engine.start();
                let _ = started.send(());
                let failure = engine.serve(&receiver, &stopping);
                engine.shutdown();
                stopped(EngineEvent::Stopped {
                    failure,
                    destroyed: Ok(()),
                });
            })
            .map_err(|error| error.to_string())?;
        started_rx
            .recv()
            .map_err(|_| "the fake engine thread ended while starting".to_string())?;
        Ok(FakeThread {
            jobs,
            stop,
            join: Mutex::new(Some(join)),
        })
    }
}

impl Runner for FakeThread {
    fn run(&self, job: Job) -> Result<(), CallError> {
        self.jobs
            .try_send(Box::new(move |engine| job(engine)))
            .map_err(|error| match error {
                std_mpsc::TrySendError::Full(_) => CallError::Full,
                std_mpsc::TrySendError::Disconnected(_) => CallError::Stopped,
            })?;
        if let Some(join) = lock(&self.join).as_ref() {
            join.thread().unpark();
        }
        Ok(())
    }

    fn stop(&self) {
        let join = lock(&self.join).take();
        if let Some(join) = join {
            self.stop.store(true, Ordering::Release);
            join.thread().unpark();
            let _ = join.join();
        }
    }
}

impl Drop for FakeThread {
    fn drop(&mut self) {
        Runner::stop(self);
    }
}

/// What starts the engine thread.
pub(crate) enum Spawner {
    /// The macOS input adapter (`muster_input_create`).
    Mac,
    /// The fake adapter, for tests.
    Fake(Box<FakeSpawner>),
}

/// The fake adapter to run first; a restart runs a sibling of `template`,
/// which shares its record of injections and its displays.
pub(crate) struct FakeSpawner {
    first: Mutex<Option<FakeAdapter>>,
    template: FakeAdapter,
}

impl Spawner {
    pub(crate) fn fake(adapter: FakeAdapter) -> Spawner {
        Spawner::Fake(Box::new(FakeSpawner {
            template: adapter.sibling(),
            first: Mutex::new(Some(adapter)),
        }))
    }

    fn spawn(
        &self,
        device: DeviceId,
        run: u64,
        tx: mpsc::UnboundedSender<Message>,
    ) -> Result<Arc<dyn Runner>, String> {
        let events = tx.clone();
        let end = ThreadEnd {
            tx: tx.clone(),
            run,
        };
        let sink = move |event| {
            // The sink owns the guard, so it ends with the engine thread.
            let _ = &end;
            let _ = events.send(Message {
                run,
                kind: Kind::Engine(event),
            });
        };
        match self {
            Spawner::Mac => EngineThread::spawn(EngineConfig::new(device), sink)
                .map(|thread| Arc::new(Real(Mutex::new(Some(thread)))) as Arc<dyn Runner>)
                .map_err(|error| format!("{error:?}")),
            Spawner::Fake(fake) => {
                let shim = lock(&fake.first)
                    .take()
                    .unwrap_or_else(|| fake.template.sibling());
                let stopped = move |event| {
                    let _ = tx.send(Message {
                        run,
                        kind: Kind::Engine(event),
                    });
                };
                FakeThread::spawn(device, shim, Box::new(sink), stopped)
                    .map(|thread| Arc::new(thread) as Arc<dyn Runner>)
            }
        }
    }

    /// The fake adapter's record of injections; empty for the macOS one.
    fn log(&self) -> Arc<Mutex<Vec<Injected>>> {
        match self {
            Spawner::Mac => Arc::default(),
            Spawner::Fake(fake) => fake.template.log(),
        }
    }

    /// The fake adapter's displays, which tests change as a hotplug would.
    fn displays(&self) -> Option<Arc<Mutex<Vec<FakeDisplay>>>> {
        match self {
            Spawner::Mac => None,
            Spawner::Fake(fake) => Some(fake.template.displays_handle()),
        }
    }
}

/// Says that an engine thread ended, when its sink is dropped with it. A
/// thread that stops or fails reports `EngineEvent::Stopped` through the
/// same sink first; one that panicked reports nothing else, its jobs'
/// queue is gone and its unwinding destroyed the handle (R143).
struct ThreadEnd {
    tx: mpsc::UnboundedSender<Message>,
    run: u64,
}

impl Drop for ThreadEnd {
    fn drop(&mut self) {
        let _ = self.tx.send(Message {
            run: self.run,
            kind: Kind::Ended,
        });
    }
}

/// What the engine thread and its jobs report, tagged with the start they
/// belong to: a message from an earlier start is stale.
pub(crate) struct Message {
    run: u64,
    kind: Kind,
}

enum Kind {
    Spawned(Result<Arc<dyn Runner>, String>),
    Engine(EngineEvent),
    Prepared {
        capabilities: ShimResult<InputCapabilities>,
        recovery: Recovery,
        inhibit: Option<InhibitAck>,
    },
    OpenFailed {
        source: DeviceId,
        generation: u64,
        refusal: Refusal,
    },
    /// The visitor's stream opened, but this Mac's own input holds this
    /// Mac (R149): the stream was closed again.
    SeatRefused {
        source: DeviceId,
        generation: u64,
    },
    TapStarted(ShimResult<u64>),
    /// Which displays are built in, by display UUID ([`built_in_flags`]).
    BuiltIn(HashMap<String, bool>),
    /// The engine thread's sink was dropped: the thread ended ([`ThreadEnd`]).
    Ended,
}

/// What the desk engine must do after a [`Message`].
pub(crate) enum Effect {
    /// This Mac's usable displays changed: a new inventory (R72, R73).
    Panels(Vec<InventoryPanel>),
    /// The stream of an admitted visitor did not open on the engine thread.
    OpenFailed {
        source: DeviceId,
        generation: u64,
        refusal: Refusal,
    },
    /// The stream of an admitted visitor opened, but this Mac's own input
    /// is on its displays and not idle, or holds a key or button (R8 item
    /// 1, R149): the visitor is sent home.
    SeatRefused { source: DeviceId, generation: u64 },
    /// What this Mac's source engine emitted, in order (S9 part 3).
    Capture(Outgoing),
    /// What an arm or disarm did.
    CaptureAck(CaptureAck),
    /// This Mac's own use of its input at home (R151).
    LocalUse(LocalSample),
    /// Secure Input on this Mac turned on or off (R133). Only a running
    /// engine thread polls it, and a new one reports it only once it is
    /// on, so the end of a thread reports it off.
    SecureInput(bool),
}

/// This Mac's capture as the desk engine last asked for it, and what is
/// still to be queued for the engine thread.
#[derive(Default)]
struct Capture {
    /// The run epoch capture is wanted for, from the arm until the disarm.
    epoch: Option<Epoch>,
    /// The latest view; it goes with the arm, and later ones after it.
    view: Option<CaptureView>,
    /// The view last queued; an equal one is not queued again.
    queued: Option<CaptureView>,
    /// A disarm a full job queue refused: the first trigger asked for (it
    /// releases the crossing) and whether the latest one stops the tap. It
    /// is queued before [`Capture::arm`].
    disarm: Option<(ReleaseTrigger, bool)>,
    /// An arm asked for after every disarm, which a full job queue refused.
    arm: Option<Epoch>,
    /// The owner started sharing since the last arm was queued (R87).
    fresh: bool,
    /// The filtering tap is wanted: capture was armed since the last
    /// disarm that ended sharing. Only then is a failed tap retried (R87).
    tap: bool,
    /// A recall a full job queue refused.
    recall: Option<(DeviceId, ReleaseTrigger)>,
    /// A sample of this Mac's own use is queued and has not run.
    sampling: Arc<AtomicBool>,
    /// Disarms asked for so far.
    disarms: u64,
    /// The arms queued and not answered yet, oldest first, each with
    /// [`Capture::disarms`] when it was queued: an arm a later disarm
    /// overtook is stale, and its answer is dropped.
    arms: VecDeque<u64>,
}

/// One stream's buffer between PeerLink and the engine thread (R32), with
/// the gates and panels its next job applies.
struct Inbound {
    queue: InboundQueue,
    gates: Gates,
    panels: Vec<Panel>,
    /// A job that moves the buffer is queued and has not started.
    scheduled: bool,
    /// The buffer overflowed with an event that must not be dropped: the
    /// stream is released before the rest is delivered.
    reset: bool,
    /// A pointer-only visitor's latest cursor placement and whether it is
    /// allowed (R92); an earlier one is replaced, never queued.
    placement: Option<(DeskPoint, bool)>,
}

/// The engine thread as the desk engine holds it.
pub(crate) struct ThreadSide {
    me: DeviceId,
    spawner: Arc<Spawner>,
    advertises: bool,
    runner: Arc<Mutex<Option<Arc<dyn Runner>>>>,
    tx: mpsc::UnboundedSender<Message>,
    rx: Option<mpsc::UnboundedReceiver<Message>>,
    /// The current start; messages of earlier ones are dropped.
    run: u64,
    /// An owner's restart is under way.
    starting: bool,
    origin: Instant,
    /// `DeskPolicy.enabled` at the last tick, to see the owner turn sharing
    /// on.
    enabled: Option<bool>,
    readiness: Readiness,
    retry: TapRetry,
    /// This Mac's capture (S9 part 3). The filtering tap starts with the
    /// first arm, never at readiness.
    capture: Capture,
    /// What the last arm that could not send measured (R44, R104), which
    /// readiness does not: it measures no tap.
    measured: Option<InputCapabilities>,
    panels: Vec<Panel>,
    /// Which of [`ThreadSide::panels`] are built in, by display UUID
    /// (ADR 0451).
    built_in: HashMap<String, bool>,
    inbound: HashMap<DeviceId, Arc<Mutex<Inbound>>>,
    held: Arc<Mutex<HeldFile>>,
    inhibit: Arc<Mutex<Inhibit>>,
    feed: Arc<Feed>,
    /// Whether the current engine thread was told to poll (it is told
    /// once per run, ADR 0451).
    active: Option<bool>,
    /// The engine thread's last permission read, which `Reach` shares.
    permissions: Arc<Mutex<Option<InputPermissions>>>,
    /// When this side last queued a permission read.
    permissions_read_ns: Option<u64>,
}

impl ThreadSide {
    pub(crate) fn new(
        me: DeviceId,
        spawner: Spawner,
        held: HeldFile,
        inhibit: Arc<Mutex<Inhibit>>,
        feed: Arc<Feed>,
    ) -> ThreadSide {
        let advertises = match &spawner {
            Spawner::Mac => true,
            Spawner::Fake(fake) => fake.template.advertises(),
        };
        let (tx, rx) = mpsc::unbounded_channel();
        ThreadSide {
            me,
            spawner: Arc::new(spawner),
            advertises,
            runner: Arc::default(),
            tx,
            rx: Some(rx),
            run: 0,
            starting: false,
            origin: Instant::now(),
            enabled: None,
            readiness: Readiness::default(),
            retry: TapRetry::default(),
            capture: Capture::default(),
            measured: None,
            panels: Vec::new(),
            built_in: HashMap::new(),
            inbound: HashMap::new(),
            held: Arc::new(Mutex::new(held)),
            inhibit,
            feed,
            active: None,
            permissions: Arc::default(),
            permissions_read_ns: None,
        }
    }

    pub(crate) fn advertises(&self) -> bool {
        self.advertises
    }

    /// The slot `Reach` reads the last permission read from, and a request
    /// writes.
    pub(crate) fn permissions_slot(&self) -> Arc<Mutex<Option<InputPermissions>>> {
        self.permissions.clone()
    }

    /// The last permission read, and whether musterd must restart before
    /// it takes effect (R104): from what the last arm that could not send
    /// measured of its tap, otherwise from readiness.
    pub(crate) fn permissions(&self) -> Option<(InputPermissions, bool)> {
        let read = (*lock(&self.permissions))?;
        let measured = self.measured.or_else(|| self.readiness.capabilities());
        let restart = super::adapter::restart_required(&read, measured.as_ref());
        Some((read, restart))
    }

    /// The slot the will-sleep hook and Locked Use read the runner from.
    pub(crate) fn runner_slot(&self) -> Arc<Mutex<Option<Arc<dyn Runner>>>> {
        self.runner.clone()
    }

    pub(crate) fn held(&self) -> Arc<Mutex<HeldFile>> {
        self.held.clone()
    }

    pub(crate) fn log(&self) -> Arc<Mutex<Vec<Injected>>> {
        self.spawner.log()
    }

    /// The channel the engine thread reports on; taken once by the desk
    /// engine's loop.
    pub(crate) fn take_messages(&mut self) -> Option<mpsc::UnboundedReceiver<Message>> {
        self.rx.take()
    }

    fn current(&self) -> Option<Arc<dyn Runner>> {
        lock(&self.runner).clone()
    }

    /// Readiness as the seat sees it (R143).
    pub(crate) fn readiness(&self) -> ReadinessState {
        self.readiness.state()
    }

    /// Ready, but macOS lets this process post no events (Post Event is
    /// not granted, R103): not a destination.
    pub(crate) fn cannot_inject(&self) -> bool {
        self.readiness.capabilities().is_some_and(|c| !c.inject)
    }

    pub(crate) fn inventory_panels(&self) -> Vec<InventoryPanel> {
        inventory(&self.me, &self.panels, &self.built_in)
    }

    /// The fake adapter's displays change; its engine thread notices them
    /// at its next display read (R73). Nothing for the macOS adapter.
    pub(crate) fn set_displays(&self, displays: Vec<FakeDisplay>) {
        if let Some(handle) = self.spawner.displays() {
            *lock(&handle) = displays;
        }
    }

    // -----------------------------------------------------------------------
    // Lifecycle (R143, R144)
    // -----------------------------------------------------------------------

    /// This side's clock: readiness and the tap retry run on it.
    fn now_ns(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    /// Starts the engine thread with the desk service and waits for its
    /// first display read, and up to a second for which displays are built
    /// in, so this Mac's first inventory is its real display set. A thread
    /// that does not start is an adapter failure.
    pub(crate) async fn start(&mut self) {
        let now = self.now_ns();
        if !self.readiness.start(now) {
            return;
        }
        self.run += 1;
        let (run, me, tx, spawner) = (self.run, self.me, self.tx.clone(), self.spawner.clone());
        let spawned = tokio::task::spawn_blocking(move || spawner.spawn(me, run, tx))
            .await
            .unwrap_or_else(|error| Err(error.to_string()));
        self.spawned(spawned);
        // The engine thread reports its displays before it is started.
        let mut early = Vec::new();
        if let Some(rx) = self.rx.as_mut() {
            while let Ok(message) = rx.try_recv() {
                early.push(message);
            }
        }
        for message in early {
            let _ = self.message(message);
        }
        if let Some(runner) = self.current() {
            let read = tokio::task::spawn_blocking(move || {
                call(&*runner, built_in_flags, Duration::from_secs(1))
            })
            .await;
            match read {
                Ok(Ok(Some(flags))) => self.built_in = flags,
                // The refresh `spawned` queued reports it later.
                _ => log::debug!("desk: which displays are built in is not known yet"),
            }
        }
    }

    /// Queues a read of which displays are built in; the answer comes back
    /// as [`Kind::BuiltIn`].
    fn refresh_built_in(&self, runner: &dyn Runner) {
        let (tx, run) = (self.tx.clone(), self.run);
        let job: Job = Box::new(move |side| {
            if let Some(flags) = built_in_flags(side) {
                let _ = tx.send(Message {
                    run,
                    kind: Kind::BuiltIn(flags),
                });
            }
        });
        if let Err(error) = runner.run(job) {
            log::debug!("desk: the built-in display read was not queued: {error:?}");
        }
    }

    /// The owner restarts a failed adapter without waiting for it.
    fn restart(&mut self) {
        let now = self.now_ns();
        self.readiness.restart_by_owner(now);
        self.run += 1;
        self.starting = true;
        let (run, me, tx, spawner) = (self.run, self.me, self.tx.clone(), self.spawner.clone());
        tokio::task::spawn_blocking(move || {
            let spawned = spawner.spawn(me, run, tx.clone());
            let _ = tx.send(Message {
                run,
                kind: Kind::Spawned(spawned),
            });
        });
    }

    fn spawned(&mut self, spawned: Result<Arc<dyn Runner>, String>) {
        self.starting = false;
        match spawned {
            // The thread ended before its start was handled (an owner's
            // restart reports it from another thread): it is not installed.
            Ok(runner) if matches!(self.readiness.state(), ReadinessState::Failed(_)) => {
                let held = self.held.clone();
                tokio::task::spawn_blocking(move || stop_runner(&*runner, &held));
            }
            Ok(runner) => {
                *lock(&self.runner) = Some(runner.clone());
                self.prepare(&*runner);
                self.refresh_built_in(&*runner);
            }
            Err(error) => {
                log::warn!("desk: the input adapter did not start: {error}");
                self.failed(AdapterFailure::Internal);
            }
        }
    }

    /// Every tick: a failed adapter restarts when the owner turns sharing
    /// on again (R143), readiness has a deadline, a tap retry may be due,
    /// a new engine thread is told to poll displays and Secure Input for
    /// its whole run (R73, R133, ADR 0451), and a buffer a full job queue
    /// left behind is moved.
    pub(crate) fn tick(&mut self, enabled: bool) {
        let now_ns = self.now_ns();
        let turned_on = enabled && self.enabled == Some(false);
        self.enabled = Some(enabled);
        let failed = matches!(self.readiness.state(), ReadinessState::Failed(_));
        if turned_on && failed && !self.starting {
            log::info!("desk: restarting the input adapter for its owner");
            self.restart();
        }
        if let Some(Report::InputCouldNotStart) = self.readiness.poll(now_ns) {
            log::warn!(
                "desk: keyboard and mouse input did not start within 5 s; check the Accessibility and Input Monitoring permissions"
            );
        }
        let Some(runner) = self.current() else {
            return;
        };
        // A retry due after sharing ended is dropped: the next arm starts
        // the tap.
        if self.retry.take_due(now_ns) && self.capture.tap {
            let (tx, run) = (self.tx.clone(), self.run);
            let job: Job = Box::new(move |side| {
                // An arm since the failure started the tap already: a
                // second `tap_start` would be refused (R140 item 12) and
                // count as a failed retry that stops the working tap.
                if side.tap_running() {
                    return;
                }
                let started = side.start_tap();
                let _ = tx.send(Message {
                    run,
                    kind: Kind::TapStarted(started),
                });
            });
            if runner.run(job).is_err() {
                self.tap_failed();
            }
        }
        self.flush_capture();
        // Polled whatever the desk's run state: a paused or stopped Mac's
        // display changes still reach its peers (ADR 0451). R73 asks for a
        // read at least every second while the desk is active; the reads
        // while it is not are extra. Nothing is armed or seated then, so
        // a read never releases anything in use.
        if self.active != Some(true)
            && runner
                .run(Box::new(move |side| side.set_active(true)))
                .is_ok()
        {
            self.active = Some(true);
        }
        let read_due = self
            .permissions_read_ns
            .is_none_or(|at| now_ns.saturating_sub(at) >= PERMISSIONS_EVERY.as_nanos() as u64);
        if read_due {
            let slot = self.permissions.clone();
            let read: Job = Box::new(move |side| {
                if let Ok(read) = side.parts().1.permissions() {
                    *lock(&slot) = Some(read);
                }
            });
            if runner.run(read).is_ok() {
                self.permissions_read_ns = Some(now_ns);
            }
        }
        let waiting: Vec<DeviceId> = self
            .inbound
            .iter()
            .filter(|(_, inbound)| {
                let inbound = lock(inbound);
                !inbound.scheduled && (!inbound.queue.is_empty() || inbound.placement.is_some())
            })
            .map(|(source, _)| *source)
            .collect();
        for source in waiting {
            self.schedule(&runner, &source);
        }
    }

    /// Forgets the engine thread: what it held went with its handle.
    fn forget(&mut self) -> Option<Arc<dyn Runner>> {
        self.inbound.clear();
        self.active = None;
        self.retry = TapRetry::default();
        // Its source engine and its tap went with it.
        self.capture = Capture::default();
        self.measured = None;
        lock(&self.inhibit).adapter_stopped();
        lock(&self.runner).take()
    }

    /// The orderly stop at the end of the desk service: waits until the
    /// engine thread destroyed the handle, so injected input is released
    /// and the cursor restored before the daemon exits (R144).
    pub(crate) async fn stop(&mut self) {
        self.run += 1;
        self.starting = false;
        self.readiness.stop();
        if let Some(runner) = self.forget() {
            let held = self.held.clone();
            let _ = tokio::task::spawn_blocking(move || stop_runner(&*runner, &held)).await;
        }
    }

    // -----------------------------------------------------------------------
    // Messages
    // -----------------------------------------------------------------------

    pub(crate) fn message(&mut self, message: Message) -> Option<Effect> {
        if message.run != self.run {
            // An earlier start: a thread it still started is stopped.
            if let Kind::Spawned(Ok(runner)) = message.kind {
                let held = self.held.clone();
                tokio::task::spawn_blocking(move || stop_runner(&*runner, &held));
            }
            return None;
        }
        match message.kind {
            Kind::Spawned(spawned) => {
                self.spawned(spawned);
                None
            }
            Kind::Prepared {
                capabilities,
                recovery,
                inhibit,
            } => {
                if recovery.keys + recovery.buttons + recovery.errors > 0 {
                    log::info!(
                        "desk: released {} keys and {} buttons an earlier run left down ({} failed)",
                        recovery.keys,
                        recovery.buttons,
                        recovery.errors
                    );
                }
                if let Some(ack) = inhibit {
                    log::info!("desk: the recorded inhibit was applied ({ack:?})");
                }
                match capabilities {
                    Ok(capabilities) => {
                        if self.readiness.ready(capabilities) {
                            log::info!(
                                "desk: input ready (inject {}, capture keyboard {}, capture pointer {}, restart required {})",
                                capabilities.inject,
                                capabilities.capture_keyboard,
                                capabilities.capture_pointer,
                                capabilities.restart_required
                            );
                        }
                        if !capabilities.inject {
                            log::warn!(
                                "desk: this Mac cannot post keyboard and mouse events; grant Accessibility"
                            );
                        }
                    }
                    // A failure ends the thread, which reports it; anything
                    // else leaves readiness to its deadline.
                    Err(error) => log::warn!("desk: input permissions not read: {error:?}"),
                }
                None
            }
            Kind::OpenFailed {
                source,
                generation,
                refusal,
            } => Some(Effect::OpenFailed {
                source,
                generation,
                refusal,
            }),
            Kind::SeatRefused { source, generation } => {
                Some(Effect::SeatRefused { source, generation })
            }
            Kind::TapStarted(Ok(_)) => {
                log::info!("desk: the event tap runs again");
                // `TAP_REENABLE_FAILED` disarmed the source engine; capture
                // that is still wanted arms again over the running tap.
                if let Some(epoch) = self.capture.epoch {
                    self.capture.arm.get_or_insert(epoch);
                    self.flush_capture();
                }
                None
            }
            Kind::TapStarted(Err(error)) => {
                log::warn!("desk: the event tap did not start again: {error:?}");
                self.tap_failed();
                None
            }
            Kind::Engine(event) => self.engine_event(event),
            Kind::BuiltIn(flags) => {
                let before = self.inventory_panels();
                self.built_in = flags;
                let after = self.inventory_panels();
                (after != before).then(|| {
                    log::info!("desk: which displays are built in changed");
                    Effect::Panels(after)
                })
            }
            Kind::Ended => {
                self.thread_ended();
                // Nothing polls Secure Input until a new thread runs.
                Some(Effect::SecureInput(false))
            }
        }
    }

    /// The engine thread of the current start ended. After its `Stopped`
    /// report the adapter has already failed; without one the thread
    /// panicked: its handle was destroyed while unwinding and every job
    /// would be refused, so it is the same adapter failure (R143), which
    /// only the owner undoes, and this Mac stops being a destination.
    fn thread_ended(&mut self) {
        if matches!(
            self.readiness.state(),
            ReadinessState::Failed(_) | ReadinessState::Stopped
        ) {
            return;
        }
        log::warn!("desk: the input engine thread ended without stopping");
        if let Some(runner) = self.forget() {
            let held = self.held.clone();
            tokio::task::spawn_blocking(move || stop_runner(&*runner, &held));
        }
        self.failed(AdapterFailure::Thread);
    }

    fn engine_event(&mut self, event: EngineEvent) -> Option<Effect> {
        match event {
            EngineEvent::Panels(panels) => {
                log::info!("desk: {} usable displays", panels.len());
                self.panels = panels;
                // At once with the flags known, so nothing waits on the
                // read; a display that changed whether it is built in (a
                // lid opened in clamshell) is reported again after it.
                if let Some(runner) = self.current() {
                    self.refresh_built_in(&*runner);
                }
                Some(Effect::Panels(self.inventory_panels()))
            }
            EngineEvent::Stopped { failure, destroyed } => {
                let failure = failure.unwrap_or(AdapterFailure::Internal);
                if let Err(error) = destroyed {
                    log::warn!("desk: the input handle was not destroyed cleanly: {error:?}");
                }
                if let Some(runner) = self.forget() {
                    let held = self.held.clone();
                    tokio::task::spawn_blocking(move || stop_runner(&*runner, &held));
                }
                self.failed(failure);
                // Nothing polls Secure Input until a new thread runs, and a
                // new one reports it only once it is on.
                Some(Effect::SecureInput(false))
            }
            EngineEvent::Output(Outgoing::Escape(escape)) => {
                if escape.kind == EscapeKind::TapReenableFailed {
                    self.tap_failed();
                } else {
                    log::info!("desk: input escape {:?}", escape.kind);
                }
                // The sharing policy decides what it means (R87, R90).
                Some(Effect::Capture(Outgoing::Escape(escape)))
            }
            EngineEvent::Output(output) => Some(Effect::Capture(output)),
            EngineEvent::SecureInput(on) => Some(Effect::SecureInput(on)),
            EngineEvent::Capture(ack) => self.capture_ack(ack),
            EngineEvent::LocalUse { age_ns, holds } => {
                Some(Effect::LocalUse(LocalSample { age_ns, holds }))
            }
            EngineEvent::Status(_) => None,
        }
    }

    /// The adapter failed (R143): its thread destroyed the handle, local
    /// control is restored, and this Mac is unavailable until the owner
    /// restarts it.
    fn failed(&mut self, failure: AdapterFailure) {
        if self.readiness.fail(failure).is_some() {
            log::warn!("desk: the input adapter failed ({failure:?}); local control restored");
        }
    }

    /// The first job of a start: crash recovery before anything is armed
    /// (R144), a recorded inhibit (R94), then readiness (R143).
    fn prepare(&mut self, runner: &dyn Runner) {
        let (held, inhibit, tx, run, slot) = (
            self.held.clone(),
            self.inhibit.clone(),
            self.tx.clone(),
            self.run,
            self.permissions.clone(),
        );
        let job: Job = Box::new(move |side| {
            let record = lock(&held).read();
            let recovery = policy::recover(side.parts().1, record);
            lock(&held).clear();
            let inhibit = {
                let mut inhibit = lock(&inhibit);
                inhibit.pending().then(|| {
                    let (target, shim) = side.parts();
                    inhibit.apply(shim, target)
                })
            };
            // The tap starts with the first arm (S9 part 3), so readiness
            // measures no capture.
            let capabilities = side.prepare(false);
            // What the capabilities were measured under, for `DeviceState`
            // and `DeskStatus` (R102).
            if let Ok(read) = side.parts().1.permissions() {
                *lock(&slot) = Some(read);
            }
            let _ = tx.send(Message {
                run,
                kind: Kind::Prepared {
                    capabilities,
                    recovery,
                    inhibit,
                },
            });
        });
        if let Err(error) = runner.run(job) {
            log::warn!("desk: the input adapter could not be prepared: {error:?}");
        }
    }

    /// `TAP_REENABLE_FAILED`, or a retry that did not start the tap (R87).
    /// After sharing ended the tap is only stopped: nothing retries it, and
    /// the next arm starts it.
    fn tap_failed(&mut self) {
        let Some(runner) = self.current() else {
            return;
        };
        let now_ns = self.now_ns();
        let plan = self.capture.tap.then(|| self.retry.failed(now_ns));
        let job: Job = match plan {
            Some(TapRetryPlan::GiveUp) => {
                Box::new(|side| side.fail(AdapterFailure::TapReenableFailed))
            }
            Some(TapRetryPlan::RetryAt(_)) | None => {
                if plan.is_some() {
                    log::warn!("desk: the event tap stays disabled; retrying in 3 s");
                }
                Box::new(|side| {
                    let _ = side.parts().1.tap_stop();
                })
            }
        };
        if let Err(error) = runner.run(job) {
            log::warn!("desk: the tap retry was not queued: {error:?}");
        }
    }

    // -----------------------------------------------------------------------
    // The target engine
    // -----------------------------------------------------------------------

    /// Opens `source`'s stream, which entered this Mac at desk point `at`.
    /// The job runs before any of the stream's input; if the target engine
    /// refuses, the desk engine hears of it ([`Effect::OpenFailed`]). An
    /// open stream is seated in the engine thread's arbitration (R149); if
    /// this Mac's own input holds this Mac, the stream is closed again and
    /// the desk engine hears of that ([`Effect::SeatRefused`]).
    pub(crate) fn open_stream(
        &mut self,
        source: &DeviceId,
        epoch: Epoch,
        generation: u64,
        at: DeskPoint,
    ) -> Result<(), Refusal> {
        let runner = self
            .current()
            .filter(|_| self.readiness.is_ready())
            .ok_or(Refusal::Shim(ShimError::State))?;
        let (tx, run, held, source) = (self.tx.clone(), self.run, self.held.clone(), *source);
        let job: Job = Box::new(move |side| {
            let now = side.now_ns();
            let (target, shim) = side.parts();
            let kind = match target.open_stream(shim, &source, epoch, generation, now) {
                Err(refusal) => Some(Kind::OpenFailed {
                    source,
                    generation,
                    refusal,
                }),
                Ok(()) if !side.seat(&source, at) => {
                    let (target, shim) = side.parts();
                    target.close_stream(shim, &source, ReleaseTrigger::TakenBack);
                    Some(Kind::SeatRefused { source, generation })
                }
                Ok(()) => None,
            };
            if let Some(kind) = kind {
                let _ = tx.send(Message { run, kind });
            }
            lock(&held).observe(side.parts().0);
        });
        runner
            .run(job)
            .map_err(|_| Refusal::Shim(ShimError::Full))?;
        self.inbound.insert(
            source,
            Arc::new(Mutex::new(Inbound {
                queue: InboundQueue::new(),
                gates: Gates::OPEN,
                panels: Vec::new(),
                scheduled: false,
                reset: false,
                placement: None,
            })),
        );
        Ok(())
    }

    pub(crate) fn close_stream(&mut self, source: &DeviceId, trigger: ReleaseTrigger) {
        self.inbound.remove(source);
        let (held, source) = (self.held.clone(), *source);
        self.target_job(Box::new(move |side| {
            side.unseat(&source);
            let (target, shim) = side.parts();
            target.close_stream(shim, &source, trigger);
            lock(&held).observe(target);
        }));
    }

    pub(crate) fn release_all_streams(&mut self, trigger: ReleaseTrigger) {
        let held = self.held.clone();
        self.target_job(Box::new(move |side| {
            side.unseat_all();
            let (target, shim) = side.parts();
            target.release_all_streams(shim, trigger);
            lock(&held).observe(target);
        }));
    }

    /// A pointer-only visitor's placement (R92). Only the latest is kept
    /// and it moves with the stream's buffer, so a burst of motion costs at
    /// most one pending job and cannot crowd out the releases and the
    /// inhibit that must not be refused (R32, R94). Nothing is placed for a
    /// stream that is not open here.
    pub(crate) fn place(
        &mut self,
        source: &DeviceId,
        panels: &[Panel],
        at: DeskPoint,
        allowed: bool,
    ) {
        let Some(inbound) = self.inbound.get(source).cloned() else {
            return;
        };
        let schedule = {
            let mut inbound = lock(&inbound);
            if inbound.panels != panels {
                inbound.panels = panels.to_vec();
            }
            inbound.placement = Some((at, allowed));
            !std::mem::replace(&mut inbound.scheduled, true)
        };
        if schedule {
            self.kick(source, &inbound);
        }
    }

    fn target_job(&mut self, job: Job) {
        let Some(runner) = self.current() else {
            // No thread: its handle, and everything it held, is gone.
            return;
        };
        if let Err(error) = runner.run(job) {
            log::warn!("desk: an input job was not queued: {error:?}");
        }
    }

    /// One event of `source`'s stream into its buffer (R32); the buffer
    /// moves to the engine thread with one job when it was empty.
    pub(crate) fn receive(
        &mut self,
        source: &DeviceId,
        gates: Gates,
        panels: &[Panel],
        event: DeskEvent,
        encoded_len: usize,
    ) -> Result<(), Refusal> {
        if encoded_len > MAX_MESSAGE_BYTES {
            return Err(Refusal::TooLarge);
        }
        let inbound = self.inbound.get(source).ok_or(Refusal::NoStream)?.clone();
        let schedule = {
            let mut inbound = lock(&inbound);
            inbound.gates = gates;
            if inbound.panels != panels {
                inbound.panels = panels.to_vec();
            }
            if inbound.queue.push(event) == Enqueued::Reset {
                inbound.reset = true;
            }
            !std::mem::replace(&mut inbound.scheduled, true)
        };
        if schedule {
            self.kick(source, &inbound);
        }
        Ok(())
    }

    /// The buffer of `source` went from idle to holding something: move it.
    fn kick(&self, source: &DeviceId, inbound: &Mutex<Inbound>) {
        match self.current() {
            Some(runner) => self.schedule(&runner, source),
            None => lock(inbound).scheduled = false,
        }
    }

    /// Queues the job that moves `source`'s buffer and its latest
    /// placement. A full job queue leaves them buffered for the next tick.
    fn schedule(&self, runner: &Arc<dyn Runner>, source: &DeviceId) {
        let Some(inbound) = self.inbound.get(source).cloned() else {
            return;
        };
        lock(&inbound).scheduled = true;
        let (held, feed, source) = (self.held.clone(), self.feed.clone(), *source);
        let moved = inbound.clone();
        let job: Job = Box::new(move |side| {
            let (events, mut gates, panels, reset, placement) = {
                let mut inbound = lock(&moved);
                inbound.scheduled = false;
                let mut events = Vec::with_capacity(inbound.queue.len());
                while let Some(event) = inbound.queue.pop() {
                    events.push(event);
                }
                let reset = std::mem::take(&mut inbound.reset);
                let placement = inbound.placement.take();
                (
                    events,
                    inbound.gates,
                    inbound.panels.clone(),
                    reset,
                    placement,
                )
            };
            // Nothing is injected or placed once a sleep is under way,
            // whatever the gates were when the events arrived.
            let asleep = feed.asleep();
            if asleep {
                gates.displays_awake = false;
            }
            let now = side.now_ns();
            side.sync_dissociated();
            let (target, shim) = side.parts();
            if reset {
                target.release_stream(shim, &source, ReleaseTrigger::StreamReset);
            }
            for event in events {
                let _ = target.deliver(&source, event, 0);
            }
            target.process(shim, &gates, &panels, now);
            if let Some((at, allowed)) = placement {
                target.place(shim, &panels, at, allowed && !asleep);
            }
            lock(&held).observe(target);
        });
        if runner.run(job).is_err() {
            lock(&inbound).scheduled = false;
        }
    }

    // -----------------------------------------------------------------------
    // This Mac's capture (S9 part 3)
    // -----------------------------------------------------------------------

    /// Arms this Mac's capture for `epoch` over `view`; the engine thread
    /// answers ([`Effect::CaptureAck`]). Without an engine thread it is
    /// answered at once: nothing can arm.
    pub(crate) fn capture_arm(
        &mut self,
        epoch: Epoch,
        view: &CaptureView,
        fresh: bool,
    ) -> Option<CaptureAck> {
        if self.current().is_none() {
            return Some(CaptureAck::NotArmed { caps: None });
        }
        self.capture.epoch = Some(epoch);
        self.capture.view = Some(view.clone());
        self.capture.fresh |= fresh;
        self.capture.tap = true;
        // After a disarm still waiting to be queued, never instead of it.
        self.capture.arm = Some(epoch);
        self.flush_capture();
        None
    }

    /// Disarms this Mac's capture; the engine thread answers after the
    /// releases it causes. An arm not queued yet is dropped, and one queued
    /// before is answered to nobody. Without an engine thread it is
    /// answered at once: its end disarmed everything (R143). A disarm that
    /// ends sharing (`stop_tap`) also ends a pending tap retry (R87): the
    /// tap runs only while capture is wanted, and the next arm starts it.
    pub(crate) fn capture_disarm(
        &mut self,
        trigger: ReleaseTrigger,
        stop_tap: bool,
    ) -> Option<CaptureAck> {
        if self.current().is_none() {
            self.capture = Capture::default();
            return Some(CaptureAck::Disarmed);
        }
        self.capture.epoch = None;
        self.capture.recall = None;
        self.capture.arm = None;
        self.capture.disarms += 1;
        let first = self.capture.disarm.map_or(trigger, |(first, _)| first);
        self.capture.disarm = Some((first, stop_tap));
        if stop_tap {
            self.capture.tap = false;
            self.retry = TapRetry::default();
        }
        self.flush_capture();
        None
    }

    /// The engine thread's answer to the oldest arm or disarm queued. What
    /// an arm measured is kept for `restart_required` (R104); the answer to
    /// an arm a later disarm overtook is not the desk engine's any more,
    /// since the engine thread is disarmed again right after it.
    fn capture_ack(&mut self, ack: desk_input::CaptureAck) -> Option<Effect> {
        let ack = match ack {
            desk_input::CaptureAck::Disarmed => {
                return Some(Effect::CaptureAck(CaptureAck::Disarmed));
            }
            // It can send; what its tap measured beyond that is not
            // reported (ADR 0429, clean-room follow-up).
            desk_input::CaptureAck::Armed { epoch } => {
                self.measured = None;
                CaptureAck::Armed { epoch }
            }
            desk_input::CaptureAck::NotArmed { caps } => {
                if caps.is_some() {
                    self.measured = caps;
                }
                CaptureAck::NotArmed { caps }
            }
        };
        let current = self.capture.arms.pop_front() == Some(self.capture.disarms);
        if !current {
            log::debug!("desk: an arm a later disarm overtook was answered: {ack:?}");
        }
        current.then_some(Effect::CaptureAck(ack))
    }

    /// The source engine routes over `view` from now on; only the latest
    /// view waits for room in the job queue.
    pub(crate) fn set_view(&mut self, view: &CaptureView) {
        self.capture.view = Some(view.clone());
        self.flush_capture();
    }

    /// Takes this Mac's stream back from `target`, if it is still there
    /// when the job runs; retried while the job queue refuses it and the
    /// desk engine still recalls it ([`ThreadSide::forget_recall`]). The
    /// source engine is on one Mac at most, so the latest recall wins.
    pub(crate) fn recall(&mut self, target: &DeviceId, trigger: ReleaseTrigger) {
        self.capture.recall = Some((*target, trigger));
        self.flush_capture();
    }

    /// The desk engine no longer recalls `target`: the source engine was
    /// seen leaving it or routing elsewhere. A recall of it that is still
    /// waiting for room in the job queue would only undo a later crossing
    /// into it, so it is dropped.
    pub(crate) fn forget_recall(&mut self, target: &DeviceId) {
        if self.capture.recall.is_some_and(|(t, _)| t == *target) {
            self.capture.recall = None;
        }
    }

    /// Asks the engine thread for a sample of this Mac's own use (R151),
    /// unless one is already queued; it comes back as
    /// [`Effect::LocalUse`]. The crash record is brought up to date with
    /// it, which covers what this Mac's own stream re-injected (R107,
    /// R144).
    pub(crate) fn sample_local_use(&mut self) {
        let Some(runner) = self.current() else {
            return;
        };
        if self.capture.sampling.swap(true, Ordering::AcqRel) {
            return;
        }
        let (sampling, held) = (self.capture.sampling.clone(), self.held.clone());
        let job: Job = Box::new(move |side| {
            side.local_use();
            lock(&held).observe(side.parts().0);
            sampling.store(false, Ordering::Release);
        });
        if runner.run(job).is_err() {
            self.capture.sampling.store(false, Ordering::Release);
        }
    }

    /// Queues what the capture still needs, in order: the disarm, the arm
    /// asked for after it, then the latest view while capture is wanted,
    /// then a recall. A full job queue leaves the rest for the next tick.
    fn flush_capture(&mut self) {
        let Some(runner) = self.current() else {
            return;
        };
        if let Some((trigger, stop_tap)) = self.capture.disarm {
            if runner
                .run(Box::new(move |side| side.capture_disarm(trigger, stop_tap)))
                .is_err()
            {
                return;
            }
            self.capture.disarm = None;
            self.capture.queued = None;
        }
        if let Some(epoch) = self.capture.arm {
            match self.capture.view.clone() {
                Some(view) => {
                    let fresh = self.capture.fresh;
                    let job: Job = Box::new(move |side| {
                        side.capture_arm(epoch, view.topology, &view.members, fresh);
                    });
                    if runner.run(job).is_err() {
                        return;
                    }
                    self.capture.arms.push_back(self.capture.disarms);
                    self.capture.fresh = false;
                    self.capture.queued = self.capture.view.clone();
                }
                None => log::warn!("desk: capture not armed: no view to arm over"),
            }
            self.capture.arm = None;
        }
        if self.capture.epoch.is_some() && self.capture.view != self.capture.queued {
            if let Some(view) = self.capture.view.clone() {
                let (topology, members) = (view.topology.clone(), view.members.clone());
                let job: Job = Box::new(move |side| side.set_view(topology, &members));
                if runner.run(job).is_err() {
                    return;
                }
                self.capture.queued = Some(view);
            }
        }
        if let Some((target, trigger)) = self.capture.recall {
            if runner
                .run(Box::new(move |side| side.recall(&target, trigger)))
                .is_ok()
            {
                self.capture.recall = None;
            }
        }
    }
}

/// A desk engine that ends without [`ThreadSide::stop`] (its task panicked
/// or was dropped) stops the engine thread here: `Reach` shares the runner,
/// so the thread would otherwise outlive the engine with this Mac's capture
/// armed and its input suppressed (R96, R143). The stop joins the thread,
/// as the orderly one does, so nothing it held stays down.
impl Drop for ThreadSide {
    fn drop(&mut self) {
        if lock(&self.runner).is_none() {
            return;
        }
        self.run += 1;
        if let Some(runner) = self.forget() {
            log::warn!("desk: the desk engine ended without stopping its input engine thread");
            stop_runner(&*runner, &self.held);
        }
    }
}

/// Stops `runner` (the handle is destroyed) and empties the crash record:
/// the destroy released everything (R41, R144).
fn stop_runner(runner: &dyn Runner, held: &Mutex<HeldFile>) {
    runner.stop();
    lock(held).clear();
}

/// This Mac's inventory from the engine thread's panels: each display's
/// UUID (the panel id after this Mac's id), its local rectangle, and
/// whether `built_in` says it is built in (ADR 0451).
fn inventory(
    me: &DeviceId,
    panels: &[Panel],
    built_in: &HashMap<String, bool>,
) -> Vec<InventoryPanel> {
    let prefix = format!("{me}:");
    panels
        .iter()
        .map(|panel| {
            let uuid = panel.id.strip_prefix(&prefix).unwrap_or(&panel.id);
            InventoryPanel {
                uuid: uuid.to_string(),
                name: panel.name.clone(),
                local: panel.local,
                built_in: built_in.get(uuid).copied().unwrap_or(false),
            }
        })
        .collect()
}

/// Which of this Mac's displays are built in, by display UUID, from the
/// shim's display list (ADR 0451). Runs on the engine thread, the only one
/// that uses the handle (R37).
fn built_in_flags(side: &mut dyn Side) -> Option<HashMap<String, bool>> {
    let displays = side.parts().1.displays().ok()?;
    Some(
        displays
            .into_iter()
            .map(|d| (d.uuid, d.is_builtin))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use muster_desk::source::Escape;

    use super::*;

    const MAC_A: DeviceId = DeviceId([1; 32]);

    fn side(adapter: FakeAdapter, dir: &std::path::Path) -> ThreadSide {
        ThreadSide::new(
            MAC_A,
            Spawner::fake(adapter),
            HeldFile::new(dir),
            Arc::default(),
            Arc::default(),
        )
    }

    /// Hands the engine thread's messages to `side` until `done`.
    async fn until(
        side: &mut ThreadSide,
        rx: &mut mpsc::UnboundedReceiver<Message>,
        what: &str,
        done: impl Fn(&ThreadSide) -> bool,
    ) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !done(side) {
            let message = tokio::time::timeout_at(deadline, rx.recv())
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
                .expect("the channel stays open");
            side.message(message);
        }
    }

    /// Moves this side's clock forward, as time passing would.
    fn advance(side: &mut ThreadSide, by: Duration) {
        side.origin = side.origin.checked_sub(by).expect("an earlier instant");
    }

    fn taps(adapter: &FakeAdapter) -> impl Fn() -> Vec<bool> + use<> {
        let taps = adapter.taps();
        move || lock(&taps).clone()
    }

    async fn wait(what: &str, check: impl Fn() -> bool) {
        let started = std::time::Instant::now();
        while !check() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "timed out: {what}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    const RUN: Epoch = Epoch([4; 16]);

    /// A view with no other Mac: arming only measures the tap.
    fn view() -> CaptureView {
        CaptureView {
            stamp: muster_desk::Stamp::ZERO,
            topology: Topology::default(),
            members: Vec::new(),
            walls: std::collections::BTreeSet::new(),
        }
    }

    /// Hands the engine thread's messages to `side` until `count` answers
    /// to arms and disarms reached the desk engine; those answers.
    async fn acks(
        side: &mut ThreadSide,
        rx: &mut mpsc::UnboundedReceiver<Message>,
        count: usize,
    ) -> Vec<CaptureAck> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let mut acks = Vec::new();
        while acks.len() < count {
            let message = tokio::time::timeout_at(deadline, rx.recv())
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for {count} answers: {acks:?}"))
                .expect("the channel stays open");
            if let Some(Effect::CaptureAck(ack)) = side.message(message) {
                acks.push(ack);
            }
        }
        acks
    }

    /// Returns once the engine thread ran every job queued before.
    fn caught_up(side: &ThreadSide) {
        let runner = side.current().expect("a running engine thread");
        let started = std::time::Instant::now();
        loop {
            match call(&*runner, |_| (), Duration::from_secs(5)) {
                Ok(()) => return,
                Err(CallError::Full) if started.elapsed() < Duration::from_secs(5) => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("the thread did not catch up: {error:?}"),
            }
        }
    }

    /// Blocks the engine thread and fills its job queue; dropping the
    /// sender lets it run again.
    fn stall(side: &ThreadSide) -> std_mpsc::Sender<()> {
        let runner = side.current().expect("a running engine thread");
        let (release, released) = std_mpsc::channel::<()>();
        runner
            .run(Box::new(move |_| {
                let _ = released.recv();
            }))
            .expect("queued");
        while runner.run(Box::new(|_| {})).is_ok() {}
        release
    }

    /// R87: after `TAP_REENABLE_FAILED` the tap is stopped and started again
    /// 3 s later; a retry that fails is retried, three times a minute, and
    /// then the adapter fails (R143), which only the owner undoes. R104: an
    /// arm whose tap did not start under granted Accessibility asks for a
    /// restart, which readiness, measuring no tap, cannot tell.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tap_retry_then_failure() {
        let dir = tempfile::tempdir().unwrap();
        let adapter =
            FakeAdapter::ready(vec![FakeDisplay::new("A-display", 1000.0, 700.0)]).refusing_taps();
        let taps = taps(&adapter);
        let mut side = side(adapter, dir.path());
        side.start().await;
        let mut rx = side.take_messages().unwrap();
        until(&mut side, &mut rx, "readiness", |s| s.readiness.is_ready()).await;
        assert!(taps().is_empty(), "no tap before capture is armed");
        side.tick(true);
        caught_up(&side);
        assert_eq!(side.permissions().map(|(_, restart)| restart), Some(false));

        assert_eq!(side.capture_arm(RUN, &view(), true), None);
        let answered = acks(&mut side, &mut rx, 1).await;
        assert!(
            matches!(answered[..], [CaptureAck::NotArmed { caps: Some(caps) }] if caps.restart_required),
            "{answered:?}"
        );
        assert_eq!(taps(), [true]);
        assert_eq!(side.permissions().map(|(_, restart)| restart), Some(true));

        side.engine_event(EngineEvent::Output(Outgoing::Escape(Escape {
            kind: EscapeKind::TapReenableFailed,
            resumes: true,
        })));
        wait("the tap stopped", || taps() == [true, false]).await;
        side.tick(true);
        assert_eq!(taps(), [true, false], "not before 3 s");

        for attempt in 1..=3 {
            advance(&mut side, Duration::from_secs(3));
            side.tick(true);
            let failed = |s: &ThreadSide| {
                s.retry.pending().is_some()
                    || matches!(s.readiness.state(), ReadinessState::Failed(_))
            };
            until(&mut side, &mut rx, "the retry's answer", failed).await;
            assert_eq!(taps().iter().filter(|t| **t).count(), attempt + 1);
        }
        until(&mut side, &mut rx, "the failure", |s| {
            s.readiness.state() == ReadinessState::Failed(AdapterFailure::TapReenableFailed)
        })
        .await;
        assert!(side.current().is_none(), "the handle was destroyed");

        // Still failed while sharing stays on; the owner turns it off and
        // on, and a new engine thread starts.
        side.tick(true);
        assert!(!side.starting);
        side.tick(false);
        side.tick(true);
        until(&mut side, &mut rx, "the owner's restart", |s| {
            s.readiness.is_ready()
        })
        .await;
        side.stop().await;
    }

    /// R143: an adapter that is not ready within 5 s is reported once and
    /// is no destination; a late readiness is still accepted.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn readiness_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let adapter = FakeAdapter::ready(vec![FakeDisplay::new("A-display", 1000.0, 700.0)])
            .refusing_permissions();
        let mut side = side(adapter, dir.path());
        side.start().await;
        // Nothing more reaches `side` than what `start` handled.
        let _messages = side.take_messages();
        assert!(matches!(side.readiness(), ReadinessState::Preparing { .. }));
        advance(&mut side, Duration::from_secs(5));
        side.tick(true);
        assert_eq!(side.readiness(), ReadinessState::TimedOut);
        // A readiness that comes late is taken.
        let capabilities = InputCapabilities {
            inject: true,
            ..InputCapabilities::default()
        };
        let late = Message {
            run: side.run,
            kind: Kind::Prepared {
                capabilities: Ok(capabilities),
                recovery: Recovery::default(),
                inhibit: None,
            },
        };
        side.message(late);
        assert_eq!(side.readiness(), ReadinessState::Ready(capabilities));
        // A message of an earlier start changes nothing.
        let stale = Message {
            run: side.run - 1,
            kind: Kind::Engine(EngineEvent::Panels(Vec::new())),
        };
        assert!(side.message(stale).is_none());
        assert_eq!(side.inventory_panels().len(), 1);
        side.stop().await;
    }

    /// R143: an engine thread that panics reports nothing itself. The end
    /// of its sink tells this side, which treats it as an adapter failure:
    /// the dead thread is forgotten, this Mac is no destination, and only
    /// the owner turning sharing off and on starts a new one.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn engine_thread_panic_is_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        let adapter = FakeAdapter::ready(vec![FakeDisplay::new("A-display", 1000.0, 700.0)]);
        let mut side = side(adapter, dir.path());
        side.start().await;
        let mut rx = side.take_messages().unwrap();
        until(&mut side, &mut rx, "readiness", |s| s.readiness.is_ready()).await;

        let runner = side.current().expect("a running engine thread");
        runner
            .run(Box::new(|_| panic!("a job panics on the engine thread")))
            .expect("queued");
        until(&mut side, &mut rx, "the failure", |s| {
            s.readiness.state() == ReadinessState::Failed(AdapterFailure::Thread)
        })
        .await;
        assert!(side.current().is_none(), "the dead thread is forgotten");
        assert_eq!(
            side.open_stream(&DeviceId([2; 32]), Epoch([4; 16]), 1, DeskPoint::default()),
            Err(Refusal::Shim(ShimError::State)),
            "no destination"
        );

        side.tick(true);
        assert!(!side.starting, "no restart while sharing stays on");
        side.tick(false);
        side.tick(true);
        until(&mut side, &mut rx, "the owner's restart", |s| {
            s.readiness.is_ready()
        })
        .await;
        side.stop().await;
    }

    /// R32, R92: a pointer-only visitor's placements do not travel one job
    /// per event. While the engine thread is busy, a burst of placements
    /// several times the job queue's capacity keeps only the latest: the
    /// queue keeps room for the jobs that must not be refused, and the
    /// cursor is placed once, where the last placement put it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn placements_coalesce() {
        let dir = tempfile::tempdir().unwrap();
        let adapter = FakeAdapter::ready(vec![FakeDisplay::new("A-display", 1000.0, 700.0)]);
        let log = adapter.log();
        let mut side = side(adapter, dir.path());
        side.start().await;
        let mut rx = side.take_messages().unwrap();
        until(&mut side, &mut rx, "readiness", |s| s.readiness.is_ready()).await;
        let source = DeviceId([2; 32]);
        side.open_stream(&source, Epoch([4; 16]), 1, DeskPoint::default())
            .expect("the stream opens");

        // The engine thread waits until the burst is over.
        let runner = side.current().expect("a running engine thread");
        let (release, released) = std_mpsc::channel::<()>();
        runner
            .run(Box::new(move |_| {
                let _ = released.recv();
            }))
            .expect("queued");
        let panels = side.panels.clone();
        let frame = panels[0].frame;
        let mut last = DeskPoint {
            x: frame.x,
            y: frame.y,
        };
        for step in 0..JOB_CAPACITY * 4 {
            last = DeskPoint {
                x: frame.x + 1.0 + step as f64 * 0.1,
                y: frame.y + 10.0,
            };
            side.place(&source, &panels, last, true);
        }
        assert!(
            runner.run(Box::new(|_| {})).is_ok(),
            "the job queue has room"
        );
        release.send(()).unwrap();
        call(&*runner, |_| (), Duration::from_secs(5)).expect("the thread caught up");

        let expected = panels[0].local_point(last);
        let warps: Vec<Injected> = lock(&log)
            .iter()
            .filter(|injected| matches!(injected, Injected::Warp { .. }))
            .cloned()
            .collect();
        assert_eq!(
            warps,
            [Injected::Warp {
                x: expected.x,
                y: expected.y
            }]
        );
        side.stop().await;
    }
    /// R87: a retry finds the tap an arm started since the failure and
    /// leaves it running: a second `tap_start` would be refused and count
    /// as a failure that stops it. Once sharing ends, nothing retries the
    /// tap: a tap failure then only stops it, and the next arm starts it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tap_retry_follows_sharing() {
        let dir = tempfile::tempdir().unwrap();
        let adapter = FakeAdapter::ready(vec![FakeDisplay::new("A-display", 1000.0, 700.0)]);
        let taps = taps(&adapter);
        let mut side = side(adapter, dir.path());
        side.start().await;
        let mut rx = side.take_messages().unwrap();
        until(&mut side, &mut rx, "readiness", |s| s.readiness.is_ready()).await;
        let reenable_failed = || {
            EngineEvent::Output(Outgoing::Escape(Escape {
                kind: EscapeKind::TapReenableFailed,
                resumes: true,
            }))
        };

        side.capture_arm(RUN, &view(), true);
        assert_eq!(
            acks(&mut side, &mut rx, 1).await,
            [CaptureAck::Armed { epoch: RUN }]
        );
        side.engine_event(reenable_failed());
        wait("the tap stopped", || taps() == [true, false]).await;
        // The desk re-arms before the retry is due: the arm starts the tap.
        side.capture_arm(RUN, &view(), false);
        assert_eq!(
            acks(&mut side, &mut rx, 1).await,
            [CaptureAck::Armed { epoch: RUN }]
        );
        assert_eq!(taps(), [true, false, true]);
        advance(&mut side, Duration::from_secs(3));
        side.tick(true);
        caught_up(&side);
        assert_eq!(taps(), [true, false, true], "the running tap is kept");
        assert!(side.retry.pending().is_none());
        assert!(side.readiness.is_ready());

        // Sharing ends while a retry is pending: it is dropped.
        side.engine_event(reenable_failed());
        wait("the tap stopped", || taps().len() == 4).await;
        assert!(side.retry.pending().is_some());
        side.capture_disarm(ReleaseTrigger::AdapterStopped, true);
        assert_eq!(acks(&mut side, &mut rx, 1).await, [CaptureAck::Disarmed]);
        advance(&mut side, Duration::from_secs(3));
        side.tick(true);
        caught_up(&side);
        assert_eq!(
            taps(),
            [true, false, true, false],
            "no retry after sharing ended"
        );
        // A failure reported after it stops the tap and retries nothing.
        side.engine_event(reenable_failed());
        assert!(side.retry.pending().is_none());
        caught_up(&side);
        side.stop().await;
    }

    /// R96: a disarm that waits for room in the job queue is not replaced
    /// by the arm asked for after it: the engine thread disarms, releasing
    /// the crossing, then arms. The answer to an arm a later disarm
    /// overtook is dropped, so the desk engine never takes the capture
    /// for armed after it asked for the disarm.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn disarm_then_arm_in_order_and_stale_answers_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let adapter = FakeAdapter::ready(vec![FakeDisplay::new("A-display", 1000.0, 700.0)]);
        let mut side = side(adapter, dir.path());
        side.start().await;
        let mut rx = side.take_messages().unwrap();
        until(&mut side, &mut rx, "readiness", |s| s.readiness.is_ready()).await;
        side.capture_arm(RUN, &view(), true);
        assert_eq!(
            acks(&mut side, &mut rx, 1).await,
            [CaptureAck::Armed { epoch: RUN }]
        );

        // An interruption with the job queue full: disarm, then arm again.
        let release = stall(&side);
        assert_eq!(side.capture_disarm(ReleaseTrigger::Escape, false), None);
        assert_eq!(side.capture_arm(RUN, &view(), false), None);
        drop(release);
        caught_up(&side);
        side.tick(true);
        assert_eq!(
            acks(&mut side, &mut rx, 2).await,
            [CaptureAck::Disarmed, CaptureAck::Armed { epoch: RUN }]
        );

        // An arm queued, then a disarm before its answer arrived: only the
        // disarm's answer, which comes after it, reaches the desk engine.
        side.capture_arm(RUN, &view(), false);
        side.capture_disarm(ReleaseTrigger::Escape, false);
        assert_eq!(acks(&mut side, &mut rx, 1).await, [CaptureAck::Disarmed]);
        side.stop().await;
    }

    /// R143: a desk engine that ends without its orderly stop (its task
    /// panicked) does not leave the engine thread running with this Mac's
    /// capture armed: dropping this side stops it, although `Reach` still
    /// holds the runner's slot.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dropped_side_stops_the_engine_thread() {
        let dir = tempfile::tempdir().unwrap();
        let adapter = FakeAdapter::ready(vec![FakeDisplay::new("A-display", 1000.0, 700.0)]);
        let mut side = side(adapter, dir.path());
        side.start().await;
        let mut rx = side.take_messages().unwrap();
        until(&mut side, &mut rx, "readiness", |s| s.readiness.is_ready()).await;
        side.capture_arm(RUN, &view(), true);
        assert_eq!(
            acks(&mut side, &mut rx, 1).await,
            [CaptureAck::Armed { epoch: RUN }]
        );
        let slot = side.runner_slot();
        let runner = side.current().expect("a running engine thread");

        drop(side);
        assert!(lock(&slot).is_none(), "the slot is emptied");
        assert!(
            matches!(runner.run(Box::new(|_| {})), Err(CallError::Stopped)),
            "the engine thread ended"
        );
    }

    /// R133: Secure Input is polled only on a running engine thread, and a
    /// new one reports it only once it is on, so the end of a thread turns
    /// it off for the desk engine.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn secure_input_off_when_the_engine_thread_ends() {
        let dir = tempfile::tempdir().unwrap();
        let adapter = FakeAdapter::ready(vec![FakeDisplay::new("A-display", 1000.0, 700.0)]);
        let mut side = side(adapter, dir.path());
        side.start().await;
        let mut rx = side.take_messages().unwrap();
        until(&mut side, &mut rx, "readiness", |s| s.readiness.is_ready()).await;
        let on = side.message(Message {
            run: side.run,
            kind: Kind::Engine(EngineEvent::SecureInput(true)),
        });
        assert!(matches!(on, Some(Effect::SecureInput(true))));
        let stopped = side.message(Message {
            run: side.run,
            kind: Kind::Engine(EngineEvent::Stopped {
                failure: Some(AdapterFailure::Internal),
                destroyed: Ok(()),
            }),
        });
        assert!(matches!(stopped, Some(Effect::SecureInput(false))));
        let ended = side.message(Message {
            run: side.run,
            kind: Kind::Ended,
        });
        assert!(matches!(ended, Some(Effect::SecureInput(false))));
        side.stop().await;
    }

    /// The inventory says which displays are built in from the first one
    /// on; a later read reports the inventory again only if that changed
    /// (ADR 0451).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn inventory_carries_built_in() {
        let dir = tempfile::tempdir().unwrap();
        let mut built_in = FakeDisplay::new("A-built-in", 1728.0, 1117.0);
        built_in.built_in = true;
        let mut external = FakeDisplay::new("A-external", 1920.0, 1080.0);
        external.bounds = muster_desk::Rect::new(0.0, -1080.0, 1920.0, 1080.0);
        let mut side = side(FakeAdapter::ready(vec![built_in, external]), dir.path());
        side.start().await;
        let flags = |panels: Vec<InventoryPanel>| -> std::collections::BTreeMap<String, bool> {
            panels.into_iter().map(|p| (p.uuid, p.built_in)).collect()
        };
        assert_eq!(
            flags(side.inventory_panels()),
            std::collections::BTreeMap::from([
                ("A-built-in".to_owned(), true),
                ("A-external".to_owned(), false),
            ])
        );

        let run = side.run;
        let same = HashMap::from([
            ("A-built-in".to_owned(), true),
            ("A-external".to_owned(), false),
        ]);
        assert!(
            side.message(Message {
                run,
                kind: Kind::BuiltIn(same),
            })
            .is_none()
        );
        let lid_closed = HashMap::from([("A-external".to_owned(), false)]);
        let Some(Effect::Panels(panels)) = side.message(Message {
            run,
            kind: Kind::BuiltIn(lid_closed),
        }) else {
            panic!("a changed flag reports the inventory again");
        };
        assert!(panels.iter().all(|p| !p.built_in));
        // An earlier start's read is dropped.
        let stale = HashMap::from([("A-built-in".to_owned(), true)]);
        assert!(
            side.message(Message {
                run: run - 1,
                kind: Kind::BuiltIn(stale),
            })
            .is_none()
        );
        assert!(side.inventory_panels().iter().all(|p| !p.built_in));
        side.stop().await;
    }

    /// Displays are polled with sharing off too: a display plugged into a
    /// paused Mac reaches the desk engine within the 1 s poll (ADR 0451).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn paused_hotplug_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let display = FakeDisplay::new("A-display", 1000.0, 700.0);
        let mut side = side(FakeAdapter::ready(vec![display.clone()]), dir.path());
        side.start().await;
        let mut rx = side.take_messages().unwrap();
        side.tick(false);
        caught_up(&side);
        let mut plugged = FakeDisplay::new("A-plugged", 1920.0, 1080.0);
        plugged.bounds = muster_desk::Rect::new(1000.0, 0.0, 1920.0, 1080.0);
        side.set_displays(vec![display, plugged]);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            let message = tokio::time::timeout_at(deadline, rx.recv())
                .await
                .expect("the plugged display within 3 s")
                .expect("the channel stays open");
            if let Some(Effect::Panels(panels)) = side.message(message) {
                if panels.iter().any(|p| p.uuid == "A-plugged") {
                    break;
                }
            }
        }
        assert_eq!(side.inventory_panels().len(), 2);
        side.stop().await;
    }
}
