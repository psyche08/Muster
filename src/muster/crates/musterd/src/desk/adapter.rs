//! The desk engine's input adapter (ADR 0429): the target engine, the shim
//! it injects through, and what other threads reach of them.
//!
//! [`Adapter::Fake`] keeps the fake adapter (ADR 0428) and its target
//! engine in the desk engine's task, behind a lock the will-sleep hook can
//! take: every platform's tests, and the only adapter off macOS, where no
//! shipped build starts the desk. On macOS [`Adapter::Thread`] drives an
//! engine thread through jobs ([`super::mac`]): the macOS input adapter in
//! the daemon, or the fake adapter on an engine thread in tests.
//!
//! This Mac's own capture (S9 part 3) is armed, disarmed, given its view
//! and recalled from a target here too: the fake adapter in the task
//! answers at once and arms only when it reports that it can send; an
//! engine thread arms its source engine with a job and answers through its
//! messages, as it reports what that engine emits and samples of this
//! Mac's own use.
//!
//! Either way the crash record `desk.held` follows what the target engine
//! holds (R144), the will-sleep hook releases everything injected before
//! the sleep is acknowledged, Locked Use's inhibit fence (R94) is answered
//! here, and the input permissions musterd reads for itself (R102) are
//! read and requested here.

use std::path::Path;
use std::sync::{Arc, Mutex};
#[cfg(target_os = "macos")]
use std::time::Duration;
use std::time::Instant;

use muster_core::DeviceId;
use muster_desk::doc::InventoryPanel;
use muster_desk::event::{DeskEvent, DeskPoint, Epoch};
#[cfg(target_os = "macos")]
use muster_desk::policy::InputCapabilities;
use muster_desk::policy::{Availability, Inhibit, InhibitAck, ReadinessState, Suspension, recover};
#[cfg(target_os = "macos")]
use muster_desk::shim::{Access, ShimError};
use muster_desk::shim::{InputPermissions, PermissionRequest, Shim};
use muster_desk::validate::Gates;
use muster_desk::{Panel, Refusal, ReleaseTrigger, TargetConfig, TargetEngine};

use super::capture::{CaptureAck, CaptureView, LocalSample};
use super::fake::{FakeAdapter, FakeDisplay, Injected};
use super::held::HeldFile;
use super::session::Feed;
use crate::Error;

#[cfg(target_os = "macos")]
use super::mac::{self, Runner, Spawner, ThreadSide};

/// How long the will-sleep hook waits for the engine thread's release, within
/// the 1 s the acknowledgement waits for every hook (ADR 0427).
#[cfg(target_os = "macos")]
pub(crate) const RELEASE_BEFORE_SLEEP: Duration = Duration::from_millis(900);

/// How long Locked Use waits for the inhibit acknowledgement (R94).
#[cfg(target_os = "macos")]
pub(crate) const INHIBIT_TIMEOUT: Duration =
    Duration::from_nanos(muster_desk::policy::INHIBIT_ACK_TIMEOUT_NS);

/// How long a permission request waits for the engine thread. The request
/// functions answer at once, "no" while the person has not decided (R79).
#[cfg(target_os = "macos")]
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// Whether musterd must restart before a grant takes effect (R104): the
/// adapter measured a failed tap or cleared key bits under a granted
/// preflight, or it measured no injection and Post Event reads as granted
/// now. macOS caches grants per process, so only a new process sees them.
/// Only an engine thread measures capabilities, so only macOS asks.
#[cfg(target_os = "macos")]
pub(crate) fn restart_required(
    read: &InputPermissions,
    measured: Option<&InputCapabilities>,
) -> bool {
    measured.is_some_and(|capabilities| {
        capabilities.restart_required
            || (!capabilities.inject && read.post_event == Access::Granted)
    })
}

/// Which adapter a desk service runs with.
pub(crate) enum Spec {
    /// The fake adapter in the desk engine's task.
    Fake(FakeAdapter),
    /// The macOS input adapter on its engine thread.
    #[cfg(target_os = "macos")]
    Mac,
    /// The fake adapter on an engine thread of the macOS adapter's kind.
    #[cfg(target_os = "macos")]
    FakeThread(FakeAdapter),
}

