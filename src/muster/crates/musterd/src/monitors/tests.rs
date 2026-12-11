// Portions of this file are ported from Flowbar's
// Tests/FlowbarTests/DisplayDisconnectTests.swift
// (theDisconnectedListSurvivesARelaunch,
// theLastActiveDisplayCannotBeDisconnected,
// aLoneDisplayCannotBeDisconnected) under the MIT License; the copyright
// notice and license text are in docs/third-party/flowbar-MIT.txt.

//! The monitors actor against an in-process helper (ADR 0432, ADR 0434,
//! ADR 0448). Time is tokio's paused clock, so the 1 s ping, the 2 s and
//! 10 s deadlines, the 3 s settle, the restart backoff and the recovery's
//! 30 s grace run as they do on a Mac, without waiting. The fake helper
//! disconnects nothing: a configuration only flips its own display's
//! `active` flag. Nobody touches the fake Mac unless a test says so.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use async_trait::async_trait;
use muster_core::DeviceId;
use muster_monitors::control::decode_saved;
use muster_monitors::quiet::SETTLE;
use muster_monitors::recover::{BACKOFF, GRACE, IDLE_CAP, RELIST};
use muster_monitors::restore::PendingRestore;
use muster_platform::monitors_wire::{CONFIGURATION_PING_DEADLINE, MAX_DISPLAYS};
use v1::monitors_request::Op;

use super::*;

const GAMMA: &str = "0A000000-0000-4000-8000-00000000000A";
const DDC: &str = "0D000000-0000-4000-8000-00000000000D";
const NATIVE: &str = "0B000000-0000-4000-8000-0000000000B1";
/// Long enough for anything the actor schedules, short of a hang.
const PATIENCE: Duration = Duration::from_secs(120);

/// What the fake helper was asked, with the helper generation.
#[derive(Clone, Debug, PartialEq)]
enum Call {
    Launch(u64),
    List(u64),
    Read(u64, String, Method),
    Set(u64, String, Value),
    Configure(u64, Configuration),
    Stop(u64),
    Kill(u64),
}

/// The displays and the switches every fake helper generation shares.
struct Shared {
    start: Instant,
    /// A configuration flips a display's `active` flag here.
    displays: Mutex<Vec<Display>>,
    levels: Mutex<BTreeMap<String, f32>>,
    calls: Mutex<Vec<(Duration, Call)>>,
    launches: AtomicU64,
    /// The main thread answers pings.
    answer_pings: AtomicBool,
    /// DDC writes never return while the helper lives.
    hang_ddc: AtomicBool,
    /// DDC writes fail with no reply.
    fail_ddc: AtomicBool,
    /// Writes by these methods wait until they are let go.
    held: watch::Sender<Vec<Method>>,
    /// The helper found the display configuration call.
    configuration: AtomicBool,
    /// Configurations wait in the helper until this is false.
    configure_held: watch::Sender<bool>,
    /// The next configuration is answered with this instead of running.
    configure_answer: Mutex<Option<Body>>,
    /// Configurations are answered as made and change nothing.
    configure_stuck: AtomicBool,
    /// Lists fail.
    fail_lists: AtomicBool,
}

impl Shared {
    fn new(displays: Vec<Display>) -> Arc<Shared> {
        let levels = displays
            .iter()
            .filter_map(|d| Some((d.uuid.clone(), d.level?)))
            .collect();
        Arc::new(Shared {
            start: Instant::now(),
            displays: Mutex::new(displays),
            levels: Mutex::new(levels),
            calls: Mutex::new(Vec::new()),
            launches: AtomicU64::new(0),
            answer_pings: AtomicBool::new(true),
            hang_ddc: AtomicBool::new(false),
            fail_ddc: AtomicBool::new(false),
            held: watch::channel(Vec::new()).0,
            configuration: AtomicBool::new(true),
            configure_held: watch::channel(false).0,
            configure_answer: Mutex::new(None),
            configure_stuck: AtomicBool::new(false),
            fail_lists: AtomicBool::new(false),
        })
    }

    fn configurations(&self) -> Vec<Configuration> {
        self.calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::Configure(_, configuration) => Some(configuration),
                _ => None,
            })
            .collect()
    }

    /// Writes by `method` wait in the helper until [`Shared::let_go`].
    fn hold(&self, method: Method) {
        self.held.send_modify(|held| held.push(method));
    }

    fn let_go(&self, method: Method) {
        self.held.send_modify(|held| held.retain(|m| *m != method));
    }

    fn record(&self, call: Call) {
        self.calls
            .lock()
            .unwrap()
            .push((self.start.elapsed(), call));
    }

    fn calls(&self) -> Vec<Call> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .map(|(_, call)| call.clone())
            .collect()
    }

    /// When `call` was first made.
    fn when(&self, call: &Call) -> Option<Duration> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .find(|(_, made)| made == call)
            .map(|(at, _)| *at)
    }

    fn sets_to(&self, uuid: &str) -> Vec<(u64, Value)> {
        self.calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::Set(generation, to, value) if to == uuid => Some((generation, value)),
                _ => None,
            })
            .collect()
    }
}

struct FakeHelper {
    generation: u64,
    shared: Arc<Shared>,
    gone: watch::Sender<bool>,
    notices: mpsc::UnboundedSender<Notice>,
}

impl FakeHelper {
    fn gone(&self) -> bool {
        *self.gone.borrow()
    }

    async fn until_gone(&self) -> CallError {
        let mut gone = self.gone.subscribe();
        loop {
            if *gone.borrow_and_update() {
                return CallError::Gone;
            }
            if gone.changed().await.is_err() {
                return CallError::Gone;
            }
        }
    }

    fn exit(&self) {
        if !self.gone.send_replace(true) {
            let _ = self.notices.send(Notice::Exited);
        }
    }

    /// Waits while writes by `method` are held; a helper that goes away
    /// ends the wait with `Gone`.
    async fn wait_while_held(&self, method: Method) -> Result<(), CallError> {
        let mut held = self.shared.held.subscribe();
        let mut gone = self.gone.subscribe();
        loop {
            if *gone.borrow_and_update() {
                return Err(CallError::Gone);
            }
            if !held.borrow_and_update().contains(&method) {
                return Ok(());
            }
            tokio::select! {
                _ = held.changed() => {}
                _ = gone.changed() => {}
            }
        }
    }
}

#[async_trait]
impl Helper for FakeHelper {
    async fn ping(&self) -> Result<Duration, CallError> {
        if self.gone() {
            return Err(CallError::Gone);
        }
        if !self.shared.answer_pings.load(Ordering::SeqCst) {
            return Err(self.until_gone().await);
        }
        // A configuration holds the main thread: the echo waits for it.
        let mut held = self.shared.configure_held.subscribe();
        let mut gone = self.gone.subscribe();
        loop {
            if *gone.borrow_and_update() {
                return Err(CallError::Gone);
            }
            if !*held.borrow_and_update() {
                return Ok(Duration::ZERO);
            }
            tokio::select! {
                _ = held.changed() => {}
                _ = gone.changed() => {}
            }
        }
    }

    async fn list(&self) -> Result<Vec<Display>, CallError> {
        if self.gone() {
            return Err(CallError::Gone);
        }
        self.shared.record(Call::List(self.generation));
        if self.shared.fail_lists.load(Ordering::SeqCst) {
            return Err(CallError::Timeout);
        }
        let levels = self.shared.levels.lock().unwrap();
        let displays = self.shared.displays.lock().unwrap();
        Ok(displays
            .iter()
            .map(|display| Display {
                level: display
                    .display_services
                    .then(|| levels.get(&display.uuid).copied())
                    .flatten(),
                ..display.clone()
            })
            .collect())
    }

    async fn read(&self, uuid: &str, method: Method) -> Result<Read, CallError> {
        if self.gone() {
            return Err(CallError::Gone);
        }
        self.shared
            .record(Call::Read(self.generation, uuid.to_owned(), method));
        let level = self
            .shared
            .levels
            .lock()
            .unwrap()
            .get(uuid)
            .copied()
            .unwrap_or(0.5);
        Ok(match method {
            Method::DisplayServices => Read::DisplayServices(level),
            Method::Ddc => Read::Ddc {
                current: (level * 100.0).round() as u16,
                maximum: 100,
            },
            Method::Gamma => Read::Gamma(1.0),
        })
    }

    async fn set(&self, uuid: &str, value: Value, verify: bool) -> Result<Body, CallError> {
        if self.gone() {
            return Err(CallError::Gone);
        }
        self.shared
            .record(Call::Set(self.generation, uuid.to_owned(), value));
        self.wait_while_held(value.method()).await?;
        if value.method() == Method::Ddc {
            if self.shared.hang_ddc.load(Ordering::SeqCst) {
                return Err(self.until_gone().await);
            }
            if self.shared.fail_ddc.load(Ordering::SeqCst) {
                return Ok(Body::Failed(Failure::NoReply));
            }
        }
        let level = match value {
            Value::DisplayServices(level) | Value::Ddc(level) => Some(level),
            Value::DdcRaw(raw) => Some(f32::from(raw) / 100.0),
            Value::Gamma(_) => None,
        };
        if let Some(level) = level {
            self.shared
                .levels
                .lock()
                .unwrap()
                .insert(uuid.to_owned(), level);
        }
        Ok(Body::Wrote {
            wrote: if verify {
                muster_platform::monitors_wire::Wrote::Verified
            } else {
                muster_platform::monitors_wire::Wrote::Applied
            },
            read: None,
        })
    }

    fn configuration(&self) -> bool {
        self.shared.configuration.load(Ordering::SeqCst)
    }

    async fn configure(&self, configuration: Configuration) -> Result<Body, CallError> {
        if self.gone() {
            return Err(CallError::Gone);
        }
        self.shared
            .record(Call::Configure(self.generation, configuration.clone()));
        // The helper refuses a request it does not accept, as its `Main`
        // does.
        if !configuration.valid() {
            return Ok(Body::Refused(Refusal::BadRequest));
        }
        let mut held = self.shared.configure_held.subscribe();
        let mut gone = self.gone.subscribe();
        loop {
            if *gone.borrow_and_update() {
                return Err(CallError::Gone);
            }
            if !*held.borrow_and_update() {
                break;
            }
            tokio::select! {
                _ = held.changed() => {}
                _ = gone.changed() => {}
            }
        }
        if let Some(body) = self.shared.configure_answer.lock().unwrap().take() {
            return Ok(body);
        }
        let mut displays = self.shared.displays.lock().unwrap();
        // A recovery's reconnect is refused while any other display is
        // active, as the helper's `configure` does (ADR 0448).
        if configuration.recover
            && !displays
                .iter()
                .any(|display| display.uuid == configuration.uuid && display.active)
            && displays.iter().any(|display| display.active)
        {
            return Ok(Body::Refused(Refusal::DisplayActive));
        }
        if self.shared.configure_stuck.load(Ordering::SeqCst) {
            let id = displays
                .iter()
                .find(|display| display.uuid == configuration.uuid)
                .map_or(0, |display| display.id);
            return Ok(Body::Configured { display: id });
        }
        match displays
            .iter_mut()
            .find(|display| display.uuid == configuration.uuid)
        {
            Some(display) => {
                display.active = configuration.enabled;
                Ok(Body::Configured {
                    display: display.id,
                })
            }
            None => Ok(Body::Refused(Refusal::UnknownDisplay)),
        }
    }

