//! The monitors actor against an in-process helper (ADR 0432). Time is
//! tokio's paused clock, so the 1 s ping, the 2 s deadline, the 3 s settle
//! and the restart backoff run as they do on a Mac, without waiting.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use async_trait::async_trait;
use muster_core::DeviceId;
use muster_monitors::control::decode_saved;
use muster_monitors::quiet::SETTLE;
use muster_monitors::restore::PendingRestore;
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
    Stop(u64),
    Kill(u64),
}

/// The displays and the switches every fake helper generation shares.
struct Shared {
    start: Instant,
    displays: Vec<Display>,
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
}

impl Shared {
    fn new(displays: Vec<Display>) -> Arc<Shared> {
        let levels = displays
            .iter()
            .filter_map(|d| Some((d.uuid.clone(), d.level?)))
            .collect();
        Arc::new(Shared {
            start: Instant::now(),
            displays,
            levels: Mutex::new(levels),
            calls: Mutex::new(Vec::new()),
            launches: AtomicU64::new(0),
            answer_pings: AtomicBool::new(true),
            hang_ddc: AtomicBool::new(false),
            fail_ddc: AtomicBool::new(false),
            held: watch::channel(Vec::new()).0,
        })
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
        if self.shared.answer_pings.load(Ordering::SeqCst) {
            Ok(Duration::ZERO)
        } else {
            Err(self.until_gone().await)
        }
    }

    async fn list(&self) -> Result<Vec<Display>, CallError> {
        if self.gone() {
            return Err(CallError::Gone);
        }
        self.shared.record(Call::List(self.generation));
        let levels = self.shared.levels.lock().unwrap();
        Ok(self
            .shared
            .displays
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
}

impl Env for FakeEnv {
    fn flowbar_brightness_sync(&self) -> bool {
        self.flowbar.load(Ordering::SeqCst)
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