/// The fake adapter and its target engine, in the desk engine's task.
pub(crate) struct Local {
    pub(crate) target: TargetEngine,
    pub(crate) shim: FakeAdapter,
    held: HeldFile,
}

impl Local {
    fn parts(&mut self) -> (&mut TargetEngine, &mut FakeAdapter, &mut HeldFile) {
        (&mut self.target, &mut self.shim, &mut self.held)
    }
}

pub(crate) enum Adapter {
    Fake(Arc<Mutex<Local>>),
    #[cfg(target_os = "macos")]
    Thread(Box<ThreadSide>),
}

/// What an engine thread reports, and what the desk engine does about it.
#[cfg(target_os = "macos")]
pub(crate) use super::mac::{Effect, Message};
/// No engine thread runs off macOS, so nothing reports.
#[cfg(not(target_os = "macos"))]
pub(crate) type Message = std::convert::Infallible;
pub(crate) type Messages = tokio::sync::mpsc::UnboundedReceiver<Message>;

impl Adapter {
    /// The adapter `spec` names, with the crash record in `dir`, and what
    /// other threads reach of it. The fake adapter in the task replays the
    /// record at once; an engine thread does it in its first job (R144).
    pub(crate) fn new(me: DeviceId, dir: &Path, spec: Spec, feed: Arc<Feed>) -> (Adapter, Reach) {
        let held = HeldFile::new(dir);
        let inhibit = Arc::new(Mutex::new(Inhibit::default()));
        match spec {
            Spec::Fake(shim) => {
                let local = Arc::new(Mutex::new(Local::new(me, shim, held)));
                let reach = Reach {
                    feed,
                    inhibit,
                    route: Route::Local(local.clone()),
                };
                (Adapter::Fake(local), reach)
            }
            #[cfg(target_os = "macos")]
            Spec::Mac => Adapter::thread(me, Spawner::Mac, held, inhibit, feed),
            #[cfg(target_os = "macos")]
            Spec::FakeThread(shim) => Adapter::thread(me, Spawner::fake(shim), held, inhibit, feed),
        }
    }

    #[cfg(target_os = "macos")]
    fn thread(
        me: DeviceId,
        spawner: Spawner,
        held: HeldFile,
        inhibit: Arc<Mutex<Inhibit>>,
        feed: Arc<Feed>,
    ) -> (Adapter, Reach) {
        let side = ThreadSide::new(me, spawner, held, inhibit.clone(), feed.clone());
        let reach = Reach {
            feed,
            inhibit,
            route: Route::Thread {
                runner: side.runner_slot(),
                held: side.held(),
                permissions: side.permissions_slot(),
            },
        };
        (Adapter::Thread(Box::new(side)), reach)
    }

    /// The fake adapter in the task, for unit tests.
    #[cfg(test)]
    pub(crate) fn local(me: DeviceId, dir: &Path, shim: FakeAdapter) -> Adapter {
        Adapter::Fake(Arc::new(Mutex::new(Local::new(
            me,
            shim,
            HeldFile::new(dir),
        ))))
    }

    /// Whether this Mac lists `desk.v1` in its services: the macOS adapter,
    /// or a ready fake adapter under test.
    pub(crate) fn advertises(&self) -> bool {
        match self {
            Adapter::Fake(local) => lock(local).shim.advertises(),
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.advertises(),
        }
    }

    /// What injection the fake adapter recorded; nothing for the macOS one.
    pub(crate) fn log(&self) -> Arc<Mutex<Vec<Injected>>> {
        match self {
            Adapter::Fake(local) => lock(local).shim.log(),
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.log(),
        }
    }

    pub(crate) fn readiness(&self) -> ReadinessState {
        match self {
            Adapter::Fake(local) => lock(local).shim.readiness(),
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.readiness(),
        }
    }