    async fn stop(&self) {
        self.shared.record(Call::Stop(self.generation));
        let _ = self.notices.send(Notice::Stopped);
        self.exit();
    }

    async fn kill(&self) {
        self.shared.record(Call::Kill(self.generation));
        self.exit();
    }
}

struct FakeLauncher {
    shared: Arc<Shared>,
}

#[async_trait]
impl Launcher for FakeLauncher {
    async fn launch(&self) -> Result<Started, String> {
        let generation = self.shared.launches.fetch_add(1, Ordering::SeqCst) + 1;
        self.shared.record(Call::Launch(generation));
        let (notices, receiver) = mpsc::unbounded_channel();
        let helper = FakeHelper {
            generation,
            shared: self.shared.clone(),
            gone: watch::channel(false).0,
            notices,
        };
        Ok((Arc::new(helper), receiver))
    }
}

#[derive(Default)]
struct FakeEnv {
    flowbar: AtomicBool,
    /// Someone types at the Mac all the time.
    typing: AtomicBool,
    /// Otherwise the last touch ([`FakeEnv::touch`]); with none, nobody has
    /// touched it for as long as the HID idle time can tell (its cap).
    touched: Mutex<Option<Instant>>,
}

impl FakeEnv {
    /// One key press now.
    fn touch(&self) {
        *self.touched.lock().unwrap() = Some(Instant::now());
    }
}

impl Env for FakeEnv {
    fn flowbar_brightness_sync(&self) -> bool {
        self.flowbar.load(Ordering::SeqCst)
    }

    fn input_idle(&self) -> Duration {
        if self.typing.load(Ordering::SeqCst) {
            return Duration::ZERO;
        }
        self.touched
            .lock()
            .unwrap()
            .map_or(IDLE_CAP, |at| at.elapsed().min(IDLE_CAP))
    }
}

struct Rig {
    monitors: Monitors,
    shared: Arc<Shared>,
    store: Arc<Store>,
    disk: Disk,
    env: Arc<FakeEnv>,
}

/// A store and the directory it lives in, removed with the last clone.
#[derive(Clone)]
struct Disk {
    store: Arc<Store>,
    _dir: Arc<tempfile::TempDir>,
}

fn disk() -> Disk {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("muster.db")).unwrap();
    Disk {
        store: Arc::new(store),
        _dir: Arc::new(dir),
    }
}

fn rig(displays: Vec<Display>) -> Rig {
    rig_on(disk(), displays, false)
}

fn rig_on(disk: Disk, displays: Vec<Display>, flowbar: bool) -> Rig {
    let store = disk.store.clone();
    let shared = Shared::new(displays);
    let env = Arc::new(FakeEnv::default());
    env.flowbar.store(flowbar, Ordering::SeqCst);
    let monitors = Monitors::with(
        store.clone(),
        Arc::new(FakeLauncher {
            shared: shared.clone(),
        }),
        env.clone(),
    );
    Rig {
        monitors,
        shared,
        store,
        disk,
        env,
    }
}

/// An external display: gamma always, DDC if `ddc`; or the built-in one
/// with DisplayServices.
fn display(uuid: &str, id: u32, display_services: bool, ddc: bool, level: Option<f32>) -> Display {
    Display {
        uuid: uuid.to_owned(),
        id,
        name: Some("Test display".into()),
        built_in: display_services,
        main: id == 1,
        active: true,
        asleep: false,
        points: [1512, 982],
        pixels: [3024, 1964],
        refresh_hz: 60.0,
        physical_mm: [302, 196],
        display_services,
        ddc,
        gamma: true,
        level,
    }
}

fn panel<'a>(status: &'a v1::MonitorsStatus, uuid: &str) -> &'a v1::MonitorPanel {
    status
        .panels
        .iter()
        .find(|panel| panel.uuid == uuid)
        .unwrap_or_else(|| panic!("no panel {uuid} in {status:?}"))
}

async fn set(monitors: &Monitors, uuid: &str, level: f32) -> v1::MonitorsStatus {
    monitors
        .request(Op::SetLevel(v1::MonitorSetLevel {
            uuid: uuid.to_owned(),
            level,
            commit: true,
        }))
        .await
        .unwrap()
}