    /// The input permissions as last read for musterd itself, and whether
    /// musterd must restart before they take effect (R104). The fake
    /// adapter in the task is read now and measures nothing; an engine
    /// thread reads them when it prepares, every 5 s, and after a request.
    pub(crate) fn permissions(&self) -> Option<(InputPermissions, bool)> {
        match self {
            Adapter::Fake(local) => lock(local)
                .shim
                .permissions()
                .ok()
                .map(|read| (read, false)),
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.permissions(),
        }
    }

    /// This Mac's session for the seat (§5.8): the signals' suspensions,
    /// `Displays` without a usable display (R72), and a failed adapter for
    /// one that cannot post (R103).
    pub(crate) fn session(&self, feed: &Feed) -> Availability {
        let mut session = feed.availability();
        let cannot_inject = match self {
            Adapter::Fake(_) => false,
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.cannot_inject(),
        };
        session.set_failed(cannot_inject);
        session.set(Suspension::Displays, self.inventory_panels().is_empty());
        session
    }

    pub(crate) fn inventory_panels(&self) -> Vec<InventoryPanel> {
        match self {
            Adapter::Fake(local) => lock(local).shim.inventory_panels(),
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.inventory_panels(),
        }
    }

    /// The fake adapter's displays change, as a hotplug would. The new
    /// inventory when the desk engine applies it at once; an engine thread
    /// reports it at its next display read (R73).
    pub(crate) fn set_displays(
        &mut self,
        displays: Vec<FakeDisplay>,
    ) -> Option<Vec<InventoryPanel>> {
        match self {
            Adapter::Fake(local) => {
                let local = lock(local);
                local.shim.set_displays(displays);
                Some(local.shim.inventory_panels())
            }
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => {
                side.set_displays(displays);
                None
            }
        }
    }

    /// The engine thread's messages, taken once by the desk engine's loop.
    pub(crate) fn take_messages(&mut self) -> Option<Messages> {
        match self {
            Adapter::Fake(_) => None,
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.take_messages(),
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn message(&mut self, message: Message) -> Option<Effect> {
        match self {
            Adapter::Fake(_) => None,
            Adapter::Thread(side) => side.message(message),
        }
    }

    /// Starts an engine thread and waits for its first display read; the
    /// fake adapter in the task is ready as it is.
    pub(crate) async fn start(&mut self) {
        match self {
            Adapter::Fake(_) => {}
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.start().await,
        }
    }

    /// Every tick: the target engine's keepalive (R120) in the task; for an
    /// engine thread, the owner's restart after a failure when sharing is
    /// turned on (`enabled`). An engine thread polls displays and Secure
    /// Input for as long as it runs, whatever the desk's run state, so a
    /// paused Mac's display changes still reach its peers (ADR 0451).
    pub(crate) fn tick(&mut self, now_ns: u64, enabled: bool) {
        match self {
            Adapter::Fake(local) => {
                let _ = enabled;
                let mut local = lock(local);
                let (target, shim, held) = local.parts();
                target.tick(shim, now_ns);
                held.observe(target);
            }
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.tick(enabled),
        }
    }

    /// The end of the desk service. An engine thread is joined: it
    /// destroys the handle, which releases everything injected and restores
    /// the cursor, before the daemon exits (R144).
    pub(crate) async fn stop(&mut self) {
        match self {
            Adapter::Fake(local) => {
                let mut local = lock(local);
                let (target, shim, held) = local.parts();
                target.release_all_streams(shim, ReleaseTrigger::AdapterStopped);
                held.observe(target);
            }
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.stop().await,
        }
    }

    // -----------------------------------------------------------------------
    // The target engine
    // -----------------------------------------------------------------------

    /// Opens the stream of a visitor admitted at desk point `at`. An
    /// engine thread also seats it in its arbitration (R149), so this Mac's
    /// own input takes it back; the fake adapter in the task has no own
    /// input.
    pub(crate) fn open_stream(
        &mut self,
        source: &DeviceId,
        epoch: Epoch,
        generation: u64,
        at: DeskPoint,
        now_ns: u64,
    ) -> Result<(), Refusal> {
        match self {
            Adapter::Fake(local) => {
                let _ = at;
                let mut local = lock(local);
                let (target, shim, _) = local.parts();
                target.open_stream(shim, source, epoch, generation, now_ns)
            }
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.open_stream(source, epoch, generation, at),
        }
    }

    pub(crate) fn close_stream(&mut self, source: &DeviceId, trigger: ReleaseTrigger) {
        match self {
            Adapter::Fake(local) => {
                let mut local = lock(local);
                let (target, shim, held) = local.parts();
                target.close_stream(shim, source, trigger);
                held.observe(target);
            }
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.close_stream(source, trigger),
        }
    }

    pub(crate) fn release_all_streams(&mut self, trigger: ReleaseTrigger) {
        match self {
            Adapter::Fake(local) => {
                let mut local = lock(local);
                let (target, shim, held) = local.parts();
                target.release_all_streams(shim, trigger);
                held.observe(target);
            }
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.release_all_streams(trigger),
        }
    }

    /// One event of `source`'s admitted stream. In the task it is validated
    /// and injected at once; on an engine thread it is buffered (R32) and
    /// validated there.
    pub(crate) fn receive(
        &mut self,
        source: &DeviceId,
        gates: Gates,
        panels: &[Panel],
        event: DeskEvent,
        encoded_len: usize,
        now_ns: u64,
    ) -> Result<(), Refusal> {
        match self {
            Adapter::Fake(local) => {
                let mut local = lock(local);
                let (target, shim, held) = local.parts();
                let received =
                    target.receive(shim, &gates, panels, source, &event, encoded_len, now_ns);
                held.observe(target);
                received.map(|_| ())
            }
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => {
                let _ = now_ns;
                side.receive(source, gates, panels, event, encoded_len)
            }
        }
    }

    /// A pointer-only visitor's cursor placement (R92). In the task it is
    /// placed at once; on an engine thread only `source`'s latest placement
    /// is kept and moved with its stream's buffer (R32), so a burst of
    /// motion costs at most one pending job.
    pub(crate) fn place(
        &mut self,
        source: &DeviceId,
        panels: &[Panel],
        at: DeskPoint,
        allowed: bool,
    ) {
        match self {
            Adapter::Fake(local) => {
                let _ = source;
                let mut local = lock(local);
                let (target, shim, _) = local.parts();
                target.place(shim, panels, at, allowed);
            }
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.place(source, panels, at, allowed),
        }
    }
}

// ---------------------------------------------------------------------------
// This Mac's capture (S9 part 3)
// ---------------------------------------------------------------------------

impl Adapter {
    /// Arms this Mac's capture for the run `epoch` over `view`; `fresh`
    /// when the owner started sharing, so interruptions count afresh (R87).
    /// The answer, when the adapter gives it at once: the fake adapter
    /// arms only if it can send its pointer (R103, R105). An engine thread
    /// measures its tap and answers through its messages
    /// (`Effect::CaptureAck`).
    pub(crate) fn capture_arm(
        &mut self,
        epoch: Epoch,
        view: &CaptureView,
        fresh: bool,
    ) -> Option<CaptureAck> {
        match self {
            Adapter::Fake(local) => {
                let _ = (view, fresh);
                Some(match lock(local).shim.readiness() {
                    ReadinessState::Ready(caps) if caps.can_send() => CaptureAck::Armed { epoch },
                    ReadinessState::Ready(caps) => CaptureAck::NotArmed { caps: Some(caps) },
                    _ => CaptureAck::NotArmed { caps: None },
                })
            }
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.capture_arm(epoch, view, fresh),
        }
    }

    /// Disarms this Mac's capture: its stream is released on its target
    /// with `trigger` and its cursor comes home (R96); `stop_tap` when
    /// sharing is no longer wanted. An engine thread answers after the
    /// releases.
    pub(crate) fn capture_disarm(
        &mut self,
        trigger: ReleaseTrigger,
        stop_tap: bool,
    ) -> Option<CaptureAck> {
        match self {
            Adapter::Fake(_) => {
                let _ = (trigger, stop_tap);
                Some(CaptureAck::Disarmed)
            }
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.capture_disarm(trigger, stop_tap),
        }
    }

    /// The source engine routes over `view` from now on.
    pub(crate) fn set_view(&mut self, view: &CaptureView) {
        match self {
            Adapter::Fake(_) => {
                let _ = view;
            }
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.set_view(view),
        }
    }

    /// Takes this Mac's stream back from `target` with `trigger`, only if
    /// it is still there: a recall never undoes a later crossing.
    pub(crate) fn recall(&mut self, target: &DeviceId, trigger: ReleaseTrigger) {
        match self {
            Adapter::Fake(_) => {
                let _ = (target, trigger);
            }
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.recall(target, trigger),
        }
    }

    /// The desk engine no longer recalls `target`: a recall of it not
    /// queued yet is dropped, so it cannot undo a crossing into `target`
    /// that comes after.
    pub(crate) fn forget_recall(&mut self, target: &DeviceId) {
        match self {
            Adapter::Fake(_) => {
                let _ = target;
            }
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => side.forget_recall(target),
        }
    }

    /// This Mac's own use of its keyboard and mouse at home (R8 item 1,
    /// R151), when the adapter knows it at once: the fake adapter in the
    /// task has no own input; an engine thread is asked for a sample, which
    /// comes back through its messages (`Effect::LocalUse`).
    pub(crate) fn sample_local_use(&mut self) -> Option<LocalSample> {
        match self {
            Adapter::Fake(_) => None,
            #[cfg(target_os = "macos")]
            Adapter::Thread(side) => {
                side.sample_local_use();
                None
            }
        }
    }
}

impl Local {
    /// The fake adapter in the task replays the crash record at once
    /// (R144).
    fn new(me: DeviceId, mut shim: FakeAdapter, mut held: HeldFile) -> Local {
        let recovery = recover(&mut shim, held.read());
        if recovery.keys + recovery.buttons > 0 {
            log::info!(
                "desk: released {} keys and {} buttons an earlier run left down",
                recovery.keys,
                recovery.buttons
            );
        }
        held.clear();
        Local {
            target: TargetEngine::new(me, TargetConfig::default()),
            shim,
            held,
        }
    }
}

/// What other threads reach of the adapter: the will-sleep hook, Locked
/// Use's inhibit fence, and the tests' session signals.
pub(crate) struct Reach {
    feed: Arc<Feed>,
    inhibit: Arc<Mutex<Inhibit>>,
    route: Route,
}

enum Route {
    Local(Arc<Mutex<Local>>),
    #[cfg(target_os = "macos")]
    Thread {
        runner: Arc<Mutex<Option<Arc<dyn Runner>>>>,
        held: Arc<Mutex<HeldFile>>,
        /// The engine thread's last permission read.
        permissions: Arc<Mutex<Option<InputPermissions>>>,
    },
}

impl Reach {
    pub(crate) fn feed(&self) -> &Arc<Feed> {
        &self.feed
    }

    /// The will-sleep hook (ADR 0427): everything the target engine
    /// injected is released before the sleep is acknowledged, within
    /// `RELEASE_BEFORE_SLEEP` on an engine thread. The session feed already says the Mac is
    /// going to sleep, so nothing is injected after it and the visitor is
    /// revoked with `ASLEEP` at the desk engine's next tick.
    pub(crate) fn will_sleep(&self) {
        let started = Instant::now();
        match &self.route {
            Route::Local(local) => {
                let mut local = lock(local);
                let (target, shim, held) = local.parts();
                target.release_all_streams(shim, ReleaseTrigger::Suspended);
                held.observe(target);
            }
            #[cfg(target_os = "macos")]
            Route::Thread { runner, held, .. } => {
                let Some(runner) = lock(runner).clone() else {
                    return;
                };
                let held = held.clone();
                let released = mac::call(
                    &*runner,
                    move |side| {
                        let (target, shim) = side.parts();
                        target.release_all_streams(shim, ReleaseTrigger::Suspended);
                        lock(&held).observe(target);
                    },
                    RELEASE_BEFORE_SLEEP,
                );
                if let Err(error) = released {
                    log::warn!("desk: input not released before sleep: {error:?}");
                    return;
                }
            }
        }
        log::info!(
            "desk: released injected input before sleep in {:?}",
            started.elapsed()
        );
    }

    /// Locked Use asks for inhibit (R94): every stream on this Mac is
    /// released, then the shim refuses every post until it is cleared.
    /// Without a running adapter the request is recorded and applied when
    /// it starts. No answer within 2 s is a refusal: Locked Use fails
    /// closed.
    pub(crate) fn inhibit(&self) -> InhibitAck {
        match &self.route {
            Route::Local(local) => {
                let mut local = lock(local);
                let (target, shim, _) = local.parts();
                lock(&self.inhibit).apply(shim, target)
            }
            #[cfg(target_os = "macos")]
            Route::Thread { runner, held, .. } => {
                let Some(runner) = lock(runner).clone() else {
                    return lock(&self.inhibit).record();
                };
                let (inhibit, held) = (self.inhibit.clone(), held.clone());
                mac::call(
                    &*runner,
                    move |side| {
                        let (target, shim) = side.parts();
                        let ack = lock(&inhibit).apply(shim, target);
                        lock(&held).observe(target);
                        ack
                    },
                    INHIBIT_TIMEOUT,
                )
                .unwrap_or(InhibitAck::Refused(ShimError::State))
            }
        }
    }

    /// Clears inhibit once Locked Use reports the console relocked and the
    /// cover released (R94). False while either is missing, or when the
    /// shim refused.
    pub(crate) fn clear_inhibit(&self, relocked: bool, cover_released: bool) -> bool {
        match &self.route {
            Route::Local(local) => {
                let mut local = lock(local);
                let (_, shim, _) = local.parts();
                lock(&self.inhibit).clear(Some(shim), relocked, cover_released)
            }
            #[cfg(target_os = "macos")]
            Route::Thread { runner, .. } => {
                let Some(runner) = lock(runner).clone() else {
                    return lock(&self.inhibit).clear::<dyn Shim>(None, relocked, cover_released);
                };
                let inhibit = self.inhibit.clone();
                mac::call(
                    &*runner,
                    move |side| {
                        let shim = side.parts().1;
                        lock(&inhibit).clear(Some(shim), relocked, cover_released)
                    },
                    INHIBIT_TIMEOUT,
                )
                .unwrap_or(false)
            }
        }
    }
}

impl Reach {
    /// The input permissions as last read for musterd itself (R102):
    /// `DeviceState.input_monitoring` and `post_event`. The fake adapter in
    /// the task is read now; an engine thread's last read is kept.
    pub(crate) fn permissions(&self) -> Option<InputPermissions> {
        match &self.route {
            Route::Local(local) => lock(local).shim.permissions().ok(),
            #[cfg(target_os = "macos")]
            Route::Thread { permissions, .. } => *lock(permissions),
        }
    }

    /// One prompt for one grant, then every value re-read (R79, R105). On
    /// an engine thread it runs as a job, within [`REQUEST_TIMEOUT`]; the
    /// caller is off the async runtime.
    pub(crate) fn request(&self, which: PermissionRequest) -> Result<InputPermissions, Error> {
        let refused = |error| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::PERMISSION_NOT_REQUESTED,
                error = format!("{:?}", error)
            ))
        };
        match &self.route {
            Route::Local(local) => lock(local).shim.request(which).map_err(refused),
            #[cfg(target_os = "macos")]
            Route::Thread {
                runner,
                permissions,
                ..
            } => {
                let runner = lock(runner).clone().ok_or_else(|| {
                    Error::Unavailable(muster_agent::display!(
                        daemon_errors::INPUT_ADAPTER_NOT_RUNNING
                    ))
                })?;
                let slot = permissions.clone();
                let after = mac::call(
                    &*runner,
                    move |side| {
                        let after = side.parts().1.request(which);
                        if let Ok(read) = after {
                            *lock(&slot) = Some(read);
                        }
                        after
                    },
                    REQUEST_TIMEOUT,
                )
                .map_err(|error| {
                    Error::Unavailable(muster_agent::display!(
                        daemon_errors::INPUT_ADAPTER_NO_ANSWER,
                        error = format!("{:?}", error)
                    ))
                })?;
                after.map_err(refused)
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