async fn status_until(
    monitors: &Monitors,
    what: &str,
    ready: impl Fn(&v1::MonitorsStatus) -> bool,
) -> v1::MonitorsStatus {
    let mut status = monitors.status.clone();
    let found = tokio::time::timeout(PATIENCE, async {
        status.wait_for(|s| ready(s)).await.map(|s| s.clone())
    })
    .await;
    match found {
        Ok(Ok(status)) => status,
        _ => panic!("no {what}: {:?}", *monitors.status.borrow()),
    }
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !ready() {
        assert!(Instant::now() < deadline, "no {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Waits until the fake helper was asked `call`.
async fn until_called(shared: &Shared, what: &str, call: &Call) {
    let deadline = Instant::now() + PATIENCE;
    while !shared.calls().contains(call) {
        assert!(Instant::now() < deadline, "no {what}: {:?}", shared.calls());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn log_until(monitors: &Monitors, what: &str, ready: impl Fn(&[DdcEntry]) -> bool) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let log = monitors.ddc_log().await;
        if ready(&log) {
            return;
        }
        assert!(Instant::now() < deadline, "no {what}: {log:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn stored_record(store: &Store) -> Record {
    Record::decode(&store.kv_get(record::RESTORE).unwrap().unwrap_or_default())
}

fn stored_desired(store: &Store) -> BTreeMap<String, Saved> {
    decode_saved(&store.kv_get(record::DESIRED).unwrap().unwrap_or_default())
}

/// A desk dim of a DDC display being restored: its saved DDC level, and its
/// software scale when `gamma_scale` holds one, still to go back.
fn restoring(gamma_scale: Option<f32>, ddc_only: bool) -> Entry {
    let requester = DeviceId([7; 32]);
    Entry {
        hardware: Some(Hardware::Ddc { raw: 60, max: 100 }),
        gamma_scale,
        gamma_applied: false,
        origin: Origin::DeskDim {
            requester,
            request: 9,
        },
        pending_restore: Some(PendingRestore {
            requester,
            request: 9,
            ddc_only,
            at: 1,
        }),
        at: 1,
    }
}

/// A rig whose record holds `entry` for its one display, a DDC display.
fn rig_restoring(entry: Entry) -> Rig {
    let disk = disk();
    let mut record = Record::default();
    record.set(DDC, Some(entry));
    disk.store
        .kv_set(record::RESTORE, &record.encode())
        .unwrap();
    rig_on(disk, vec![display(DDC, 3, false, true, None)], false)
}

/// Holds a restore's gamma write in flight on helper 1, then lets that
/// helper miss its pings until it is killed. Returns when it was killed.
async fn crash_during_the_restores_gamma_step(rig: &Rig) -> Duration {
    rig.shared.hold(Method::Gamma);
    let gamma = Call::Set(1, DDC.into(), Value::Gamma(1.0));
    until_called(&rig.shared, "the restore's gamma write", &gamma).await;
    rig.shared.answer_pings.store(false, Ordering::SeqCst);
    until_called(&rig.shared, "kill", &Call::Kill(1)).await;
    rig.shared.answer_pings.store(true, Ordering::SeqCst);
    rig.shared.let_go(Method::Gamma);
    rig.shared.when(&Call::Kill(1)).unwrap()
}

fn dimmed(at: u64) -> Entry {
    Entry {
        hardware: None,
        gamma_scale: Some(1.0),
        gamma_applied: true,
        origin: Origin::DeskDim {
            requester: DeviceId([7; 32]),
            request: 1,
        },
        pending_restore: None,
        at,
    }
}

/// The status says once the helper has listed the displays, so the app
/// can tell "not listed yet" from "no display" (ADR 0436).
#[tokio::test(start_paused = true)]
async fn listed_after_first_list() {
    let rig = rig(Vec::new());
    assert!(!rig.monitors.status.borrow().listed);
    let listed = status_until(&rig.monitors, "the first list", |s| s.listed).await;
    assert!(listed.panels.is_empty());
}

/// §7.4: the helper exits before the cover goes up, nothing is written
/// under it, and once the cover is gone and the displays have been steady
/// for 3 s a new helper puts the level back.
#[tokio::test(start_paused = true)]
async fn helper_stopped_before_cover() {
    let rig = rig(vec![display(GAMMA, 2, false, false, None)]);
    status_until(&rig.monitors, "display", |s| s.panels.len() == 1).await;
    set(&rig.monitors, GAMMA, 0.4).await;
    let first = Call::Set(1, GAMMA.into(), Value::Gamma(0.4));
    until_called(&rig.shared, "first level", &first).await;
    assert!(stored_record(&rig.store).get(GAMMA).unwrap().gamma_applied);

    let hold = rig.monitors.raise(Cover::LockedUse).await;
    let calls = rig.shared.calls();
    assert!(
        calls.contains(&Call::Stop(1)),
        "the helper exits before the cover: {calls:?}"
    );
    assert!(!calls.contains(&Call::Kill(1)));
    status_until(&rig.monitors, "covered row", |s| {
        panel(s, GAMMA).block == v1::MonitorBlock::Covered as i32
    })
    .await;
    // The revert is recorded: no software level is applied any more.
    assert!(!stored_record(&rig.store).get(GAMMA).unwrap().gamma_applied);

    // A level asked for under the cover waits for it.
    let held = set(&rig.monitors, GAMMA, 0.3).await;
    assert_eq!(panel(&held, GAMMA).write, v1::MonitorWrite::Deferred as i32);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(
        rig.shared.launches.load(Ordering::SeqCst),
        1,
        "no helper under a cover"
    );

    let released = rig.shared.start.elapsed();
    drop(hold);
    let after = Call::Set(2, GAMMA.into(), Value::Gamma(0.3));
    until_called(&rig.shared, "level after the cover", &after).await;
    let restarted = rig.shared.when(&Call::Launch(2)).unwrap();
    assert!(
        restarted >= released + SETTLE,
        "restarted {restarted:?} after a release at {released:?}"
    );
    assert_eq!(
        rig.shared.sets_to(GAMMA),
        [(1, Value::Gamma(0.4)), (2, Value::Gamma(0.3))],
        "the person's newer level replaced the stored one"
    );
    let applied = || {
        stored_record(&rig.store)
            .get(GAMMA)
            .is_some_and(|e| e.gamma_applied)
    };
    until("applied mark", applied).await;
}

/// §7.2 and §10: a helper whose main thread stops answering is SIGKILLed
/// within the 1 s interval plus the 2 s deadline. The DDC write in flight
/// counts against the breaker and is not replayed; the gamma revert is
/// recorded, and the restarted helper puts the dim back.
#[tokio::test(start_paused = true)]
async fn helper_hang_killed_and_restore_reported() {
    let disk = disk();
    let store = disk.store.clone();
    let mut record = Record::default();
    record.set(GAMMA, Some(dimmed(1)));
    store.kv_set(record::RESTORE, &record.encode()).unwrap();
    let rig = rig_on(
        disk,
        vec![
            display(GAMMA, 2, false, false, None),
            display(DDC, 3, false, true, None),
        ],
        false,
    );
    // At start the old helper's revert is recorded and the dim goes back
    // once the displays have settled.
    let dim = |generation| Call::Set(generation, GAMMA.into(), Value::Gamma(0.0));
    until_called(&rig.shared, "dim put back", &dim(1)).await;
    assert!(rig.shared.when(&dim(1)).unwrap() >= SETTLE);
    until("applied mark", || {
        stored_record(&rig.store).get(GAMMA).unwrap().gamma_applied
    })
    .await;

    rig.shared.hang_ddc.store(true, Ordering::SeqCst);
    rig.shared.answer_pings.store(false, Ordering::SeqCst);
    set(&rig.monitors, DDC, 0.5).await;
    let write = Call::Set(1, DDC.into(), Value::Ddc(0.5));
    until_called(&rig.shared, "DDC write", &write).await;
    until_called(&rig.shared, "kill", &Call::Kill(1)).await;
    let sent = rig.shared.when(&write).unwrap();
    let killed = rig.shared.when(&Call::Kill(1)).unwrap();
    assert!(
        killed <= sent + helper::ping_deadline(false) + Duration::from_millis(1100),
        "killed {killed:?} for a hang from {sent:?}"
    );
    assert!(
        !rig.shared.calls().contains(&Call::Stop(1)),
        "killed, not stopped"
    );
    rig.shared.answer_pings.store(true, Ordering::SeqCst);

    // The crash path: the write in flight is a breaker failure, and the
    // revert is in the record before anything is written again.
    log_until(&rig.monitors, "failed write", |log| {
        log.iter().any(|e| {
            e.uuid == DDC && e.op == DdcOp::Write && e.result == Some(Err(Failure::Deadline))
        })
    })
    .await;
    assert!(!stored_record(&rig.store).get(GAMMA).unwrap().gamma_applied);
    let status = status_until(&rig.monitors, "failed row", |s| {
        panel(s, DDC).write == v1::MonitorWrite::Failed as i32
    })
    .await;
    assert_eq!(panel(&status, DDC).target, 0.0);

    // The restarted helper puts the dim back and never sees the DDC write.
    until_called(&rig.shared, "dim put back again", &dim(2)).await;
    let restarted = rig.shared.when(&Call::Launch(2)).unwrap();
    assert!(
        restarted >= killed + RESTART_MIN,
        "backoff: {restarted:?} after {killed:?}"
    );
    until("applied mark", || {
        stored_record(&rig.store).get(GAMMA).unwrap().gamma_applied
    })
    .await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(
        rig.shared.sets_to(DDC),
        [(1, Value::Ddc(0.5))],
        "not replayed"
    );
}

/// §7.2: every DDC request musterd sends is logged with both clocks, the
/// display, read or write, what it was for and how it ended.
#[tokio::test(start_paused = true)]
async fn ddc_transaction_log_records_every_request() {
    let rig = rig(vec![display(DDC, 3, false, true, None)]);
    status_until(&rig.monitors, "display", |s| s.panels.len() == 1).await;
    // DDC waits until the displays have been steady for 3 s.
    tokio::time::sleep(SETTLE + Duration::from_secs(1)).await;

    rig.monitors.request(Op::Refresh(DDC.into())).await.unwrap();
    log_until(&rig.monitors, "read", |log| {
        log.len() == 1 && log[0].result.is_some()
    })
    .await;
    set(&rig.monitors, DDC, 0.6).await;
    log_until(&rig.monitors, "write", |log| {
        log.len() == 2 && log[1].result.is_some()
    })
    .await;
    rig.shared.fail_ddc.store(true, Ordering::SeqCst);
    set(&rig.monitors, DDC, 0.7).await;
    log_until(&rig.monitors, "failed write", |log| {
        log.len() == 3 && log[2].result.is_some()
    })
    .await;

    let log = rig.monitors.ddc_log().await;
    let seen: Vec<_> = log
        .iter()
        .map(|e| (e.uuid.as_str(), e.op, e.cause, e.result))
        .collect();
    assert_eq!(
        seen,
        [
            (DDC, DdcOp::Read, DdcCause::Refresh, Some(Ok(()))),
            (DDC, DdcOp::Write, DdcCause::Level, Some(Ok(()))),
            (
                DDC,
                DdcOp::Write,
                DdcCause::Level,
                Some(Err(Failure::NoReply))
            ),
        ]
    );
    assert!(
        log.windows(2)
            .all(|w| w[0].mono_ms <= w[1].mono_ms && w[0].seq < w[1].seq)
    );
    assert!(log.iter().all(|e| e.unix_ms > 0 && e.generation == 1));
    // Each entry is a request the helper received.
    let calls = rig.shared.calls();
    assert!(calls.contains(&Call::Read(1, DDC.into(), Method::Ddc)));
    assert_eq!(
        rig.shared.sets_to(DDC),
        [(1, Value::Ddc(0.6)), (1, Value::Ddc(0.7))]
    );
    let status = status_until(&rig.monitors, "failed row", |s| {
        panel(s, DDC).write == v1::MonitorWrite::Failed as i32
    })
    .await;
    assert!(panel(&status, DDC).read_unix_ms > 0);
}

/// §10: while Flowbar runs with its brightness sync on, the status carries
/// the conflict and no stored level is put back; a person's level still is.
#[tokio::test(start_paused = true)]
async fn flowbar_brightness_sync_shows_conflict() {
    let disk = disk();
    let store = disk.store.clone();
    let mut desired = BTreeMap::new();
    desired.insert(
        GAMMA.to_owned(),
        Saved {
            desired: Some(0.4),
            ..Saved::default()
        },
    );
    store
        .kv_set(record::DESIRED, &encode_saved(&desired))
        .unwrap();
    let rig = rig_on(disk, vec![display(GAMMA, 2, false, false, None)], true);
    status_until(&rig.monitors, "conflict", |s| {
        s.flowbar_brightness_sync && s.panels.len() == 1
    })
    .await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(rig.shared.sets_to(GAMMA), [], "no automatic write");

    set(&rig.monitors, GAMMA, 0.5).await;
    let person = Call::Set(1, GAMMA.into(), Value::Gamma(0.5));
    until_called(&rig.shared, "person's level", &person).await;

    rig.env.flowbar.store(false, Ordering::SeqCst);
    status_until(&rig.monitors, "no conflict", |s| !s.flowbar_brightness_sync).await;
}

/// The record wiring: a committed level is stored when it arrives; at the
/// next start the revert is recorded and only the software level is put
/// back, since DisplayServices levels survive a restart (§7.2).
#[tokio::test(start_paused = true)]
async fn committed_levels_are_stored_and_software_levels_put_back_at_start() {
    let displays = vec![
        display(NATIVE, 1, true, false, Some(0.5)),
        display(GAMMA, 2, false, false, None),
    ];
    let rig = rig_on(disk(), displays.clone(), false);
    status_until(&rig.monitors, "displays", |s| s.panels.len() == 2).await;
    set(&rig.monitors, GAMMA, 0.3).await;
    set(&rig.monitors, NATIVE, 0.7).await;
    until("both levels", || {
        let calls = rig.shared.calls();
        calls.contains(&Call::Set(1, GAMMA.into(), Value::Gamma(0.3)))
            && calls.contains(&Call::Set(1, NATIVE.into(), Value::DisplayServices(0.7)))
    })
    .await;
    until("desired levels", || {
        let desired = stored_desired(&rig.store);
        desired.get(GAMMA).and_then(|s| s.desired) == Some(0.3)
            && desired.get(NATIVE).and_then(|s| s.desired) == Some(0.7)
    })
    .await;
    let record = stored_record(&rig.store);
    assert!(record.get(GAMMA).unwrap().gamma_applied);
    assert!(record.get(NATIVE).is_none());
    let status = rig.monitors.request(Op::Watch(false)).await.unwrap();
    assert_eq!(panel(&status, NATIVE).level, 0.7);
    assert_eq!(
        panel(&status, NATIVE).method,
        v1::MonitorMethod::DisplayServices as i32
    );
    assert_eq!(
        panel(&status, GAMMA).method,
        v1::MonitorMethod::Software as i32
    );
    rig.monitors.shutdown().await;
    assert!(rig.shared.calls().contains(&Call::Stop(1)));

    // musterd starts again on the same store.
    let again = rig_on(rig.disk.clone(), displays, false);
    status_until(&again.monitors, "displays", |s| s.panels.len() == 2).await;
    assert!(
        !stored_record(&again.store)
            .get(GAMMA)
            .unwrap()
            .gamma_applied
    );
    let back = Call::Set(1, GAMMA.into(), Value::Gamma(0.3));
    until_called(&again.shared, "software level put back", &back).await;
    assert!(again.shared.when(&back).unwrap() >= SETTLE);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(
        again.shared.sets_to(NATIVE),
        [],
        "DisplayServices survived the restart"
    );
    assert!(
        stored_record(&again.store)
            .get(GAMMA)
            .unwrap()
            .gamma_applied
    );
}

/// The record wiring: a restore the record still holds finishes once the
/// displays have settled, its DDC write logged and bracketed, and its
/// entry removed.
#[tokio::test(start_paused = true)]
async fn pending_restore_finishes_once_settled() {
    let disk = disk();
    let store = disk.store.clone();
    let mut record = Record::default();
    record.set(
        DDC,
        Some(Entry {
            hardware: Some(Hardware::Ddc { raw: 60, max: 100 }),
            gamma_scale: None,
            gamma_applied: false,
            origin: Origin::DeskDim {
                requester: DeviceId([7; 32]),
                request: 9,
            },
            pending_restore: Some(PendingRestore {
                requester: DeviceId([7; 32]),
                request: 9,
                ddc_only: true,
                at: 1,
            }),
            at: 1,
        }),
    );
    store.kv_set(record::RESTORE, &record.encode()).unwrap();
    let rig = rig_on(disk, vec![display(DDC, 3, false, true, None)], false);
    let restore = Call::Set(1, DDC.into(), Value::DdcRaw(60));
    until_called(&rig.shared, "restore", &restore).await;
    assert!(rig.shared.when(&restore).unwrap() >= SETTLE);
    until("entry removed", || stored_record(&rig.store).is_empty()).await;
    let log = rig.monitors.ddc_log().await;
    assert_eq!(
        log.iter()
            .map(|e| (e.op, e.cause, e.result))
            .collect::<Vec<_>>(),
        [(DdcOp::Write, DdcCause::Restore, Some(Ok(())))]
    );
    let status = status_until(&rig.monitors, "restored row", |s| {
        !panel(s, DDC).dimmed && panel(s, DDC).has_level
    })
    .await;
    assert_eq!(panel(&status, DDC).level, 0.6);
}

/// The quiet wiring: a screen lock from the session signals holds DDC
/// writes, and the unlock lets them go 3 s later.
#[tokio::test(start_paused = true)]
async fn session_lock_holds_ddc_until_settled() {
    let rig = rig(vec![display(DDC, 3, false, true, None)]);
    status_until(&rig.monitors, "display", |s| s.panels.len() == 1).await;
    tokio::time::sleep(SETTLE + Duration::from_secs(1)).await;

    rig.monitors.session(SessionSignal::ScreenLocked);
    let held = set(&rig.monitors, DDC, 0.5).await;
    assert_eq!(panel(&held, DDC).block, v1::MonitorBlock::Locked as i32);
    assert_eq!(panel(&held, DDC).write, v1::MonitorWrite::Deferred as i32);
    assert_eq!(panel(&held, DDC).target, 0.5);
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(rig.shared.sets_to(DDC), [], "no DDC while locked");

    let unlocked = rig.shared.start.elapsed();
    rig.monitors.session(SessionSignal::ScreenUnlocked);
    let write = Call::Set(1, DDC.into(), Value::Ddc(0.5));
    until_called(&rig.shared, "write after the unlock", &write).await;
    assert!(rig.shared.when(&write).unwrap() >= unlocked + SETTLE);

    // A session read at start that is off the console counts as locked.
    rig.monitors.observed(Observed {
        on_console: false,
        login_done: true,
        screen_locked: false,
        screens_asleep: false,
    });
    status_until(&rig.monitors, "locked row", |s| {
        panel(s, DDC).block == v1::MonitorBlock::Locked as i32
    })
    .await;
}

/// §7.2: a crash in the middle of a restore ends it. Nothing more of it is
/// sent, to the dead helper or to the next one, and its record entry stays
/// as it was; the restore is tried again after the retry delay.
#[tokio::test(start_paused = true)]
async fn restore_cut_by_a_crash_is_tried_again() {
    let rig = rig_restoring(restoring(Some(1.0), false));
    let killed = crash_during_the_restores_gamma_step(&rig).await;
    until_called(&rig.shared, "restart", &Call::Launch(2)).await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(
        rig.shared.sets_to(DDC),
        [(1, Value::Gamma(1.0))],
        "the restore stopped with its helper"
    );
    assert_eq!(rig.monitors.ddc_log().await, [], "no DDC request was sent");
    assert_eq!(
        stored_record(&rig.store).get(DDC),
        Some(&restoring(Some(1.0), false)),
        "the record keeps the restore"
    );

    let again = Call::Set(2, DDC.into(), Value::DdcRaw(60));
    until_called(&rig.shared, "the restore tried again", &again).await;
    assert!(
        rig.shared.when(&again).unwrap() >= killed + RETRY,
        "tried again {:?} after a crash at {killed:?}",
        rig.shared.when(&again)
    );
    assert_eq!(
        rig.shared.sets_to(DDC),
        [
            (1, Value::Gamma(1.0)),
            (2, Value::Gamma(1.0)),
            (2, Value::DdcRaw(60))
        ]
    );
    until("entry removed", || stored_record(&rig.store).is_empty()).await;
    let log = rig.monitors.ddc_log().await;
    assert_eq!(
        log.iter()
            .map(|e| (e.generation, e.op, e.cause, e.result))
            .collect::<Vec<_>>(),
        [(2, DdcOp::Write, DdcCause::Restore, Some(Ok(())))]
    );
}

/// §7.2: a restore cut by a crash leaves the display's DDC channel free, so
/// a person's level on the new helper is written, and it replaces the
/// restore.
#[tokio::test(start_paused = true)]
async fn persons_level_after_a_restore_cut_by_a_crash_is_written() {
    let rig = rig_restoring(restoring(Some(1.0), false));
    crash_during_the_restores_gamma_step(&rig).await;
    until_called(&rig.shared, "list on the new helper", &Call::List(2)).await;

    set(&rig.monitors, DDC, 0.3).await;
    let person = Call::Set(2, DDC.into(), Value::Ddc(0.3));
    until_called(&rig.shared, "the person's level", &person).await;
    let entry = *stored_record(&rig.store).get(DDC).unwrap();
    assert_eq!(entry.origin, Origin::Slider);
    assert!(entry.pending_restore.is_none());
    tokio::time::sleep(RETRY * 3).await;
    assert_eq!(
        rig.shared.sets_to(DDC),
        [(1, Value::Gamma(1.0)), (2, Value::Ddc(0.3))],
        "the person's level stays"
    );
}

/// §7.5 and §7.8: a person's level that arrives while a restore of the same
/// display is being finished replaces it. The restore's DDC write then
/// fails to verify, yet the restore commits nothing over the person's level
/// and is not tried again.
#[tokio::test(start_paused = true)]
async fn persons_commit_during_a_restore_replaces_it() {
    let rig = rig_restoring(restoring(None, true));
    rig.shared.hold(Method::Ddc);
    rig.shared.fail_ddc.store(true, Ordering::SeqCst);
    let restore = Call::Set(1, DDC.into(), Value::DdcRaw(60));
    until_called(&rig.shared, "the restore's DDC write", &restore).await;

    set(&rig.monitors, DDC, 0.3).await;
    let entry = *stored_record(&rig.store).get(DDC).unwrap();
    assert_eq!(entry.origin, Origin::Slider);
    assert!(entry.pending_restore.is_none());

    rig.shared.let_go(Method::Ddc);
    log_until(&rig.monitors, "the restore's write failed", |log| {
        log.first().is_some_and(|e| {
            e.cause == DdcCause::Restore && e.result == Some(Err(Failure::NoReply))
        })
    })
    .await;
    rig.shared.fail_ddc.store(false, Ordering::SeqCst);
    // The failure backs the breaker off; then the person's level goes.
    let person = Call::Set(1, DDC.into(), Value::Ddc(0.3));
    until_called(&rig.shared, "the person's level", &person).await;
    tokio::time::sleep(RETRY * 3).await;
    assert_eq!(
        rig.shared.sets_to(DDC),
        [(1, Value::DdcRaw(60)), (1, Value::Ddc(0.3))],
        "no restore write after the person's level"
    );
    let entry = *stored_record(&rig.store).get(DDC).unwrap();
    assert_eq!(entry.origin, Origin::Slider);
    assert!(entry.pending_restore.is_none());
}

/// §7.3: a restore's DDC step is checked against the quiet rules when it
/// would go, not when the restore started. A lock that comes during the
/// gamma step holds the DDC write until the displays have settled after
/// the unlock; the gamma part is kept in the record meanwhile.
#[tokio::test(start_paused = true)]
async fn restore_ddc_step_waits_for_a_lock_that_came_mid_run() {
    let rig = rig_restoring(restoring(Some(1.0), false));
    rig.shared.hold(Method::Gamma);
    let gamma = Call::Set(1, DDC.into(), Value::Gamma(1.0));
    until_called(&rig.shared, "the restore's gamma write", &gamma).await;
    rig.monitors.session(SessionSignal::ScreenLocked);
    status_until(&rig.monitors, "locked row", |s| {
        panel(s, DDC).block == v1::MonitorBlock::Locked as i32
    })
    .await;
    rig.shared.let_go(Method::Gamma);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(
        rig.shared.sets_to(DDC),
        [(1, Value::Gamma(1.0))],
        "no DDC while locked"
    );
    assert_eq!(rig.monitors.ddc_log().await, []);
    let entry = *stored_record(&rig.store).get(DDC).unwrap();
    assert_eq!(entry.gamma_scale, None, "the software part is back");
    assert!(entry.pending_restore.is_some(), "the DDC part waits");

    let unlocked = rig.shared.start.elapsed();
    rig.monitors.session(SessionSignal::ScreenUnlocked);
    let restore = Call::Set(1, DDC.into(), Value::DdcRaw(60));
    until_called(&rig.shared, "the restore's DDC write", &restore).await;
    assert!(rig.shared.when(&restore).unwrap() >= unlocked + SETTLE);
    until("entry removed", || stored_record(&rig.store).is_empty()).await;
}

/// §10: while Flowbar syncs brightness a dim that a revert took away is not
/// put back, but it stays in the record, so the row still says dimmed, and
/// it goes back once the sync stops.
#[tokio::test(start_paused = true)]
async fn flowbar_sync_holds_a_dim_until_it_ends() {
    let disk = disk();
    let mut record = Record::default();
    record.set(GAMMA, Some(dimmed(1)));
    disk.store
        .kv_set(record::RESTORE, &record.encode())
        .unwrap();
    let rig = rig_on(disk, vec![display(GAMMA, 2, false, false, None)], true);
    status_until(&rig.monitors, "conflict", |s| {
        s.flowbar_brightness_sync && s.panels.len() == 1
    })
    .await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(rig.shared.sets_to(GAMMA), [], "no dim while Flowbar syncs");
    let status = rig.monitors.request(Op::Watch(false)).await.unwrap();
    assert!(panel(&status, GAMMA).dimmed);

    rig.env.flowbar.store(false, Ordering::SeqCst);
    let dim = Call::Set(1, GAMMA.into(), Value::Gamma(0.0));
    until_called(&rig.shared, "dim put back", &dim).await;
    until("applied mark", || {
        stored_record(&rig.store).get(GAMMA).unwrap().gamma_applied
    })
    .await;
}

// ---- disconnect and reconnect (ADR 0434)

const SECOND: &str = "0A000000-0000-4000-8000-00000000000B";
const GONE: &str = "0F000000-0000-4000-8000-0000000000F1";

fn stored_disconnected(store: &Store) -> Vec<Disconnected> {
    disconnect::decode(
        &store
            .kv_get(record::DISCONNECTED)
            .unwrap()
            .unwrap_or_default(),
    )
}

fn uuids(panels: &[v1::MonitorPanel]) -> Vec<&str> {
    panels.iter().map(|panel| panel.uuid.as_str()).collect()
}

fn listed(uuid: &str, last_id: u32, seen_gone: bool) -> Disconnected {
    Disconnected {
        seen_gone,
        ..Disconnected::new(uuid, last_id, "Test display", false)
    }
}

fn disconnecting(uuid: &str, last_id: u32, gone: &[&str]) -> Configuration {
    Configuration {
        uuid: uuid.into(),
        enabled: false,
        last_id,
        gone: gone.iter().map(|uuid| (*uuid).to_owned()).collect(),
        recover: false,
    }
}

/// Flowbar's DisplayDisconnect test 7 (`theDisconnectedListSurvivesARelaunch`),
/// keyed by UUID (§7.1): a remembered display survives a restart, the live
/// display that now has its last ID is not taken for it, and Forget drops
/// it from the list and the store without any display call.
#[tokio::test(start_paused = true)]
async fn disconnected_list_persists_by_uuid() {
    let disk = disk();
    let gone = Disconnected::new(GONE, 2, "Gone", false);
    disk.store
        .kv_set(
            record::DISCONNECTED,
            &disconnect::encode(std::slice::from_ref(&gone)),
        )
        .unwrap();
    let displays = vec![display(GAMMA, 2, false, false, None)];
    let rig = rig_on(disk, displays.clone(), false);
    let status = status_until(&rig.monitors, "display", |s| s.panels.len() == 1).await;
    assert_eq!(uuids(&status.disconnected), [GONE]);
    assert_eq!(status.disconnected[0].name, "Gone");
    assert_eq!(
        uuids(&status.panels),
        [GAMMA],
        "the display that has its last ID now is not taken for it"
    );
    // Not active, so seen gone, and kept.
    let seen = Disconnected {
        seen_gone: true,
        ..gone.clone()
    };
    until("seen gone", || {
        stored_disconnected(&rig.store) == [seen.clone()]
    })
    .await;

    // musterd starts again on the same store.
    rig.monitors.shutdown().await;
    let again = rig_on(rig.disk.clone(), displays, false);
    let status = status_until(&again.monitors, "display", |s| s.panels.len() == 1).await;
    assert_eq!(uuids(&status.disconnected), [GONE]);

    let status = again
        .monitors
        .request(Op::Forget(GONE.into()))
        .await
        .unwrap();
    assert!(status.disconnected.is_empty());
    assert!(stored_disconnected(&again.store).is_empty());
    let twice = again.monitors.request(Op::Forget(GONE.into())).await;
    assert!(matches!(twice, Err(Error::NotFound(_))), "{twice:?}");
    assert_eq!(rig.shared.configurations(), []);
    assert_eq!(again.shared.configurations(), []);
}

/// Flowbar's DisplayDisconnect tests 2 and 3 in musterd: the last active
/// display is refused before the helper is asked, and nothing is recorded;
/// an online display that is not active does not count as staying.
#[tokio::test(start_paused = true)]
async fn disconnect_refused_for_the_last_active_display() {
    let mut inactive = display(SECOND, 3, false, false, None);
    inactive.active = false;
    let rig = rig(vec![display(GAMMA, 2, false, false, None), inactive]);
    let status = status_until(&rig.monitors, "displays", |s| s.panels.len() == 2).await;
    assert_eq!(
        panel(&status, GAMMA).disconnect,
        v1::MonitorDisconnect::LastDisplay as i32
    );
    // Not active itself: removing it leaves whatever is.
    assert_eq!(
        panel(&status, SECOND).disconnect,
        v1::MonitorDisconnect::Allowed as i32
    );
    let refused = rig.monitors.request(Op::Disconnect(GAMMA.into())).await;
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
    assert_eq!(rig.shared.configurations(), []);
    assert!(stored_disconnected(&rig.store).is_empty());

    let unknown = rig.monitors.request(Op::Disconnect(NATIVE.into())).await;
    assert!(matches!(unknown, Err(Error::NotFound(_))), "{unknown:?}");
    let not_listed = rig.monitors.request(Op::Connect(GAMMA.into())).await;
    assert!(
        matches!(not_listed, Err(Error::NotFound(_))),
        "{not_listed:?}"
    );
    assert_eq!(rig.shared.configurations(), []);
}

/// §7.6 end to end: a disconnect is recorded before the helper is asked;
/// while the configuration holds the helper's main thread the ping allows
/// 10 s; the display is then listed as disconnected and not as a panel; the
/// next disconnect counts it as gone; a reconnect by its last ID brings it
/// back.
#[tokio::test(start_paused = true)]
async fn disconnect_and_reconnect_round_trip() {
    let rig = rig(vec![
        display(GAMMA, 2, false, false, None),
        display(SECOND, 3, false, false, None),
        display(DDC, 4, false, true, None),
    ]);
    status_until(&rig.monitors, "displays", |s| s.panels.len() == 3).await;

    rig.shared.configure_held.send_replace(true);
    let monitors = rig.monitors.clone();
    let asked = tokio::spawn(async move { monitors.request(Op::Disconnect(SECOND.into())).await });
    until("configuration sent", || {
        rig.shared.configurations().len() == 1
    })
    .await;
    assert_eq!(
        stored_disconnected(&rig.store),
        [listed(SECOND, 3, false)],
        "recorded before the helper was asked"
    );
    // The main thread answers no ping for 6 s.
    tokio::time::sleep(Duration::from_secs(6)).await;
    rig.shared.configure_held.send_replace(false);
    let status = asked.await.unwrap().unwrap();
    assert!(
        !rig.shared.calls().contains(&Call::Kill(1)),
        "a configuration gets {CONFIGURATION_PING_DEADLINE:?}, not 2 s"
    );
    assert_eq!(rig.shared.configurations(), [disconnecting(SECOND, 3, &[])]);
    assert_eq!(uuids(&status.panels), [GAMMA, DDC]);
    assert_eq!(uuids(&status.disconnected), [SECOND]);
    assert_eq!(status.disconnected[0].name, "Test display");

    // The second disconnect counts the first display as gone, and leaves
    // one display, which cannot go.
    let status = rig
        .monitors
        .request(Op::Disconnect(DDC.into()))
        .await
        .unwrap();
    assert_eq!(
        rig.shared.configurations()[1],
        disconnecting(DDC, 4, &[SECOND])
    );
    assert_eq!(uuids(&status.panels), [GAMMA]);
    assert_eq!(
        panel(&status, GAMMA).disconnect,
        v1::MonitorDisconnect::LastDisplay as i32
    );
    let refused = rig.monitors.request(Op::Disconnect(GAMMA.into())).await;
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
    assert_eq!(rig.shared.configurations().len(), 2);

    let status = rig
        .monitors
        .request(Op::Connect(SECOND.into()))
        .await
        .unwrap();
    assert_eq!(
        rig.shared.configurations()[2],
        Configuration {
            uuid: SECOND.into(),
            enabled: true,
            last_id: 3,
            gone: Vec::new(),
            recover: false,
        }
    );
    assert_eq!(uuids(&status.disconnected), [DDC]);
    assert_eq!(uuids(&status.panels), [GAMMA, SECOND]);
    assert_eq!(stored_disconnected(&rig.store), [listed(DDC, 4, true)]);
    assert!(
        !rig.shared
            .calls()
            .iter()
            .any(|call| matches!(call, Call::Kill(_)))
    );
}

/// The helper's guard reads the active list again just before the call and
/// can refuse what musterd's check allowed (another display went inactive
/// in between). The display is then not left listed as disconnected.
#[tokio::test(start_paused = true)]
async fn the_helpers_refusal_undoes_the_record() {
    let rig = rig(vec![
        display(GAMMA, 2, false, false, None),
        display(SECOND, 3, false, false, None),
    ]);
    status_until(&rig.monitors, "displays", |s| s.panels.len() == 2).await;
    *rig.shared.configure_answer.lock().unwrap() = Some(Body::Refused(Refusal::LastDisplay));
    let refused = rig.monitors.request(Op::Disconnect(SECOND.into())).await;
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
    assert_eq!(rig.shared.configurations(), [disconnecting(SECOND, 3, &[])]);
    assert!(stored_disconnected(&rig.store).is_empty());
    let status = rig.monitors.request(Op::Watch(false)).await.unwrap();
    assert_eq!(uuids(&status.panels), [GAMMA, SECOND]);
    assert!(status.disconnected.is_empty());
}

/// A configuration that holds the helper's main thread past 10 s gets it
/// killed, as a hang does, but not at the 2 s deadline. Whether the display
/// went is unknown, so it stays listed as disconnected and can be
/// reconnected or forgotten; once forgotten it is a panel again.
#[tokio::test(start_paused = true)]
async fn a_configuration_past_its_deadline_keeps_the_display_listed() {
    let rig = rig(vec![
        display(GAMMA, 2, false, false, None),
        display(SECOND, 3, false, false, None),
    ]);
    status_until(&rig.monitors, "displays", |s| s.panels.len() == 2).await;
    rig.shared.configure_held.send_replace(true);
    let unknown = rig.monitors.request(Op::Disconnect(SECOND.into())).await;
    assert!(
        matches!(unknown, Err(Error::UnknownOutcome(_))),
        "{unknown:?}"
    );
    let sent = rig
        .shared
        .when(&Call::Configure(1, disconnecting(SECOND, 3, &[])))
        .unwrap();
    let killed = rig.shared.when(&Call::Kill(1)).unwrap();
    assert!(
        killed >= sent + CONFIGURATION_PING_DEADLINE - Duration::from_secs(1)
            && killed <= sent + CONFIGURATION_PING_DEADLINE + Duration::from_secs(4),
        "killed {killed:?} for a configuration sent at {sent:?}"
    );
    rig.shared.configure_held.send_replace(false);
    assert_eq!(stored_disconnected(&rig.store), [listed(SECOND, 3, false)]);

    // The restarted helper lists it, still active; it stays listed as
    // disconnected and is not a panel.
    until_called(&rig.shared, "restart", &Call::List(2)).await;
    let status = status_until(&rig.monitors, "listed", |s| s.disconnected.len() == 1).await;
    assert_eq!(uuids(&status.panels), [GAMMA]);
    let busy = rig.monitors.request(Op::Disconnect(SECOND.into())).await;
    assert!(matches!(busy, Err(Error::Conflict(_))), "{busy:?}");

    let status = rig
        .monitors
        .request(Op::Forget(SECOND.into()))
        .await
        .unwrap();
    assert!(status.disconnected.is_empty());
    assert_eq!(uuids(&status.panels), [GAMMA, SECOND]);
    assert!(stored_disconnected(&rig.store).is_empty());
}

/// A failed reconnect answers with the error (app-core's "Couldn't
/// reconnect") and keeps the display listed for Try Again or Forget.
#[tokio::test(start_paused = true)]
async fn a_failed_reconnect_keeps_the_display_listed() {
    let disk = disk();
    disk.store
        .kv_set(
            record::DISCONNECTED,
            &disconnect::encode(&[listed(SECOND, 3, true)]),
        )
        .unwrap();
    let rig = rig_on(disk, vec![display(GAMMA, 2, false, false, None)], false);
    status_until(&rig.monitors, "display", |s| {
        s.panels.len() == 1 && s.disconnected.len() == 1
    })
    .await;
    *rig.shared.configure_answer.lock().unwrap() = Some(Body::NotConfigured {
        step: ConfigurationStep::Enable,
        error: 1001,
    });
    let failed = rig.monitors.request(Op::Connect(SECOND.into())).await;
    assert!(matches!(failed, Err(Error::Unavailable(_))), "{failed:?}");
    assert_eq!(
        rig.shared.configurations(),
        [Configuration {
            uuid: SECOND.into(),
            enabled: true,
            last_id: 3,
            gone: Vec::new(),
            recover: false,
        }]
    );
    assert_eq!(stored_disconnected(&rig.store), [listed(SECOND, 3, true)]);
    let status = rig.monitors.request(Op::Watch(false)).await.unwrap();
    assert_eq!(uuids(&status.disconnected), [SECOND]);
}

/// Without the display configuration call nothing offers to disconnect, and
/// a request is refused before the helper is asked.
#[tokio::test(start_paused = true)]
async fn no_configuration_call_means_no_disconnect() {
    let rig = rig(vec![
        display(GAMMA, 2, false, false, None),
        display(SECOND, 3, false, false, None),
    ]);
    rig.shared.configuration.store(false, Ordering::SeqCst);
    let status = status_until(&rig.monitors, "displays", |s| s.panels.len() == 2).await;
    assert!(
        status
            .panels
            .iter()
            .all(|panel| panel.disconnect == v1::MonitorDisconnect::Unavailable as i32)
    );
    let refused = rig.monitors.request(Op::Disconnect(SECOND.into())).await;
    assert!(matches!(refused, Err(Error::Unavailable(_))), "{refused:?}");
    assert_eq!(rig.shared.configurations(), []);
    assert!(stored_disconnected(&rig.store).is_empty());
}

/// Asks for a disconnect of `uuid` in a task of its own.
fn ask_disconnect(
    monitors: &Monitors,
    uuid: &'static str,
) -> tokio::task::JoinHandle<Result<v1::MonitorsStatus, Error>> {
    let monitors = monitors.clone();
    tokio::spawn(async move { monitors.request(Op::Disconnect(uuid.into())).await })
}

/// ADR 0223: no display configuration is sent while a cover is up, since a
/// display change would count against it.
#[tokio::test(start_paused = true)]
async fn no_configuration_under_a_cover() {
    let rig = rig(vec![
        display(GAMMA, 2, false, false, None),
        display(SECOND, 3, false, false, None),
    ]);
    status_until(&rig.monitors, "displays", |s| s.panels.len() == 2).await;
    let hold = rig.monitors.raise(Cover::Privacy).await;
    let refused = rig.monitors.request(Op::Disconnect(SECOND.into())).await;
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
    drop(hold);
    tokio::time::sleep(SETTLE + Duration::from_secs(2)).await;
    assert_eq!(rig.shared.configurations(), []);
    assert!(stored_disconnected(&rig.store).is_empty());
}

/// Disconnects asked for together run one at a time, each checked when its
/// turn comes. The second names the first as gone while the system still
/// lists it active, so the helper's guard cannot count it as staying; a
/// third that would leave no display is refused by musterd with no call.
/// Forget is Busy for a display whose configuration runs or waits.
#[tokio::test(start_paused = true)]
async fn queued_disconnects_count_the_ones_before_as_gone() {
    let rig = rig(vec![
        display(GAMMA, 2, false, false, None),
        display(SECOND, 3, false, false, None),
        display(DDC, 4, false, true, None),
    ]);
    status_until(&rig.monitors, "displays", |s| s.panels.len() == 3).await;
    rig.shared.configure_held.send_replace(true);
    let first = ask_disconnect(&rig.monitors, SECOND);
    until("first configuration", || {
        rig.shared.configurations().len() == 1
    })
    .await;
    let second = ask_disconnect(&rig.monitors, DDC);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let third = ask_disconnect(&rig.monitors, GAMMA);
    tokio::time::sleep(Duration::from_millis(100)).await;
    for uuid in [SECOND, DDC] {
        let busy = rig.monitors.request(Op::Forget(uuid.into())).await;
        assert!(matches!(busy, Err(Error::Busy(_))), "{uuid}: {busy:?}");
    }
    assert_eq!(rig.shared.configurations().len(), 1, "one at a time");

    // The first lands late: the system still lists its display active.
    *rig.shared.configure_answer.lock().unwrap() = Some(Body::Configured { display: 3 });
    rig.shared.configure_held.send_replace(false);
    first.await.unwrap().unwrap();
    second.await.unwrap().unwrap();
    let third = third.await.unwrap();
    assert!(matches!(third, Err(Error::Conflict(_))), "{third:?}");
    assert_eq!(
        rig.shared.configurations(),
        [
            disconnecting(SECOND, 3, &[]),
            disconnecting(DDC, 4, &[SECOND])
        ]
    );
    let still_active = rig
        .shared
        .displays
        .lock()
        .unwrap()
        .iter()
        .any(|d| d.uuid == SECOND && d.active);
    assert!(still_active, "the fake never took the first display away");
    let status = rig.monitors.request(Op::Watch(false)).await.unwrap();
    assert_eq!(uuids(&status.panels), [GAMMA]);
    assert_eq!(uuids(&status.disconnected), [SECOND, DDC]);
    assert_eq!(
        stored_disconnected(&rig.store),
        [listed(SECOND, 3, false), listed(DDC, 4, true)]
    );
}

/// Helper loss: the configuration in flight ends with its call
/// (`UnknownOutcome`, its display kept listed); one still waiting is never
/// sent, not to the restarted helper either, and fails `Unavailable`.
#[tokio::test(start_paused = true)]
async fn a_lost_helper_fails_the_configurations_waiting() {
    let rig = rig(vec![
        display(GAMMA, 2, false, false, None),
        display(SECOND, 3, false, false, None),
        display(DDC, 4, false, true, None),
    ]);
    status_until(&rig.monitors, "displays", |s| s.panels.len() == 3).await;
    rig.shared.configure_held.send_replace(true);
    let first = ask_disconnect(&rig.monitors, SECOND);
    until("first configuration", || {
        rig.shared.configurations().len() == 1
    })
    .await;
    let second = ask_disconnect(&rig.monitors, DDC);
    let first = first.await.unwrap();
    assert!(matches!(first, Err(Error::UnknownOutcome(_))), "{first:?}");
    let second = second.await.unwrap();
    assert!(matches!(second, Err(Error::Unavailable(_))), "{second:?}");
    assert!(rig.shared.calls().contains(&Call::Kill(1)));
    rig.shared.configure_held.send_replace(false);

    until_called(&rig.shared, "restart", &Call::List(2)).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(rig.shared.configurations(), [disconnecting(SECOND, 3, &[])]);
    assert_eq!(stored_disconnected(&rig.store), [listed(SECOND, 3, false)]);
    let status = rig.monitors.request(Op::Watch(false)).await.unwrap();
    assert_eq!(uuids(&status.panels), [GAMMA, DDC]);
    assert_eq!(uuids(&status.disconnected), [SECOND]);
}

/// A failure at the completion step may have left the display away: the
/// answer is `UnknownOutcome`, and the display stays listed as
/// disconnected, also once the next list shows it still active.
#[tokio::test(start_paused = true)]
async fn a_completion_failure_keeps_the_display_listed() {
    let rig = rig(vec![
        display(GAMMA, 2, false, false, None),
        display(SECOND, 3, false, false, None),
    ]);
    status_until(&rig.monitors, "displays", |s| s.panels.len() == 2).await;
    *rig.shared.configure_answer.lock().unwrap() = Some(Body::NotConfigured {
        step: ConfigurationStep::Complete,
        error: 1000,
    });
    let unknown = rig.monitors.request(Op::Disconnect(SECOND.into())).await;
    assert!(
        matches!(unknown, Err(Error::UnknownOutcome(_))),
        "{unknown:?}"
    );
    assert_eq!(stored_disconnected(&rig.store), [listed(SECOND, 3, false)]);
    let status = rig.monitors.request(Op::List(true)).await.unwrap();
    assert_eq!(uuids(&status.panels), [GAMMA]);
    assert_eq!(uuids(&status.disconnected), [SECOND]);
    assert_eq!(stored_disconnected(&rig.store), [listed(SECOND, 3, false)]);
}

/// A reconnect the helper answers as made does not drop the display by
/// itself: the call succeeding does not prove the display came back. While
/// no list shows it active it stays listed, for Try Again or Forget; the
/// first list that shows it active drops it.
#[tokio::test(start_paused = true)]
async fn a_reconnect_stays_listed_until_a_list_shows_the_display() {
    let disk = disk();
    disk.store
        .kv_set(
            record::DISCONNECTED,
            &disconnect::encode(&[listed(SECOND, 3, true)]),
        )
        .unwrap();
    let rig = rig_on(disk, vec![display(GAMMA, 2, false, false, None)], false);
    status_until(&rig.monitors, "display", |s| {
        s.panels.len() == 1 && s.disconnected.len() == 1
    })
    .await;
    *rig.shared.configure_answer.lock().unwrap() = Some(Body::Configured { display: 3 });
    let status = rig
        .monitors
        .request(Op::Connect(SECOND.into()))
        .await
        .unwrap();
    assert_eq!(rig.shared.configurations().len(), 1);
    assert_eq!(uuids(&status.disconnected), [SECOND], "not back yet");
    assert_eq!(stored_disconnected(&rig.store), [listed(SECOND, 3, true)]);

    rig.shared
        .displays
        .lock()
        .unwrap()
        .push(display(SECOND, 3, false, false, None));
    let status = rig.monitors.request(Op::List(true)).await.unwrap();
    assert!(status.disconnected.is_empty());
    assert_eq!(uuids(&status.panels), [GAMMA, SECOND]);
    assert!(stored_disconnected(&rig.store).is_empty());
}

/// However many displays are remembered (here more than the helper takes
/// in one request), a disconnect names as gone only the remembered
/// displays the latest list showed, so it still goes through.
#[tokio::test(start_paused = true)]
async fn many_remembered_displays_do_not_block_a_disconnect() {
    let disk = disk();
    let mut remembered: Vec<Disconnected> = (0..40u32)
        .map(|i| listed(&format!("0E000000-0000-4000-8000-{i:012X}"), 100 + i, true))
        .collect();
    remembered.push(listed(DDC, 4, false));
    assert!(remembered.len() > MAX_DISPLAYS);
    disk.store
        .kv_set(record::DISCONNECTED, &disconnect::encode(&remembered))
        .unwrap();
    // A disconnected display can stay online while it is not active.
    let mut away = display(DDC, 4, false, true, None);
    away.active = false;
    let rig = rig_on(
        disk,
        vec![
            display(GAMMA, 2, false, false, None),
            display(SECOND, 3, false, false, None),
            away,
        ],
        false,
    );
    status_until(&rig.monitors, "displays", |s| {
        s.panels.len() == 2 && s.disconnected.len() == 41
    })
    .await;
    let status = rig
        .monitors
        .request(Op::Disconnect(SECOND.into()))
        .await
        .unwrap();
    assert_eq!(
        rig.shared.configurations(),
        [disconnecting(SECOND, 3, &[DDC])]
    );
    assert_eq!(uuids(&status.panels), [GAMMA]);
    assert_eq!(status.disconnected.len(), 42);
}

/// §7.3: a display configuration Muster asks for pauses DDC as a
/// Muster-issued lock does. It waits for a DDC write already sent, no DDC
/// request goes out while it waits or runs, and DDC resumes only 3 s after
/// it ends.
#[tokio::test(start_paused = true)]
async fn a_configuration_pauses_ddc_until_it_settles() {
    let rig = rig(vec![
        display(GAMMA, 2, false, false, None),
        display(DDC, 4, false, true, None),
    ]);
    status_until(&rig.monitors, "displays", |s| s.panels.len() == 2).await;
    tokio::time::sleep(SETTLE + Duration::from_secs(1)).await;

    // A DDC write the helper has not answered yet.
    rig.shared.hold(Method::Ddc);
    set(&rig.monitors, DDC, 0.6).await;
    let first = Call::Set(1, DDC.into(), Value::Ddc(0.6));
    until_called(&rig.shared, "DDC write", &first).await;
    rig.shared.configure_held.send_replace(true);
    let asked = ask_disconnect(&rig.monitors, GAMMA);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        rig.shared.configurations(),
        [],
        "not while a DDC write is unanswered"
    );
    let answered = rig.shared.start.elapsed();
    rig.shared.let_go(Method::Ddc);
    let configure = Call::Configure(1, disconnecting(GAMMA, 2, &[]));
    until_called(&rig.shared, "configuration", &configure).await;
    assert!(rig.shared.when(&configure).unwrap() >= answered);

    // A level asked for while the configuration runs waits.
    let status = set(&rig.monitors, DDC, 0.3).await;
    assert_eq!(panel(&status, DDC).write, v1::MonitorWrite::Deferred as i32);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(rig.shared.sets_to(DDC), [(1, Value::Ddc(0.6))]);

    let ended = rig.shared.start.elapsed();
    rig.shared.configure_held.send_replace(false);
    asked.await.unwrap().unwrap();
    let second = Call::Set(1, DDC.into(), Value::Ddc(0.3));
    until_called(&rig.shared, "DDC write after the settle", &second).await;
    assert!(
        rig.shared.when(&second).unwrap() >= ended + SETTLE,
        "DDC resumed at {:?} after a configuration that ended at {ended:?}",
        rig.shared.when(&second)
    );
    assert!(!rig.shared.calls().contains(&Call::Kill(1)));
}

// ---- ADR 0448: reconnecting a display when none is left active

/// The built-in display (ID 1) and an external one (ID 2).
fn built_in_and_external() -> Vec<Display> {
    vec![
        display(NATIVE, 1, true, false, Some(0.5)),
        display(GAMMA, 2, false, false, None),
    ]
}

/// The built-in display, disconnected and listed inactive.
fn built_in_disconnected() -> Vec<Display> {
    let mut built_in = display(NATIVE, 1, true, false, Some(0.5));
    built_in.active = false;
    vec![built_in]
}

/// The session as the signals read it at start: on the console, logged in
/// and unlocked.
fn at_the_console(screens_asleep: bool) -> Observed {
    Observed {
        on_console: true,
        login_done: true,
        screen_locked: false,
        screens_asleep,
    }
}

/// The built-in display disconnected, then the external one unplugged:
/// nothing is left to draw on.
async fn stranded(rig: &Rig) {
    status_until(&rig.monitors, "displays", |s| s.panels.len() == 2).await;
    rig.monitors
        .request(Op::Disconnect(NATIVE.into()))
        .await
        .unwrap();
    rig.shared
        .displays
        .lock()
        .unwrap()
        .retain(|display| display.uuid != GAMMA);
    let status = rig.monitors.request(Op::List(true)).await.unwrap();
    assert!(status.panels.is_empty(), "{status:?}");
    assert_eq!(uuids(&status.disconnected), [NATIVE]);
}

/// The reconnect a recovery asks the helper for.
fn recovering(uuid: &str, last_id: u32) -> Configuration {
    Configuration {
        uuid: uuid.into(),
        enabled: true,
        last_id,
        gone: Vec::new(),
        recover: true,
    }
}

fn recoveries(shared: &Shared) -> Vec<Configuration> {
    shared
        .configurations()
        .into_iter()
        .filter(|configuration| configuration.recover)
        .collect()
}

/// When each recovery's reconnect reached the helper.
fn recovery_times(shared: &Shared) -> Vec<Duration> {
    shared
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter_map(|(at, call)| match call {
            Call::Configure(_, configuration) if configuration.recover => Some(*at),
            _ => None,
        })
        .collect()
}

fn built_in_back(status: &v1::MonitorsStatus) -> bool {
    status.disconnected.is_empty() && uuids(&status.panels) == [NATIVE]
}

fn recovery_count(store: &Store) -> u8 {
    stored_disconnected(store)
        .first()
        .map_or(0, |entry| entry.recoveries)
}

/// ADR 0448: with the built-in display disconnected, unplugging the last
/// external display leaves nothing to draw on. Nothing happens while nobody
/// is at the Mac; 30 s after the first touch musterd reconnects the built-in
/// display by itself, and once a list shows it active it is a panel again
/// and nothing is left counted. The session reads the screens asleep (the
/// disconnected display counts), which holds back neither the recovery nor
/// anything it needs.
#[tokio::test(start_paused = true)]
async fn recovers_the_built_in_display_when_the_last_external_one_goes() {
    let rig = rig(built_in_and_external());
    stranded(&rig).await;
    rig.monitors.observed(at_the_console(true));
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(recoveries(&rig.shared), [], "nobody at the Mac");

    let touched = rig.shared.start.elapsed();
    rig.env.typing.store(true, Ordering::SeqCst);
    let status = status_until(&rig.monitors, "built-in display back", built_in_back).await;
    assert_eq!(panel(&status, NATIVE).name, "Test display");
    assert_eq!(recoveries(&rig.shared), [recovering(NATIVE, 1)]);
    let made = recovery_times(&rig.shared)[0];
    assert!(
        made >= touched + GRACE && made <= touched + GRACE + Duration::from_secs(10),
        "reconnected at {made:?} after a first touch at {touched:?}"
    );
    assert!(stored_disconnected(&rig.store).is_empty());
    let text = rig.monitors.recovery_text().await;
    assert!(
        text.contains("recovery 1: reconnecting the built-in display")
            && text.contains("is active again; done"),
        "{text}"
    );
    assert!(
        !rig.shared
            .calls()
            .iter()
            .any(|call| matches!(call, Call::Kill(_)))
    );
}

/// ADR 0448: nothing is reconnected while a display is active, or while a
/// display this Mac did not disconnect is listed asleep: it wakes by
/// itself. Once it is unplugged, input from after that counts.
#[tokio::test(start_paused = true)]
async fn no_recovery_while_a_display_is_active_or_asleep() {
    let rig = rig(built_in_and_external());
    status_until(&rig.monitors, "displays", |s| s.panels.len() == 2).await;
    rig.monitors
        .request(Op::Disconnect(NATIVE.into()))
        .await
        .unwrap();
    rig.monitors.observed(at_the_console(false));
    rig.env.typing.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(
        recoveries(&rig.shared),
        [],
        "the external display is active"
    );

    {
        let mut displays = rig.shared.displays.lock().unwrap();
        let external = displays.iter_mut().find(|d| d.uuid == GAMMA).unwrap();
        external.active = false;
        external.asleep = true;
    }
    rig.monitors.request(Op::List(true)).await.unwrap();
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(
        recoveries(&rig.shared),
        [],
        "the external display is asleep"
    );

    rig.shared
        .displays
        .lock()
        .unwrap()
        .retain(|display| display.uuid != GAMMA);
    let unplugged = rig.shared.start.elapsed();
    rig.monitors.request(Op::List(true)).await.unwrap();
    status_until(&rig.monitors, "built-in display back", built_in_back).await;
    assert!(recovery_times(&rig.shared)[0] >= unplugged + GRACE);
}

/// ADR 0448: with nobody at the Mac nothing is reconnected, however long,
/// and a musterd that starts while no display is active counts no input
/// from before it either. The first touch after the start does.
#[tokio::test(start_paused = true)]
async fn recovery_needs_someone_at_the_mac_also_after_a_restart() {
    let rig = rig(built_in_and_external());
    stranded(&rig).await;
    rig.monitors.observed(at_the_console(false));
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(recoveries(&rig.shared), []);

    rig.monitors.shutdown().await;
    let again = rig_on(rig.disk.clone(), built_in_disconnected(), false);
    status_until(&again.monitors, "disconnected display", |s| {
        s.disconnected.len() == 1
    })
    .await;
    again.monitors.observed(at_the_console(false));
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(recoveries(&again.shared), [], "no input since the start");

    again.env.typing.store(true, Ordering::SeqCst);
    status_until(&again.monitors, "built-in display back", built_in_back).await;
    assert_eq!(recoveries(&again.shared), [recovering(NATIVE, 1)]);
}

/// ADR 0448: nothing is reconnected before the session is known, off the
/// console, while the session logs out or while the system sleeps, and not
/// sooner than 30 s after the wake. A locked screen holds nothing:
/// unlocking needs a display. That a touch from before a wake, a return to
/// the console or a login does not count is
/// `a_touch_while_held_does_not_count`.
#[tokio::test(start_paused = true)]
async fn recovery_waits_for_the_session_but_not_for_an_unlock() {
    let rig = rig(built_in_and_external());
    stranded(&rig).await;
    rig.env.typing.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(recoveries(&rig.shared), [], "the session is not known");

    rig.monitors.observed(Observed {
        on_console: false,
        screen_locked: true,
        ..at_the_console(false)
    });
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(recoveries(&rig.shared), [], "off the console");
    rig.monitors.session(SessionSignal::SessionBecameActive);
    rig.monitors.session(SessionSignal::LoginEnded);
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(recoveries(&rig.shared), [], "logging out");
    rig.monitors.session(SessionSignal::LoginDone);
    rig.monitors.session(SessionSignal::WillSleep);
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(recoveries(&rig.shared), [], "asleep");

    let woke = rig.shared.start.elapsed();
    rig.monitors.session(SessionSignal::DidWake);
    status_until(&rig.monitors, "built-in display back", built_in_back).await;
    assert!(recovery_times(&rig.shared)[0] >= woke + GRACE);
    assert_eq!(recoveries(&rig.shared), [recovering(NATIVE, 1)]);
}

/// ADR 0448: a person's reconnect queued or running holds the recovery,
/// and once it brings the display back there is nothing left to recover.
#[tokio::test(start_paused = true)]
async fn a_persons_reconnect_holds_the_recovery() {
    let rig = rig(built_in_and_external());
    stranded(&rig).await;
    rig.monitors.observed(at_the_console(false));
    rig.env.typing.store(true, Ordering::SeqCst);
    tokio::time::sleep(GRACE - Duration::from_secs(2)).await;

    rig.shared.configure_held.send_replace(true);
    let monitors = rig.monitors.clone();
    let asked = tokio::spawn(async move { monitors.request(Op::Connect(NATIVE.into())).await });
    until("the person's reconnect sent", || {
        rig.shared.configurations().len() == 2
    })
    .await;
    // Past the recovery's due time, short of the 10 s ping deadline.
    tokio::time::sleep(Duration::from_secs(8)).await;
    rig.shared.configure_held.send_replace(false);
    let status = asked.await.unwrap().unwrap();
    assert!(built_in_back(&status), "{status:?}");
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(recoveries(&rig.shared), []);
    assert_eq!(rig.shared.configurations().len(), 2);
}

/// ADR 0448: nothing is reconnected under a cover. After the release the
/// helper starts again once the displays have been steady, though the
/// session reads the screens asleep (only the disconnected display is
/// online), and the reconnect comes 30 s after the release at the
/// earliest. That a touch under the cover does not count is
/// `a_touch_while_held_does_not_count`.
#[tokio::test(start_paused = true)]
async fn no_recovery_under_a_cover_and_the_helper_restarts_after_it() {
    let rig = rig(built_in_and_external());
    stranded(&rig).await;
    rig.monitors.observed(at_the_console(true));
    rig.env.typing.store(true, Ordering::SeqCst);
    let hold = rig.monitors.raise(Cover::LockedUse).await;
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(recoveries(&rig.shared), []);
    assert_eq!(rig.shared.launches.load(Ordering::SeqCst), 1);

    let released = rig.shared.start.elapsed();
    drop(hold);
    status_until(&rig.monitors, "built-in display back", built_in_back).await;
    let restarted = rig.shared.when(&Call::Launch(2)).unwrap();
    assert!(restarted >= released + SETTLE, "restarted at {restarted:?}");
    assert!(recovery_times(&rig.shared)[0] >= released + GRACE);
    assert!(
        rig.shared
            .calls()
            .contains(&Call::Configure(2, recovering(NATIVE, 1)))
    );
}

/// What holds a recovery in [`a_touch_while_held_does_not_count`].
#[derive(Clone, Copy, Debug)]
enum Held {
    /// The system sleeps until `DidWake`.
    Asleep,
    /// Another session is on the console until `SessionBecameActive`.
    OffConsole,
    /// The session logs out until `LoginDone`.
    LoggingOut,
    /// Locked Use is up until its release.
    Covered,
}

/// ADR 0448: input counts only after the anchor. One key press while the
/// recovery is held (the key that wakes the Mac, a key in another user's
/// session, during a logout or under a cover) comes before the wake, the
/// return, the login or the release that ends the hold, so it does not
/// count, and the reconnect comes 30 s after the first touch after it. Were
/// the anchor not moved there, the press would count, its grace would have
/// passed, and the next touch would reconnect at once.
#[tokio::test(start_paused = true)]
async fn a_touch_while_held_does_not_count() {
    for held in [
        Held::Asleep,
        Held::OffConsole,
        Held::LoggingOut,
        Held::Covered,
    ] {
        let rig = rig(built_in_and_external());
        stranded(&rig).await;
        rig.monitors.observed(at_the_console(false));
        tokio::time::sleep(Duration::from_secs(5)).await;
        let cover = match held {
            Held::Asleep => {
                rig.monitors.session(SessionSignal::WillSleep);
                None
            }
            Held::OffConsole => {
                rig.monitors.session(SessionSignal::SessionResignedActive);
                None
            }
            Held::LoggingOut => {
                rig.monitors.session(SessionSignal::LoginEnded);
                None
            }
            Held::Covered => Some(rig.monitors.raise(Cover::LockedUse).await),
        };
        tokio::time::sleep(Duration::from_secs(10)).await;
        rig.env.touch();
        tokio::time::sleep(Duration::from_secs(60)).await;
        match held {
            Held::Asleep => rig.monitors.session(SessionSignal::DidWake),
            Held::OffConsole => rig.monitors.session(SessionSignal::SessionBecameActive),
            Held::LoggingOut => rig.monitors.session(SessionSignal::LoginDone),
            Held::Covered => drop(cover),
        }
        tokio::time::sleep(Duration::from_secs(20)).await;
        assert_eq!(recoveries(&rig.shared), [], "{held:?}: no touch since");

        let touched = rig.shared.start.elapsed();
        rig.env.typing.store(true, Ordering::SeqCst);
        status_until(&rig.monitors, "built-in display back", built_in_back).await;
        let made = recovery_times(&rig.shared)[0];
        assert!(
            made >= touched + GRACE,
            "{held:?}: reconnected at {made:?}; the first touch after the hold was at {touched:?}"
        );
        rig.monitors.shutdown().await;
    }
}

/// ADR 0448: a reconnect that changes nothing is made at most three times,
/// 10 s and then 30 s apart. Each is counted with the display before the
/// call, so a musterd that starts again does not try again; a list with a
/// display active clears the count.
#[tokio::test(start_paused = true)]
async fn recovery_attempts_are_bounded_across_restarts() {
    let rig = rig(built_in_and_external());
    stranded(&rig).await;
    rig.shared.configure_stuck.store(true, Ordering::SeqCst);
    rig.monitors.observed(at_the_console(false));
    rig.env.typing.store(true, Ordering::SeqCst);
    until("three attempts", || recoveries(&rig.shared).len() == 3).await;
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(recoveries(&rig.shared).len(), 3);
    let times = recovery_times(&rig.shared);
    assert!(times[1] >= times[0] + BACKOFF[0], "{times:?}");
    assert!(times[2] >= times[1] + BACKOFF[1], "{times:?}");
    assert_eq!(recovery_count(&rig.store), 3);

    rig.monitors.shutdown().await;
    let again = rig_on(rig.disk.clone(), built_in_disconnected(), false);
    status_until(&again.monitors, "disconnected display", |s| {
        s.disconnected.len() == 1
    })
    .await;
    again.monitors.observed(at_the_console(false));
    again.env.typing.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(recoveries(&again.shared), [], "no call left for it");
    let text = again.monitors.recovery_text().await;
    assert!(text.contains("no attempt or display is left"), "{text}");

    again
        .shared
        .displays
        .lock()
        .unwrap()
        .push(display(GAMMA, 2, false, false, None));
    again.monitors.request(Op::List(true)).await.unwrap();
    assert_eq!(recovery_count(&again.store), 0);
    assert_eq!(uuids_of(&stored_disconnected(&again.store)), [NATIVE]);
}

fn uuids_of(list: &[Disconnected]) -> Vec<&str> {
    list.iter().map(|entry| entry.uuid.as_str()).collect()
}

/// ADR 0448: an external display plugged back while the recovery's
/// reconnect waits for the helper's main thread is found active in the
/// same turn as the call, which is then not made. The count, saved before
/// the call, is given back, and the built-in display stays disconnected.
#[tokio::test(start_paused = true)]
async fn a_display_plugged_back_during_the_recovery_wins() {
    let rig = rig(built_in_and_external());
    stranded(&rig).await;
    rig.monitors.observed(at_the_console(false));
    rig.shared.configure_held.send_replace(true);
    rig.env.typing.store(true, Ordering::SeqCst);
    until("recovery sent", || recoveries(&rig.shared).len() == 1).await;
    assert_eq!(recovery_count(&rig.store), 1, "counted before the call");

    rig.shared
        .displays
        .lock()
        .unwrap()
        .push(display(GAMMA, 2, false, false, None));
    rig.shared.configure_held.send_replace(false);
    let status = status_until(&rig.monitors, "external display back", |s| {
        s.panels.len() == 1
    })
    .await;
    assert_eq!(uuids(&status.panels), [GAMMA]);
    assert_eq!(uuids(&status.disconnected), [NATIVE]);
    until("count given back", || recovery_count(&rig.store) == 0).await;
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(recoveries(&rig.shared).len(), 1);
    assert!(
        rig.shared
            .displays
            .lock()
            .unwrap()
            .iter()
            .any(|d| d.uuid == NATIVE && !d.active)
    );
}

/// ADR 0448: an active display no list shows (one whose UUID cannot be
/// read) makes the helper refuse. The recovery then waits for the displays
/// to change or a wake, and each refusal uses one of its three attempts, so
/// it cannot loop; the display's own count is given back each time.
#[tokio::test(start_paused = true)]
async fn refusals_for_an_unlisted_active_display_are_bounded() {
    let rig = rig(built_in_and_external());
    stranded(&rig).await;
    rig.monitors.observed(at_the_console(false));
    rig.env.typing.store(true, Ordering::SeqCst);
    for attempt in 1..=3 {
        *rig.shared.configure_answer.lock().unwrap() = Some(Body::Refused(Refusal::DisplayActive));
        until("refused attempt", || {
            recoveries(&rig.shared).len() == attempt
        })
        .await;
        tokio::time::sleep(Duration::from_secs(300)).await;
        assert_eq!(recoveries(&rig.shared).len(), attempt, "held until a wake");
        rig.monitors.session(SessionSignal::ScreensDidWake);
    }
    tokio::time::sleep(Duration::from_secs(300)).await;
    assert_eq!(recoveries(&rig.shared).len(), 3);
    assert_eq!(recovery_count(&rig.store), 0);
    assert_eq!(uuids_of(&stored_disconnected(&rig.store)), [NATIVE]);
}

/// ADR 0448: a list that fails neither ends the recovery nor lets it go on:
/// the reading before the reconnect is asked for again every 5 s, and only
/// a list that succeeds lets the display be reconnected.
#[tokio::test(start_paused = true)]
async fn a_failing_list_delays_the_recovery() {
    let rig = rig(built_in_and_external());
    stranded(&rig).await;
    rig.monitors.observed(at_the_console(false));
    rig.shared.fail_lists.store(true, Ordering::SeqCst);
    rig.env.typing.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(120)).await;
    assert_eq!(recoveries(&rig.shared), []);
    let text = rig.monitors.recovery_text().await;
    assert!(text.contains("episode 1"), "{text}");

    let fixed = rig.shared.start.elapsed();
    rig.shared.fail_lists.store(false, Ordering::SeqCst);
    status_until(&rig.monitors, "built-in display back", built_in_back).await;
    let made = recovery_times(&rig.shared)[0];
    assert!(
        made >= fixed && made <= fixed + RELIST + Duration::from_secs(1),
        "reconnected at {made:?}; lists work again from {fixed:?}"
    );
}
