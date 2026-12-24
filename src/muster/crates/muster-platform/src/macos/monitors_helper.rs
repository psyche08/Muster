// Portions of this file are ported from Flowbar's
// Sources/Flowbar/Displays/DeskBrightness.swift (a software level as a scale
// of the live transfer table, measured as the ratio of its peak to the
// table it scaled), DDC.swift (a DDC read tried twice, 60 ms apart) and
// DisplayController.swift (the active list read again just before a
// disconnect, and the configuration call made only when another display
// stays), and its tests from Tests/FlowbarTests/DisplayDisconnectTests.swift
// (theLastActiveDisplayCannotBeDisconnected,
// aLoneDisplayCannotBeDisconnected), under the MIT License; the copyright
// notice and license text are in docs/third-party/flowbar-MIT.txt.

//! `muster-panel --monitors` (ADR 0017): the long-lived helper that makes
//! musterd's display calls. musterd's own main thread serves the window
//! server (ADR 0018), and a gamma table lasts only as long as the process
//! that set it (archived ADR 0223 decision 4), so a separate, long-lived process owns
//! them. It speaks [`crate::monitors_wire`] on stdin and stdout; musterd's
//! side is [`super::monitors_client`].
//!
//! - **The main thread** runs AppKit's event loop. It answers pings, lists
//!   the displays (NSScreen names, sizes, refresh rate, physical size, the
//!   main flag, DisplayServices levels; whether a DDC/CI channel exists is
//!   looked up in the I/O Registry, without opening an IOAVService), holds
//!   the reconfiguration callback, and makes every DisplayServices and gamma
//!   call. It never creates or uses an IOAVService. A DisplayServices read-back waits on a timer, not in a sleep, so
//!   the main thread keeps answering pings.
//! - **The display configuration** (ADR 0017) runs on the main thread too:
//!   it reads the active list, runs the last-display guard
//!   (`muster_monitors::disconnect::guard`) and makes the call in one turn,
//!   so nothing the helper does comes between the check and the call. The
//!   transaction completes for the login session only. A reconnect musterd
//!   makes by itself because no display was left active (ADR 0017) is
//!   refused in that same turn if any display is active now.
//! - **One serial DDC worker thread** moves DDC/CI frames over IOAVService
//!   I2C. Framing and the reply check are `muster-monitors::ddc`'s. Each
//!   operation has a deadline ([`crate::monitors_wire::Op::deadline`]); a
//!   watchdog answers an operation past it with `Failure::Deadline`, marks
//!   its display wedged until the helper restarts, and starts a fresh worker
//!   for the other displays. After three abandoned workers no DDC is tried.
//!   Every I2C transaction is reported as an `Event::Ddc` record.
//! - **A request thread** reads stdin and hands each request to the main
//!   thread. When stdin closes the helper removes the callback and exits;
//!   macOS then puts every gamma table it changed back to ColorSync.
//!
//! The helper decides nothing about levels: musterd's `muster-monitors`
//! controller says what to write and when. It only verifies what it wrote,
//! with the controller's tolerances and read-back counts.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::{CStr, CString, c_char, c_void};
use std::io::{BufRead, Write as _};
use std::panic::AssertUnwindSafe;
use std::ptr::{NonNull, null};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use muster_monitors::control::{self, Failure, Method};
use muster_monitors::ddc::{self, Chip, Reading};
use muster_monitors::disconnect;

pub use crate::monitors_wire::FLAG;
use crate::monitors_wire::{
    Body, Configuration, ConfigurationStep, DDC_READ_ATTEMPTS, DDC_RETRY_GAP, DdcRecord,
    DdcRequest, DdcResult, Display, Event, EventLine, MAX_DISPLAYS, Op, PROTOCOL, Read, Refusal,
    Reply, Request, Transfer, Value, Wrote, encode, request_id,
};

/// One online display as `Monitors.m` describes it (`MusterMonitor`).
#[repr(C)]
#[derive(Clone, Copy)]
struct RawMonitor {
    id: u32,
    uuid: [u8; 48],
    name: [u8; 256],
    named: bool,
    built_in: bool,
    main: bool,
    active: bool,
    asleep: bool,
    points_width: u32,
    points_height: u32,
    pixels_width: u32,
    pixels_height: u32,
    refresh_hz: f64,
    width_mm: f64,
    height_mm: f64,
    vendor: u32,
    model: u32,
    serial: u32,
}

impl RawMonitor {
    const EMPTY: RawMonitor = RawMonitor {
        id: 0,
        uuid: [0; 48],
        name: [0; 256],
        named: false,
        built_in: false,
        main: false,
        active: false,
        asleep: false,
        points_width: 0,
        points_height: 0,
        pixels_width: 0,
        pixels_height: 0,
        refresh_hz: 0.0,
        width_mm: 0.0,
        height_mm: 0.0,
        vendor: 0,
        model: 0,
        serial: 0,
    };
}

type Reconfigured = extern "C" fn(display: u32, flags: u32, context: *mut c_void);
type Work = extern "C" fn(context: *mut c_void);

unsafe extern "C" {
    fn muster_monitors_prepare() -> bool;
    fn muster_monitors_run();
    fn muster_monitors_stop();
    fn muster_monitors_on_main(context: *mut c_void, work: Work);
    fn muster_monitors_on_main_after(delay_ns: u64, context: *mut c_void, work: Work);
    fn muster_monitors_watch(callback: Reconfigured, context: *mut c_void) -> bool;
    fn muster_monitors_watching() -> u32;
    fn muster_monitors_unwatch();
    fn muster_monitors_list(out: *mut RawMonitor, capacity: u32) -> u32;
    fn muster_monitors_display(uuid: *const c_char) -> u32;
    fn muster_monitors_display_any(uuid: *const c_char) -> u32;
    fn muster_monitors_uuid(display: u32, out: *mut c_char, size: usize) -> bool;
    fn muster_monitors_active(out: *mut u32, capacity: u32) -> u32;
    fn muster_monitors_configuration_loaded() -> bool;
    fn muster_monitors_configure(display: u32, enabled: bool, step: *mut u32) -> i32;
    fn muster_monitors_ds_loaded() -> bool;
    fn muster_monitors_ds_can(display: u32) -> bool;
    fn muster_monitors_ds_get(display: u32, level: *mut f32) -> bool;
    fn muster_monitors_ds_set(display: u32, level: f32) -> bool;
    fn muster_monitors_gamma_capacity(display: u32) -> u32;
    fn muster_monitors_gamma_read(
        display: u32,
        red: *mut f32,
        green: *mut f32,
        blue: *mut f32,
        capacity: u32,
        count: *mut u32,
    ) -> bool;
    fn muster_monitors_gamma_write(
        display: u32,
        red: *const f32,
        green: *const f32,
        blue: *const f32,
        count: u32,
    ) -> bool;
    fn muster_monitors_ddc_loaded() -> bool;
    fn muster_monitors_ddc_route(
        display: u32,
        location: *mut c_char,
        size: usize,
        vendor: *mut u32,
        model: *mut u32,
        serial: *mut u32,
        sole_external: *mut bool,
    ) -> bool;
    fn muster_monitors_ddc_found(
        location: *const c_char,
        vendor: u32,
        model: u32,
        serial: u32,
        sole_external: bool,
    ) -> bool;
    fn muster_monitors_ddc_open(
        location: *const c_char,
        vendor: u32,
        model: u32,
        serial: u32,
        sole_external: bool,
    ) -> *mut c_void;
    fn muster_monitors_ddc_provider(handle: *mut c_void, out: *mut c_char, size: usize) -> bool;
    fn muster_monitors_ddc_close(handle: *mut c_void);
    fn muster_monitors_i2c_write(
        handle: *mut c_void,
        chip: u32,
        data_address: u32,
        bytes: *const u8,
        length: u32,
    ) -> i32;
    fn muster_monitors_i2c_read(
        handle: *mut c_void,
        chip: u32,
        data_address: u32,
        bytes: *mut u8,
        length: u32,
    ) -> i32;
}

/// Runs the helper on this process's main thread until stdin closes.
pub fn run() -> anyhow::Result<()> {
    let out = Output::stdout();
    // SAFETY: called once, on the panel executable's main thread.
    anyhow::ensure!(
        unsafe { muster_monitors_prepare() },
        "could not start the monitors helper"
    );
    let main = Arc::new(Main {
        out: out.clone(),
        ddc: Ddc::start(out.clone(), Arc::new(Ioav)),
        gamma: Mutex::new(BTreeMap::new()),
    });
    // The callback's context lives as long as the process.
    let context = Box::into_raw(Box::new(out.clone())).cast::<c_void>();
    // SAFETY: main thread; `context` is a leaked `Output`, as
    // `on_reconfigured` expects.
    let watching = unsafe { muster_monitors_watch(on_reconfigured, context) };
    out.event(Event::Ready {
        protocol: PROTOCOL,
        pid: std::process::id(),
        watching,
        // SAFETY: plain symbol lookups.
        display_services: unsafe { muster_monitors_ds_loaded() },
        ddc: unsafe { muster_monitors_ddc_loaded() },
        configuration: Cg.available(),
    });
    std::thread::Builder::new()
        .name("monitors-requests".into())
        .spawn(move || serve_requests(&main))?;
    // SAFETY: main thread; returns after `muster_monitors_stop`.
    unsafe { muster_monitors_run() };
    // SAFETY: main thread, where the callback was registered.
    let watching = unsafe {
        muster_monitors_unwatch();
        muster_monitors_watching() > 0
    };
    out.event(Event::Stopped { watching });
    Ok(())
}

/// Reads requests until stdin closes, then stops the main thread.
fn serve_requests(main: &Arc<Main>) {
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Request>(&line) {
            Ok(request) => main.dispatch(request),
            Err(_) => match request_id(&line) {
                Some(id) => main.out.reply(id, Body::Refused(Refusal::BadRequest)),
                None => eprintln!("muster-panel {FLAG}: ignoring a line that is not a request"),
            },
        }
    }
    // EOF: musterd closed the pipe to stop the helper, or is gone.
    // SAFETY: callable from any thread.
    unsafe { muster_monitors_stop() };
}

extern "C" fn on_reconfigured(display: u32, flags: u32, context: *mut c_void) {
    // SAFETY: `run` registers a leaked `Output`, alive for the process.
    let out = unsafe { &*context.cast::<Output>() };
    let reported = std::panic::catch_unwind(AssertUnwindSafe(|| {
        out.event(Event::Reconfigured { display, flags });
    }));
    if reported.is_err() {
        eprintln!("muster-panel {FLAG}: could not report a reconfiguration");
    }
}

/// Writes one encoded line.
type Sink = dyn Fn(&[u8]) + Send + Sync;

/// Where replies and events go: stdout in the helper, a buffer in tests.
#[derive(Clone)]
struct Output(Arc<Sink>);

impl Output {
    fn stdout() -> Output {
        let stdout = Mutex::new(std::io::stdout());
        Output(Arc::new(move |line: &[u8]| {
            let mut out = stdout.lock().unwrap_or_else(PoisonError::into_inner);
            if out.write_all(line).and_then(|()| out.flush()).is_err() {
                // musterd is gone; nothing is left to serve.
                std::process::exit(0);
            }
        }))
    }

    fn reply(&self, id: u64, body: Body) {
        (self.0)(&encode(&Reply { id, body }));
    }

    fn event(&self, event: Event) {
        (self.0)(&encode(&EventLine { event }));
    }

    /// One line of the DDC transaction log.
    fn transaction(&self, uuid: &str, transfer: Transfer, request: DdcRequest, result: DdcResult) {
        self.event(Event::Ddc(DdcRecord {
            mono_ms: mono_ms(),
            unix_ms: unix_ms(),
            uuid: uuid.to_owned(),
            transfer,
            request,
            result,
        }));
    }
}

/// `CLOCK_MONOTONIC`, which every process shares and which keeps counting
/// through sleep, in milliseconds.
fn mono_ms() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid timespec to fill.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    let seconds = u64::try_from(now.tv_sec).unwrap_or(0);
    let nanos = u64::try_from(now.tv_nsec).unwrap_or(0);
    seconds
        .saturating_mul(1000)
        .saturating_add(nanos / 1_000_000)
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// MARK: - The main thread

type Job = Box<dyn FnOnce() + Send>;

/// Runs `job` on the main thread.
fn on_main(job: impl FnOnce() + Send + 'static) {
    let job: Box<Job> = Box::new(Box::new(job));
    // SAFETY: `run_job` takes the box back exactly once.
    unsafe { muster_monitors_on_main(Box::into_raw(job).cast(), run_job) };
}

/// Runs `job` on the main thread after `delay`, without holding it.
fn on_main_after(delay: Duration, job: impl FnOnce() + Send + 'static) {
    let job: Box<Job> = Box::new(Box::new(job));
    let nanos = u64::try_from(delay.as_nanos()).unwrap_or(u64::MAX);
    // SAFETY: `run_job` takes the box back exactly once.
    unsafe { muster_monitors_on_main_after(nanos, Box::into_raw(job).cast(), run_job) };
}

extern "C" fn run_job(context: *mut c_void) {
    // SAFETY: `on_main` and `on_main_after` pass a leaked `Box<Job>`, and
    // libdispatch calls this once per submission.
    let job = unsafe { Box::from_raw(context.cast::<Job>()) };
    if std::panic::catch_unwind(AssertUnwindSafe(move || (*job)())).is_err() {
        eprintln!("muster-panel {FLAG}: a main-thread job panicked");
    }
}

/// The helper's state. Everything but `dispatch` runs on the main thread.
struct Main {
    out: Output,
    ddc: Ddc,
    /// The table each software scale was applied to, by display UUID. A
    /// display keeps its entry while it is scaled, across a replug, and
    /// loses it once a scale of 1.0 verifies; the next scale then starts
    /// from the live ColorSync table again.
    gamma: Mutex<BTreeMap<String, Curve>>,
}

impl Main {
    /// From the request thread: checks the request and hands it to the main
    /// thread, which also resolves DDC requests before the worker gets them.
    fn dispatch(self: &Arc<Main>, request: Request) {
        if !request.op.valid() {
            self.out
                .reply(request.id, Body::Refused(Refusal::BadRequest));
            return;
        }
        let main = Arc::clone(self);
        on_main(move || main.serve(request));
    }

    fn serve(&self, Request { id, op }: Request) {
        let deadline = op.deadline();
        let reply = |body| self.out.reply(id, body);
        let (uuid, display) = match &op {
            Op::Ping => return reply(Body::Pong),
            Op::List => return reply(Body::Displays(self.list())),
            Op::Configure(configuration) => return reply(configure(&Cg, configuration)),
            Op::Read { uuid, .. } | Op::Write { uuid, .. } => match resolve(uuid) {
                Some(display) => (uuid.clone(), display),
                None => return reply(Body::Refused(Refusal::UnknownDisplay)),
            },
        };
        match op {
            Op::Read {
                method: Method::DisplayServices,
                ..
            } => reply(native_read(display)),
            Op::Read {
                method: Method::Gamma,
                ..
            } => reply(self.gamma_read(&uuid, display)),
            Op::Read {
                method: Method::Ddc,
                ..
            } => self.submit_ddc(id, uuid, display, DdcWork::Read, deadline),
            Op::Write { value, verify, .. } => match value {
                Value::DisplayServices(level) => {
                    native_write(self.out.clone(), id, display, level, verify);
                }
                Value::Gamma(scale) => reply(self.gamma_write(&uuid, display, scale, verify)),
                Value::Ddc(level) => {
                    let work = DdcWork::Write {
                        value: DdcValue::Level(level),
                        verify,
                    };
                    self.submit_ddc(id, uuid, display, work, deadline);
                }
                Value::DdcRaw(raw) => {
                    let work = DdcWork::Write {
                        value: DdcValue::Raw(raw),
                        verify,
                    };
                    self.submit_ddc(id, uuid, display, work, deadline);
                }
            },
            Op::Ping | Op::List | Op::Configure(_) => {}
        }
    }

    /// Every online display. No DDC request is sent and no IOAVService is
    /// opened: whether a display has a DDC/CI channel is found in the I/O
    /// Registry ([`ddc_found`]), so a wedged I2C bus cannot hold this thread.
    fn list(&self) -> Vec<Display> {
        let mut raw = vec![RawMonitor::EMPTY; MAX_DISPLAYS];
        let capacity = u32::try_from(raw.len()).unwrap_or(u32::MAX);
        // SAFETY: main thread; `raw` holds `capacity` entries.
        let count = unsafe { muster_monitors_list(raw.as_mut_ptr(), capacity) };
        raw.truncate(usize::try_from(count).unwrap_or(0).min(MAX_DISPLAYS));
        raw.iter()
            .filter_map(|monitor| {
                let uuid = text(&monitor.uuid).filter(|uuid| muster_monitors::valid_uuid(uuid))?;
                let name = monitor.named.then(|| text(&monitor.name)).flatten();
                // SAFETY: plain display calls on the main thread.
                let display_services = unsafe { muster_monitors_ds_can(monitor.id) };
                let level = if display_services {
                    native_level(monitor.id)
                } else {
                    None
                };
                let ddc =
                    !display_services && route(monitor.id).is_some_and(|route| ddc_found(&route));
                // SAFETY: as above.
                let gamma = unsafe { muster_monitors_gamma_capacity(monitor.id) } > 0;
                Some(Display {
                    uuid,
                    id: monitor.id,
                    name,
                    built_in: monitor.built_in,
                    main: monitor.main,
                    active: monitor.active,
                    asleep: monitor.asleep,
                    points: [monitor.points_width, monitor.points_height],
                    pixels: [monitor.pixels_width, monitor.pixels_height],
                    refresh_hz: monitor.refresh_hz as f32,
                    physical_mm: [
                        millimetres(monitor.width_mm),
                        millimetres(monitor.height_mm),
                    ],
                    display_services,
                    ddc,
                    gamma,
                    level,
                })
            })
            .collect()
    }

    /// The software scale in effect: the live table's peak over the table
    /// the helper scaled, or 1.0 where it has scaled none.
    fn gamma_read(&self, uuid: &str, display: u32) -> Body {
        // SAFETY: plain display call on the main thread.
        if unsafe { muster_monitors_gamma_capacity(display) } == 0 {
            return Body::Refused(Refusal::NoControl);
        }
        let Some(live) = Curve::read(display) else {
            return Body::Failed(Failure::NoReply);
        };
        let scale = match lock(&self.gamma).get(uuid) {
            Some(base) => live.ratio_to(base),
            None => 1.0,
        };
        Body::Read(Read::Gamma(scale))
    }

    /// Applies `scale` to the table the display had before the helper
    /// scaled it, and measures the result.
    fn gamma_write(&self, uuid: &str, display: u32, scale: f32, verify: bool) -> Body {
        // SAFETY: plain display call on the main thread.
        if unsafe { muster_monitors_gamma_capacity(display) } == 0 {
            return Body::Refused(Refusal::NoControl);
        }
        let mut bases = lock(&self.gamma);
        let base = match bases.get(uuid) {
            Some(base) => base.clone(),
            None => match Curve::read(display) {
                // A black table is no base: it would scale to black forever.
                Some(live) if live.peak() > 0.0 => live,
                _ => return Body::Failed(Failure::WriteFailed),
            },
        };
        if !base.scaled(scale).write(display) {
            return Body::Failed(Failure::WriteFailed);
        }
        bases.insert(uuid.to_owned(), base.clone());
        if !verify {
            return Body::Wrote {
                wrote: Wrote::Applied,
                read: None,
            };
        }
        let measured = Curve::read(display).map(|live| live.ratio_to(&base));
        let verified = measured.is_some_and(|ratio| control::gamma_verified(scale, ratio));
        if verified && scale >= 1.0 {
            bases.remove(uuid);
        }
        Body::Wrote {
            wrote: if verified {
                Wrote::Verified
            } else {
                Wrote::Unverified
            },
            read: measured.map(Read::Gamma),
        }
    }

    fn submit_ddc(&self, id: u64, uuid: String, display: u32, work: DdcWork, deadline: Duration) {
        let Some(route) = route(display) else {
            return self.out.reply(id, Body::Refused(Refusal::NoControl));
        };
        self.ddc.submit(DdcJob {
            id,
            uuid,
            route,
            work,
            deadline,
        });
    }
}

// MARK: - The display configuration

/// The display calls a configuration makes. Tests stand in for them, so no
/// test ever disconnects a display.
trait Configurator {
    /// Whether the display configuration call was found.
    fn available(&self) -> bool;
    /// The active display IDs, read now.
    fn active(&self) -> Vec<u32>;
    /// The UUID the system gives `display`, if it knows one.
    fn uuid_of(&self, display: u32) -> Option<String>;
    /// The online display with `uuid`.
    fn online(&self, uuid: &str) -> Option<u32>;
    /// The display the system knows by `uuid`, online or not.
    fn known(&self, uuid: &str) -> Option<u32>;
    /// One transaction, completed for the login session.
    fn configure(&self, display: u32, enabled: bool) -> Result<(), (ConfigurationStep, i32)>;
}

/// CoreGraphics, through `Monitors.m`. Main thread only.
struct Cg;

impl Configurator for Cg {
    fn available(&self) -> bool {
        // SAFETY: a symbol lookup.
        unsafe { muster_monitors_configuration_loaded() }
    }

    fn active(&self) -> Vec<u32> {
        let mut ids = vec![0u32; MAX_DISPLAYS];
        let capacity = u32::try_from(ids.len()).unwrap_or(u32::MAX);
        // SAFETY: `ids` holds `capacity` entries; main thread.
        let count = unsafe { muster_monitors_active(ids.as_mut_ptr(), capacity) };
        ids.truncate(usize::try_from(count).unwrap_or(0).min(MAX_DISPLAYS));
        ids
    }

    fn uuid_of(&self, display: u32) -> Option<String> {
        let mut uuid = [0u8; 48];
        // SAFETY: `uuid` holds its length; main thread.
        let known = unsafe { muster_monitors_uuid(display, uuid.as_mut_ptr().cast(), uuid.len()) };
        known.then(|| text(&uuid)).flatten()
    }

    fn online(&self, uuid: &str) -> Option<u32> {
        resolve(uuid)
    }

    fn known(&self, uuid: &str) -> Option<u32> {
        let uuid = CString::new(uuid).ok()?;
        // SAFETY: a NUL-terminated string; main thread.
        let display = unsafe { muster_monitors_display_any(uuid.as_ptr()) };
        (display != 0).then_some(display)
    }

    fn configure(&self, display: u32, enabled: bool) -> Result<(), (ConfigurationStep, i32)> {
        let mut step = 0u32;
        // SAFETY: `step` is a valid u32 to fill; main thread.
        let error = unsafe { muster_monitors_configure(display, enabled, &mut step) };
        if error == 0 {
            return Ok(());
        }
        let step = match step {
            0 | 1 => ConfigurationStep::Begin,
            2 => ConfigurationStep::Enable,
            _ => ConfigurationStep::Complete,
        };
        Err((step, error))
    }
}

/// One display configuration, in one main-thread turn (desk-and-displays
/// §7.6). A disconnect resolves the online display, reads the active list
/// and runs the last-display guard immediately before the call, counting the
/// displays musterd already disconnected as gone. A reconnect resolves the
/// display by UUID, or by its last ID when the UUID no longer does, and
/// makes no call for a display that is active already. A recovery's
/// reconnect (ADR 0017) makes no call while any other display is active,
/// counted by ID, so an active display with no readable UUID, or one that
/// came back since musterd's list, stops it too.
fn configure(system: &dyn Configurator, request: &Configuration) -> Body {
    if !system.available() {
        return Body::Refused(Refusal::NoControl);
    }
    let display = if request.enabled {
        let last = (request.last_id != 0)
            .then(|| system.uuid_of(request.last_id))
            .flatten();
        disconnect::reconnect_id(
            &request.uuid,
            system.known(&request.uuid),
            request.last_id,
            last.as_deref(),
        )
    } else {
        system.online(&request.uuid)
    };
    if request.enabled {
        let active = system.active();
        if let Some(display) = display.filter(|display| active.contains(display)) {
            return Body::Configured { display };
        }
        if request.recover && !active.is_empty() {
            return Body::Refused(Refusal::DisplayActive);
        }
    }
    let Some(display) = display else {
        return Body::Refused(Refusal::UnknownDisplay);
    };
    if !request.enabled {
        // By ID, the handle the call takes: the display resolved above never
        // counts as staying, whatever case its UUID was sent in and whether
        // or not its UUID can be read; an active display with no UUID still
        // stays.
        let active = system.active();
        let gone = gone_ids(system, &active, &request.gone);
        if disconnect::guard(display, &active, &gone, true).is_err() {
            return Body::Refused(Refusal::LastDisplay);
        }
    }
    match system.configure(display, request.enabled) {
        Ok(()) => Body::Configured { display },
        Err((step, error)) => Body::NotConfigured { step, error },
    }
}

/// The IDs of the displays musterd already disconnected (`gone`): what
/// each UUID resolves to, and every active display whose UUID matches one,
/// ignoring case as the system's UUID parsing does. Either way of finding
/// one counts, so a display that no longer resolves by UUID while it is
/// still listed active is still counted as gone. Counting a display too
/// many as gone can only refuse a disconnect, never allow one.
fn gone_ids(system: &dyn Configurator, active: &[u32], gone: &[String]) -> BTreeSet<u32> {
    let listed = active.iter().copied().filter(|id| {
        system
            .uuid_of(*id)
            .is_some_and(|uuid| gone.iter().any(|gone| gone.eq_ignore_ascii_case(&uuid)))
    });
    gone.iter()
        .filter_map(|uuid| system.known(uuid))
        .chain(listed)
        .collect()
}

/// The online display with `uuid`, resolved again for every operation.
fn resolve(uuid: &str) -> Option<u32> {
    let uuid = CString::new(uuid).ok()?;
    // SAFETY: a NUL-terminated string; main thread.
    let display = unsafe { muster_monitors_display(uuid.as_ptr()) };
    (display != 0).then_some(display)
}

fn text(bytes: &[u8]) -> Option<String> {
    let text = CStr::from_bytes_until_nul(bytes).ok()?.to_string_lossy();
    (!text.is_empty()).then(|| text.into_owned())
}

fn millimetres(value: f64) -> u32 {
    if value.is_finite() && value > 0.0 {
        value.round().min(f64::from(u32::MAX)) as u32
    } else {
        0
    }
}

/// The DisplayServices level, when it reads as a fraction.
fn native_level(display: u32) -> Option<f32> {
    let mut level = 0.0f32;
    // SAFETY: `level` is a valid float to fill; main thread.
    let read = unsafe { muster_monitors_ds_get(display, &mut level) };
    (read && muster_monitors::valid_level(level)).then_some(level)
}

fn native_read(display: u32) -> Body {
    // SAFETY: plain display call on the main thread.
    if !unsafe { muster_monitors_ds_can(display) } {
        return Body::Refused(Refusal::NoControl);
    }
    match native_level(display) {
        Some(level) => Body::Read(Read::DisplayServices(level)),
        None => Body::Failed(Failure::NoReply),
    }
}

/// Sets a DisplayServices level and, for a commit, reads it back on a
/// timer as [`Method::verify`] says.
fn native_write(out: Output, id: u64, display: u32, level: f32, verify: bool) {
    // SAFETY: plain display calls on the main thread.
    if !unsafe { muster_monitors_ds_can(display) } {
        return out.reply(id, Body::Refused(Refusal::NoControl));
    }
    // SAFETY: as above.
    if !unsafe { muster_monitors_ds_set(display, level) } {
        return out.reply(id, Body::Failed(Failure::WriteFailed));
    }
    if !verify {
        return out.reply(
            id,
            Body::Wrote {
                wrote: Wrote::Applied,
                read: None,
            },
        );
    }
    NativeCheck {
        out,
        id,
        display,
        wanted: level,
        reads_left: Method::DisplayServices.verify().reads,
        last: None,
    }
    .schedule();
}

/// A DisplayServices read-back in progress.
struct NativeCheck {
    out: Output,
    id: u64,
    display: u32,
    wanted: f32,
    reads_left: u8,
    last: Option<f32>,
}

impl NativeCheck {
    fn schedule(self) {
        on_main_after(Method::DisplayServices.verify().interval, move || {
            self.read()
        });
    }

    fn read(mut self) {
        if let Some(level) = native_level(self.display) {
            self.last = Some(level);
            if control::display_services_verified(self.wanted, level) {
                return self.out.reply(
                    self.id,
                    Body::Wrote {
                        wrote: Wrote::Verified,
                        read: Some(Read::DisplayServices(level)),
                    },
                );
            }
        }
        self.reads_left = self.reads_left.saturating_sub(1);
        if self.reads_left > 0 {
            return self.schedule();
        }
        self.out.reply(
            self.id,
            Body::Wrote {
                wrote: Wrote::Unverified,
                read: self.last.map(Read::DisplayServices),
            },
        );
    }
}

/// A display's transfer table.
#[derive(Clone, Debug, PartialEq)]
struct Curve {
    red: Vec<f32>,
    green: Vec<f32>,
    blue: Vec<f32>,
}

/// More entries than any display's table takes.
const MAX_GAMMA_ENTRIES: u32 = 65_536;

impl Curve {
    fn read(display: u32) -> Option<Curve> {
        // SAFETY: plain display call on the main thread.
        let capacity = unsafe { muster_monitors_gamma_capacity(display) };
        if capacity == 0 || capacity > MAX_GAMMA_ENTRIES {
            return None;
        }
        let entries = usize::try_from(capacity).ok()?;
        let mut curve = Curve {
            red: vec![0.0; entries],
            green: vec![0.0; entries],
            blue: vec![0.0; entries],
        };
        let mut count = 0u32;
        // SAFETY: each channel holds `capacity` entries.
        let read = unsafe {
            muster_monitors_gamma_read(
                display,
                curve.red.as_mut_ptr(),
                curve.green.as_mut_ptr(),
                curve.blue.as_mut_ptr(),
                capacity,
                &mut count,
            )
        };
        let count = usize::try_from(count).ok()?;
        if !read || count < 2 || count > entries {
            return None;
        }
        for channel in [&mut curve.red, &mut curve.green, &mut curve.blue] {
            channel.truncate(count);
        }
        Some(curve)
    }

    fn peak(&self) -> f32 {
        self.red
            .iter()
            .chain(&self.green)
            .chain(&self.blue)
            .copied()
            .filter(|value| value.is_finite())
            .fold(0.0, f32::max)
    }

    /// This table's peak as a fraction of `base`'s.
    fn ratio_to(&self, base: &Curve) -> f32 {
        let base = base.peak();
        if base <= 0.0 {
            return 0.0;
        }
        (self.peak() / base).clamp(0.0, 1.0)
    }

    fn scaled(&self, scale: f32) -> Curve {
        let scale = |channel: &[f32]| channel.iter().map(|value| value * scale).collect();
        Curve {
            red: scale(&self.red),
            green: scale(&self.green),
            blue: scale(&self.blue),
        }
    }

    fn write(&self, display: u32) -> bool {
        let Ok(count) = u32::try_from(self.red.len()) else {
            return false;
        };
        if self.green.len() != self.red.len() || self.blue.len() != self.red.len() {
            return false;
        }
        // SAFETY: each channel holds `count` entries; main thread.
        unsafe {
            muster_monitors_gamma_write(
                display,
                self.red.as_ptr(),
                self.green.as_ptr(),
                self.blue.as_ptr(),
                count,
            )
        }
    }
}

// MARK: - DDC/CI

/// How the DDC worker finds a display's channel without a display call.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Route {
    /// The framebuffer's I/O Registry path, when CoreDisplay reports one.
    location: Option<CString>,
    vendor: u32,
    model: u32,
    serial: u32,
    sole_external: bool,
}

/// The display's route, or `None` for the built-in display or without
/// IOAVService. Main thread only.
fn route(display: u32) -> Option<Route> {
    let mut location: [c_char; 512] = [0; 512];
    let (mut vendor, mut model, mut serial, mut sole_external) = (0, 0, 0, false);
    // SAFETY: valid out-pointers; `location` holds its length; main thread.
    let found = unsafe {
        muster_monitors_ddc_route(
            display,
            location.as_mut_ptr(),
            location.len(),
            &mut vendor,
            &mut model,
            &mut serial,
            &mut sole_external,
        )
    };
    if !found {
        return None;
    }
    // SAFETY: the shim NUL-terminates `location` (it writes 0 first).
    let location = unsafe { CStr::from_ptr(location.as_ptr()) };
    Some(Route {
        location: (!location.is_empty()).then(|| location.to_owned()),
        vendor,
        model,
        serial,
        sole_external,
    })
}

/// Opens DDC/CI channels.
trait Bus: Send + Sync + 'static {
    fn open(&self, route: &Route) -> Option<Box<dyn Channel>>;
}

/// One display's DDC/CI channel. Created and used on one worker thread.
trait Channel {
    fn write(&mut self, frame: &[u8]) -> Result<(), i32>;
    fn read(&mut self, buffer: &mut [u8]) -> Result<(), i32>;
}

/// IOAVService I2C.
struct Ioav;

impl Ioav {
    fn handle(route: &Route) -> Option<NonNull<c_void>> {
        let location = route.location.as_ref().map_or(null(), |path| path.as_ptr());
        // SAFETY: `location` is NULL or NUL-terminated; any thread.
        NonNull::new(unsafe {
            muster_monitors_ddc_open(
                location,
                route.vendor,
                route.model,
                route.serial,
                route.sole_external,
            )
        })
    }
}

/// Whether `route` leads to an external AV service proxy, found in the I/O
/// Registry alone: no IOAVService is created and no I2C traffic is sent, so
/// the main thread may ask. Opening the channel is the DDC worker's.
fn ddc_found(route: &Route) -> bool {
    let location = route.location.as_ref().map_or(null(), |path| path.as_ptr());
    // SAFETY: `location` is NULL or NUL-terminated; registry lookups only.
    unsafe {
        muster_monitors_ddc_found(
            location,
            route.vendor,
            route.model,
            route.serial,
            route.sole_external,
        )
    }
}

impl Bus for Ioav {
    fn open(&self, route: &Route) -> Option<Box<dyn Channel>> {
        let handle = Ioav::handle(route)?;
        let mut provider: [c_char; 64] = [0; 64];
        // SAFETY: a live handle; `provider` holds its length.
        let named = unsafe {
            muster_monitors_ddc_provider(handle.as_ptr(), provider.as_mut_ptr(), provider.len())
        };
        // SAFETY: NUL-terminated by the shim (strlcpy), or still zeroed.
        let provider = unsafe { CStr::from_ptr(provider.as_ptr()) }.to_string_lossy();
        let provider = (named && !provider.is_empty()).then_some(provider.as_ref());
        Some(Box::new(IoavChannel {
            handle,
            chip: Chip::for_provider(provider),
        }))
    }
}

struct IoavChannel {
    handle: NonNull<c_void>,
    chip: Chip,
}

fn io_result(code: i32) -> Result<(), i32> {
    if code == 0 { Ok(()) } else { Err(code) }
}

impl Channel for IoavChannel {
    fn write(&mut self, frame: &[u8]) -> Result<(), i32> {
        let length = u32::try_from(frame.len()).map_err(|_| -1)?;
        // SAFETY: a live handle; `frame` holds `length` bytes.
        io_result(unsafe {
            muster_monitors_i2c_write(
                self.handle.as_ptr(),
                u32::from(self.chip.address()),
                u32::from(ddc::HOST_ADDRESS),
                frame.as_ptr(),
                length,
            )
        })
    }

    fn read(&mut self, buffer: &mut [u8]) -> Result<(), i32> {
        let length = u32::try_from(buffer.len()).map_err(|_| -1)?;
        // SAFETY: a live handle; `buffer` holds `length` bytes.
        io_result(unsafe {
            muster_monitors_i2c_read(
                self.handle.as_ptr(),
                u32::from(self.chip.address()),
                u32::from(ddc::HOST_ADDRESS),
                buffer.as_mut_ptr(),
                length,
            )
        })
    }
}

impl Drop for IoavChannel {
    fn drop(&mut self) {
        // SAFETY: a handle from `muster_monitors_ddc_open`, closed once.
        unsafe { muster_monitors_ddc_close(self.handle.as_ptr()) };
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum DdcValue {
    Level(f32),
    Raw(u16),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum DdcWork {
    Read,
    Write { value: DdcValue, verify: bool },
}

impl DdcWork {
    /// The request a record names when the operation ends before a frame.
    fn request(self) -> DdcRequest {
        match self {
            DdcWork::Read => DdcRequest::Get,
            DdcWork::Write {
                value: DdcValue::Raw(raw),
                ..
            } => DdcRequest::Set(raw),
            DdcWork::Write {
                value: DdcValue::Level(_),
                ..
            } => DdcRequest::SetLevel,
        }
    }
}

struct DdcJob {
    id: u64,
    uuid: String,
    route: Route,
    work: DdcWork,
    deadline: Duration,
}

/// Workers abandoned to a wedged I2C call before DDC stops altogether.
const MAX_ABANDONED: usize = 3;

/// The DDC worker, its queue and the watchdog that enforces deadlines.
#[derive(Clone)]
struct Ddc(Arc<DdcShared>);

struct DdcShared {
    state: Mutex<DdcState>,
    changed: Condvar,
    out: Output,
    bus: Arc<dyn Bus>,
}

#[derive(Default)]
struct DdcState {
    queue: VecDeque<DdcJob>,
    running: Option<Running>,
    /// The live worker; an abandoned one exits when its call returns.
    generation: u64,
    /// Displays whose operation passed its deadline and never returned.
    wedged: BTreeSet<String>,
    abandoned: usize,
}

struct Running {
    id: u64,
    uuid: String,
    request: DdcRequest,
    until: Instant,
}

impl Ddc {
    fn start(out: Output, bus: Arc<dyn Bus>) -> Ddc {
        let shared = Arc::new(DdcShared {
            state: Mutex::new(DdcState::default()),
            changed: Condvar::new(),
            out,
            bus,
        });
        spawn_worker(&shared, 0);
        let watched = Arc::clone(&shared);
        if let Err(error) = std::thread::Builder::new()
            .name("monitors-ddc-watchdog".into())
            .spawn(move || watchdog(&watched))
        {
            eprintln!("muster-panel {FLAG}: no DDC watchdog: {error}");
        }
        Ddc(shared)
    }

    /// Queues `job` behind the operations already waiting.
    fn submit(&self, job: DdcJob) {
        let shared = &self.0;
        let mut state = lock(&shared.state);
        if state.wedged.contains(&job.uuid) || state.abandoned >= MAX_ABANDONED {
            drop(state);
            // Refused before any transfer, so nothing for the transaction log.
            return shared.out.reply(job.id, Body::Refused(Refusal::Wedged));
        }
        state.queue.push_back(job);
        shared.changed.notify_all();
    }
}

fn spawn_worker(shared: &Arc<DdcShared>, generation: u64) {
    let worker = Arc::clone(shared);
    if let Err(error) = std::thread::Builder::new()
        .name("monitors-ddc".into())
        .spawn(move || serve_ddc(&worker, generation))
    {
        eprintln!("muster-panel {FLAG}: no DDC worker: {error}");
    }
}

/// The serial DDC worker: one operation at a time, in arrival order.
fn serve_ddc(shared: &DdcShared, generation: u64) {
    let mut channels: HashMap<String, Open> = HashMap::new();
    loop {
        let job = {
            let mut state = lock(&shared.state);
            loop {
                if state.generation != generation {
                    return;
                }
                if let Some(job) = state.queue.pop_front() {
                    state.running = Some(Running {
                        id: job.id,
                        uuid: job.uuid.clone(),
                        request: job.work.request(),
                        until: Instant::now() + job.deadline,
                    });
                    shared.changed.notify_all();
                    break job;
                }
                state = shared
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        let body = run_ddc(shared, &mut channels, &job);
        let mut state = lock(&shared.state);
        let answered_here = state.running.as_ref().is_some_and(|run| run.id == job.id);
        if answered_here {
            state.running = None;
            shared.changed.notify_all();
        }
        let abandoned = state.generation != generation;
        drop(state);
        if answered_here {
            shared.out.reply(job.id, body);
        } else {
            shared.out.transaction(
                &job.uuid,
                Transfer::None,
                job.work.request(),
                DdcResult::Late,
            );
        }
        if abandoned {
            return;
        }
    }
}

/// Answers an operation past its deadline, marks its display wedged and
/// starts a fresh worker for the others.
fn watchdog(shared: &Arc<DdcShared>) {
    let mut state = lock(&shared.state);
    loop {
        let Some(until) = state.running.as_ref().map(|run| run.until) else {
            state = shared
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
            continue;
        };
        let now = Instant::now();
        if now < until {
            state = shared
                .changed
                .wait_timeout(state, until - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            continue;
        }
        let Some(expired) = state.running.take() else {
            continue;
        };
        state.wedged.insert(expired.uuid.clone());
        state.generation += 1;
        state.abandoned += 1;
        let mut refused = Vec::new();
        state.queue.retain(|job| {
            let keep = job.uuid != expired.uuid;
            if !keep {
                refused.push(job.id);
            }
            keep
        });
        if state.abandoned >= MAX_ABANDONED {
            refused.extend(state.queue.drain(..).map(|job| job.id));
        } else {
            spawn_worker(shared, state.generation);
        }
        shared.changed.notify_all();
        drop(state);
        shared.out.transaction(
            &expired.uuid,
            Transfer::None,
            expired.request,
            DdcResult::Deadline,
        );
        shared
            .out
            .reply(expired.id, Body::Failed(Failure::Deadline));
        for id in refused {
            shared.out.reply(id, Body::Refused(Refusal::Wedged));
        }
        state = lock(&shared.state);
    }
}

/// A display's open channel on one worker.
struct Open {
    route: Route,
    channel: Box<dyn Channel>,
    /// The maximum from the last valid reply.
    maximum: Option<u16>,
}

/// One DDC operation, every I2C transaction logged.
fn run_ddc(shared: &DdcShared, channels: &mut HashMap<String, Open>, job: &DdcJob) -> Body {
    let log = Log {
        out: &shared.out,
        uuid: &job.uuid,
    };
    if channels
        .get(&job.uuid)
        .is_some_and(|open| open.route != job.route)
    {
        channels.remove(&job.uuid);
    }
    let open = match channels.entry(job.uuid.clone()) {
        std::collections::hash_map::Entry::Occupied(open) => open.into_mut(),
        std::collections::hash_map::Entry::Vacant(slot) => match shared.bus.open(&job.route) {
            Some(channel) => slot.insert(Open {
                route: job.route.clone(),
                channel,
                maximum: None,
            }),
            None => {
                log.record(Transfer::None, job.work.request(), DdcResult::NoChannel);
                return Body::Failed(match job.work {
                    DdcWork::Read => Failure::NoReply,
                    DdcWork::Write { .. } => Failure::WriteFailed,
                });
            }
        },
    };
    let mut io_failed = false;
    let body = match job.work {
        DdcWork::Read => match read_level(&log, open.channel.as_mut(), &mut io_failed) {
            Ok(reading) => {
                open.maximum = Some(reading.maximum);
                Body::Read(Read::Ddc {
                    current: reading.current,
                    maximum: reading.maximum,
                })
            }
            Err(failure) => Body::Failed(failure),
        },
        DdcWork::Write { value, verify } => {
            let raw = match value {
                DdcValue::Raw(raw) => Ok(raw),
                DdcValue::Level(level) => match open.maximum {
                    Some(maximum) => Ok(ddc::raw_for(level, maximum)),
                    None => {
                        read_level(&log, open.channel.as_mut(), &mut io_failed).map(|reading| {
                            open.maximum = Some(reading.maximum);
                            ddc::raw_for(level, reading.maximum)
                        })
                    }
                },
            };
            match raw {
                Ok(raw) => write_level(&log, open, raw, verify, &mut io_failed),
                Err(failure) => Body::Failed(failure),
            }
        }
    };
    // A waking display replaces its I2C service and the old handle stops
    // answering: open it again next time.
    if io_failed {
        channels.remove(&job.uuid);
    }
    body
}

struct Log<'a> {
    out: &'a Output,
    uuid: &'a str,
}

impl Log<'_> {
    fn record(&self, transfer: Transfer, request: DdcRequest, result: DdcResult) {
        self.out.transaction(self.uuid, transfer, request, result);
    }
}

/// One Get VCP request and its reply.
fn request_reply(
    log: &Log<'_>,
    channel: &mut dyn Channel,
    io_failed: &mut bool,
) -> Result<Reading, Failure> {
    let request = DdcRequest::Get;
    if let Err(code) = channel.write(&ddc::get_request(ddc::LUMINANCE)) {
        *io_failed = true;
        log.record(Transfer::Write, request, DdcResult::Io(code));
        return Err(Failure::NoReply);
    }
    log.record(Transfer::Write, request, DdcResult::Sent);
    std::thread::sleep(ddc::REPLY_DELAY);
    let mut buffer = [0u8; ddc::READ_LEN];
    if let Err(code) = channel.read(&mut buffer) {
        *io_failed = true;
        log.record(Transfer::Read, request, DdcResult::Io(code));
        return Err(Failure::NoReply);
    }
    match ddc::parse_reply(&buffer, ddc::LUMINANCE) {
        Ok(reading) => {
            log.record(
                Transfer::Read,
                request,
                DdcResult::Reply {
                    current: reading.current,
                    maximum: reading.maximum,
                },
            );
            Ok(reading)
        }
        Err(error) => {
            log.record(Transfer::Read, request, DdcResult::BadReply(error.into()));
            Err(Failure::NoReply)
        }
    }
}

/// A read for a row or a run: a second attempt after a short pause.
fn read_level(
    log: &Log<'_>,
    channel: &mut dyn Channel,
    io_failed: &mut bool,
) -> Result<Reading, Failure> {
    let mut failure = Failure::NoReply;
    for attempt in 0..DDC_READ_ATTEMPTS {
        if attempt > 0 {
            std::thread::sleep(DDC_RETRY_GAP);
        }
        match request_reply(log, channel, io_failed) {
            Ok(reading) => return Ok(reading),
            Err(error) => failure = error,
        }
    }
    Err(failure)
}

/// One Set VCP request and, for a commit, the read-backs
/// [`Method::verify`] asks for.
fn write_level(
    log: &Log<'_>,
    open: &mut Open,
    raw: u16,
    verify: bool,
    io_failed: &mut bool,
) -> Body {
    let request = DdcRequest::Set(raw);
    if let Err(code) = open.channel.write(&ddc::set_request(ddc::LUMINANCE, raw)) {
        *io_failed = true;
        log.record(Transfer::Write, request, DdcResult::Io(code));
        return Body::Failed(Failure::WriteFailed);
    }
    log.record(Transfer::Write, request, DdcResult::Sent);
    if !verify {
        return Body::Wrote {
            wrote: Wrote::Applied,
            read: None,
        };
    }
    let check = Method::Ddc.verify();
    let mut last = None;
    for _ in 0..check.reads {
        std::thread::sleep(check.interval);
        if let Ok(reading) = request_reply(log, open.channel.as_mut(), io_failed) {
            open.maximum = Some(reading.maximum);
            last = Some(Read::Ddc {
                current: reading.current,
                maximum: reading.maximum,
            });
            if control::ddc_verified(raw, reading) {
                return Body::Wrote {
                    wrote: Wrote::Verified,
                    read: last,
                };
            }
        }
    }
    Body::Wrote {
        wrote: Wrote::Unverified,
        read: last,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitors_wire::{Line, decode_line};
    use std::ptr::null_mut;
    use std::sync::mpsc;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGGetOnlineDisplayList(capacity: u32, displays: *mut u32, count: *mut u32) -> i32;
    }

    fn online_displays() -> usize {
        let mut displays = [0u32; 32];
        let mut count = 0u32;
        // SAFETY: `displays` holds 32 entries.
        let error = unsafe { CGGetOnlineDisplayList(32, displays.as_mut_ptr(), &mut count) };
        if error == 0 { count as usize } else { 0 }
    }

    extern "C" fn ignore(_: u32, _: u32, _: *mut c_void) {}

    /// Flowbar's `registersForHotplug` (DisplayControllerTests 5): the
    /// callback is registered, a second registration changes nothing, and
    /// it is removed at shutdown.
    #[test]
    fn reconfiguration_callback_registered_once_and_removed() {
        if online_displays() == 0 {
            eprintln!("skipped: no online display, so no window server to register with");
            return;
        }
        // SAFETY: the only test that touches the registration.
        unsafe {
            assert!(muster_monitors_watch(ignore, null_mut()));
            assert_eq!(muster_monitors_watching(), 1);
            assert!(muster_monitors_watch(ignore, null_mut()));
            assert_eq!(muster_monitors_watching(), 1, "registered once");
            muster_monitors_unwatch();
            assert_eq!(muster_monitors_watching(), 0, "removed");
            muster_monitors_unwatch();
            assert_eq!(muster_monitors_watching(), 0);
        }
    }

    const STEADY: &str = "0E000000-0000-4000-8000-0000000000E1";
    const STUCK: &str = "0E000000-0000-4000-8000-0000000000E2";

    fn route(model: u32) -> Route {
        Route {
            location: None,
            vendor: 1,
            model,
            serial: 0,
            sole_external: false,
        }
    }

    /// A display's reply to Get VCP 0x10: `current` of `maximum`.
    fn reply_frame(current: u16, maximum: u16) -> [u8; 11] {
        let [max_hi, max_lo] = maximum.to_be_bytes();
        let [cur_hi, cur_lo] = current.to_be_bytes();
        let mut frame = [
            0x6E, 0x88, 0x02, 0x00, 0x10, 0x00, max_hi, max_lo, cur_hi, cur_lo, 0,
        ];
        frame[10] = frame[..10].iter().fold(0x50, |check, byte| check ^ byte);
        frame
    }

    /// Model 1 answers like a display at `current` of 100 that keeps what it
    /// is set to; model 2 never returns from its first write until released.
    struct FakeBus {
        current: Arc<Mutex<u16>>,
        stuck: Mutex<Option<mpsc::Receiver<()>>>,
    }

    struct FakeChannel {
        current: Arc<Mutex<u16>>,
        stuck: Option<mpsc::Receiver<()>>,
    }

    impl Bus for FakeBus {
        fn open(&self, route: &Route) -> Option<Box<dyn Channel>> {
            let stuck = match route.model {
                1 => None,
                2 => Some(lock(&self.stuck).take()?),
                _ => return None,
            };
            Some(Box::new(FakeChannel {
                current: Arc::clone(&self.current),
                stuck,
            }))
        }
    }

    impl Channel for FakeChannel {
        fn write(&mut self, frame: &[u8]) -> Result<(), i32> {
            if let Some(release) = self.stuck.take() {
                let _ = release.recv();
                return Err(-1);
            }
            if frame.len() == 6 && frame[1] == 0x03 {
                *lock(&self.current) = u16::from_be_bytes([frame[3], frame[4]]);
            }
            Ok(())
        }

        fn read(&mut self, buffer: &mut [u8]) -> Result<(), i32> {
            buffer[..11].copy_from_slice(&reply_frame(*lock(&self.current), 100));
            Ok(())
        }
    }

    fn collecting() -> (Output, mpsc::Receiver<Line>) {
        let (send, receive) = mpsc::channel();
        let send = Mutex::new(send);
        let out = Output(Arc::new(move |line: &[u8]| {
            let line = decode_line(std::str::from_utf8(line).unwrap()).unwrap();
            let _ = lock(&send).send(line);
        }));
        (out, receive)
    }

    fn job(id: u64, uuid: &str, model: u32, work: DdcWork, deadline: Duration) -> DdcJob {
        DdcJob {
            id,
            uuid: uuid.into(),
            route: route(model),
            work,
            deadline,
        }
    }

    /// Lines until the reply to `id`; the DDC records seen on the way.
    fn reply_to(lines: &mpsc::Receiver<Line>, id: u64) -> (Body, Vec<DdcRecord>) {
        let mut records = Vec::new();
        loop {
            match lines.recv_timeout(Duration::from_secs(10)).unwrap() {
                Line::Reply(reply) if reply.id == id => return (reply.body, records),
                Line::Event(EventLine {
                    event: Event::Ddc(record),
                }) => records.push(record),
                _ => {}
            }
        }
    }

    #[test]
    fn ddc_writes_verify_by_reading_back_and_log_every_transaction() {
        let (out, lines) = collecting();
        let bus = FakeBus {
            current: Arc::new(Mutex::new(40)),
            stuck: Mutex::new(None),
        };
        let ddc = Ddc::start(out, Arc::new(bus));
        let long = Duration::from_secs(5);
        ddc.submit(job(1, STEADY, 1, DdcWork::Read, long));
        let (body, records) = reply_to(&lines, 1);
        assert_eq!(
            body,
            Body::Read(Read::Ddc {
                current: 40,
                maximum: 100
            })
        );
        let transfers: Vec<_> = records.iter().map(|r| (r.transfer, r.request)).collect();
        assert_eq!(
            transfers,
            [
                (Transfer::Write, DdcRequest::Get),
                (Transfer::Read, DdcRequest::Get)
            ]
        );
        assert!(records.iter().all(|r| r.uuid == STEADY && r.unix_ms > 0));

        // A level becomes the raw value for the maximum just read, and the
        // read-back verifies it.
        let write = DdcWork::Write {
            value: DdcValue::Level(0.25),
            verify: true,
        };
        ddc.submit(job(2, STEADY, 1, write, long));
        let (body, records) = reply_to(&lines, 2);
        assert_eq!(
            body,
            Body::Wrote {
                wrote: Wrote::Verified,
                read: Some(Read::Ddc {
                    current: 25,
                    maximum: 100
                })
            }
        );
        assert_eq!(records[0].request, DdcRequest::Set(25));
        assert_eq!(
            records.len(),
            3,
            "the set, then one read-back request and reply"
        );

        // A display with no channel fails without any transfer.
        ddc.submit(job(3, STEADY, 9, DdcWork::Read, long));
        let (body, records) = reply_to(&lines, 3);
        assert_eq!(body, Body::Failed(Failure::NoReply));
        assert_eq!(records[0].result, DdcResult::NoChannel);
    }

    #[test]
    fn a_ddc_operation_past_its_deadline_wedges_only_its_display() {
        let (out, lines) = collecting();
        let (release, stuck) = mpsc::channel();
        let bus = FakeBus {
            current: Arc::new(Mutex::new(70)),
            stuck: Mutex::new(Some(stuck)),
        };
        let ddc = Ddc::start(out, Arc::new(bus));
        let started = Instant::now();
        let set = DdcWork::Write {
            value: DdcValue::Raw(10),
            verify: true,
        };
        ddc.submit(job(1, STUCK, 2, set, Duration::from_millis(300)));
        // Queued behind the stuck write, on another display.
        ddc.submit(job(2, STEADY, 1, DdcWork::Read, Duration::from_secs(5)));
        ddc.submit(job(3, STUCK, 2, DdcWork::Read, Duration::from_secs(5)));

        let mut answers = BTreeMap::new();
        let mut records = Vec::new();
        while answers.len() < 3 {
            match lines.recv_timeout(Duration::from_secs(10)).unwrap() {
                Line::Reply(reply) => {
                    answers.insert(reply.id, (reply.body, started.elapsed()));
                }
                Line::Event(EventLine {
                    event: Event::Ddc(record),
                }) => records.push(record),
                Line::Event(_) => {}
            }
        }
        let (body, at) = &answers[&1];
        assert_eq!(*body, Body::Failed(Failure::Deadline));
        assert!(*at >= Duration::from_millis(300) && *at < Duration::from_secs(3));
        assert_eq!(
            answers[&3].0,
            Body::Refused(Refusal::Wedged),
            "the wedged display gets no more DDC"
        );
        assert_eq!(
            answers[&2].0,
            Body::Read(Read::Ddc {
                current: 70,
                maximum: 100
            }),
            "a fresh worker serves the other display"
        );
        assert!(
            records
                .iter()
                .any(|r| r.uuid == STUCK && r.result == DdcResult::Deadline)
        );

        // New requests for the wedged display are refused at once.
        ddc.submit(job(4, STUCK, 2, DdcWork::Read, Duration::from_secs(5)));
        assert_eq!(reply_to(&lines, 4).0, Body::Refused(Refusal::Wedged));

        // When the stuck call finally returns, its result is dropped.
        release.send(()).unwrap();
        loop {
            if let Line::Event(EventLine {
                event: Event::Ddc(record),
            }) = lines.recv_timeout(Duration::from_secs(10)).unwrap()
                && record.result == DdcResult::Late
            {
                assert_eq!(record.uuid, STUCK);
                break;
            }
        }
    }

    const LEFT: &str = "0C000000-0000-4000-8000-0000000000C1";
    const RIGHT: &str = "0C000000-0000-4000-8000-0000000000C2";
    const THIRD: &str = "0C000000-0000-4000-8000-0000000000C3";

    /// Displays by ID and UUID, which are active, and every configuration
    /// call made. Nothing here reaches a real display. A UUID resolves
    /// whatever its case, as `CFUUIDCreateFromString` parses it.
    struct FakeDisplays {
        available: bool,
        /// (id, uuid, online)
        known: Vec<(u32, &'static str, bool)>,
        active: Vec<u32>,
        /// IDs whose UUID cannot be read.
        unnamed: Vec<u32>,
        /// UUIDs that no longer resolve to an ID.
        unresolved: Vec<&'static str>,
        fail: Option<(ConfigurationStep, i32)>,
        calls: std::cell::RefCell<Vec<(u32, bool)>>,
    }

    impl FakeDisplays {
        fn new(known: Vec<(u32, &'static str, bool)>, active: Vec<u32>) -> FakeDisplays {
            FakeDisplays {
                available: true,
                known,
                active,
                unnamed: Vec::new(),
                unresolved: Vec::new(),
                fail: None,
                calls: std::cell::RefCell::new(Vec::new()),
            }
        }

        fn find(&self, uuid: &str, online_only: bool) -> Option<u32> {
            if self
                .unresolved
                .iter()
                .any(|gone| gone.eq_ignore_ascii_case(uuid))
            {
                return None;
            }
            self.known
                .iter()
                .find(|(_, known, online)| {
                    known.eq_ignore_ascii_case(uuid) && (*online || !online_only)
                })
                .map(|(id, ..)| *id)
        }

        fn calls(&self) -> Vec<(u32, bool)> {
            self.calls.borrow().clone()
        }
    }

    impl Configurator for FakeDisplays {
        fn available(&self) -> bool {
            self.available
        }
        fn active(&self) -> Vec<u32> {
            self.active.clone()
        }
        fn uuid_of(&self, display: u32) -> Option<String> {
            if self.unnamed.contains(&display) {
                return None;
            }
            self.known
                .iter()
                .find(|(id, ..)| *id == display)
                .map(|(_, uuid, _)| (*uuid).to_owned())
        }
        fn online(&self, uuid: &str) -> Option<u32> {
            self.find(uuid, true)
        }
        fn known(&self, uuid: &str) -> Option<u32> {
            self.find(uuid, false)
        }
        fn configure(&self, display: u32, enabled: bool) -> Result<(), (ConfigurationStep, i32)> {
            self.calls.borrow_mut().push((display, enabled));
            self.fail.map_or(Ok(()), Err)
        }
    }

    fn disconnecting(uuid: &str, gone: &[&str]) -> Configuration {
        Configuration {
            uuid: uuid.into(),
            enabled: false,
            last_id: 0,
            gone: gone.iter().map(|uuid| (*uuid).to_owned()).collect(),
            recover: false,
        }
    }

    fn recovering(uuid: &str, last_id: u32) -> Configuration {
        Configuration {
            uuid: uuid.into(),
            enabled: true,
            last_id,
            gone: Vec::new(),
            recover: true,
        }
    }

    /// Flowbar's DisplayDisconnect tests 2 and 3, against the list the
    /// helper reads just before the call: the last active display is
    /// refused and no call is made; a display musterd already disconnected
    /// counts as gone even while it is still listed active.
    #[test]
    fn the_guard_rereads_the_active_list_before_the_call() {
        let two = FakeDisplays::new(vec![(1, LEFT, true), (2, RIGHT, true)], vec![1, 2]);
        assert_eq!(
            configure(&two, &disconnecting(RIGHT, &[LEFT])),
            Body::Refused(Refusal::LastDisplay)
        );
        assert_eq!(two.calls(), [], "no call when nothing would stay");
        assert_eq!(
            configure(&two, &disconnecting(RIGHT, &[])),
            Body::Configured { display: 2 }
        );
        assert_eq!(two.calls(), [(2, false)]);

        let lone = FakeDisplays::new(vec![(1, LEFT, true), (2, RIGHT, true)], vec![1]);
        assert_eq!(
            configure(&lone, &disconnecting(LEFT, &[])),
            Body::Refused(Refusal::LastDisplay),
            "an online display that is not active does not stay"
        );
        // Not active itself: removing it leaves whatever is.
        assert_eq!(
            configure(&lone, &disconnecting(RIGHT, &[])),
            Body::Configured { display: 2 }
        );
        // An active display with no UUID still stays.
        let unnamed = FakeDisplays::new(vec![(1, LEFT, true)], vec![1, 9]);
        assert_eq!(
            configure(&unnamed, &disconnecting(LEFT, &[])),
            Body::Configured { display: 1 }
        );
        assert_eq!(
            configure(&unnamed, &disconnecting(THIRD, &[])),
            Body::Refused(Refusal::UnknownDisplay)
        );
        assert_eq!(unnamed.calls(), [(1, false)]);
    }

    /// The guard compares display IDs: a UUID sent in lower case, or a
    /// display whose UUID cannot be read, never makes the display being
    /// removed count as one that stays. A display musterd already
    /// disconnected counts as gone in any case, and also when its UUID no
    /// longer resolves while it is still listed active.
    #[test]
    fn the_guard_compares_display_ids_not_uuid_text() {
        let lower_left = LEFT.to_ascii_lowercase();
        let lone = FakeDisplays::new(vec![(1, LEFT, true)], vec![1]);
        assert_eq!(
            configure(&lone, &disconnecting(&lower_left, &[])),
            Body::Refused(Refusal::LastDisplay)
        );
        let mut unreadable = FakeDisplays::new(vec![(1, LEFT, true)], vec![1]);
        unreadable.unnamed = vec![1];
        assert_eq!(
            configure(&unreadable, &disconnecting(LEFT, &[])),
            Body::Refused(Refusal::LastDisplay)
        );
        assert_eq!(lone.calls(), []);
        assert_eq!(unreadable.calls(), []);

        let two = FakeDisplays::new(vec![(1, LEFT, true), (2, RIGHT, true)], vec![1, 2]);
        assert_eq!(
            configure(&two, &disconnecting(RIGHT, &[lower_left.as_str()])),
            Body::Refused(Refusal::LastDisplay)
        );
        let mut stale = FakeDisplays::new(vec![(1, LEFT, true), (2, RIGHT, true)], vec![1, 2]);
        stale.unresolved = vec![LEFT];
        assert_eq!(
            configure(&stale, &disconnecting(RIGHT, &[LEFT])),
            Body::Refused(Refusal::LastDisplay)
        );
        assert_eq!(two.calls(), []);
        assert_eq!(stale.calls(), []);
        // A lower-case request for a display that may go resolves to it.
        assert_eq!(
            configure(&two, &disconnecting(&RIGHT.to_ascii_lowercase(), &[])),
            Body::Configured { display: 2 }
        );
        assert_eq!(two.calls(), [(2, false)]);
    }

    #[test]
    fn a_reconnect_finds_the_display_by_uuid_then_by_its_last_id() {
        let connecting = |uuid: &str, last_id| Configuration {
            uuid: uuid.into(),
            enabled: true,
            last_id,
            gone: Vec::new(),
            recover: false,
        };
        // Known by UUID though offline; no guard for a reconnect.
        let known = FakeDisplays::new(vec![(1, LEFT, true), (5, RIGHT, false)], vec![1]);
        assert_eq!(
            configure(&known, &connecting(RIGHT, 2)),
            Body::Configured { display: 5 }
        );
        // The UUID no longer resolves: its last ID, unless another display
        // has it now.
        let forgotten = FakeDisplays::new(vec![(1, LEFT, true)], vec![1]);
        assert_eq!(
            configure(&forgotten, &connecting(RIGHT, 7)),
            Body::Configured { display: 7 }
        );
        assert_eq!(
            configure(&forgotten, &connecting(RIGHT, 1)),
            Body::Refused(Refusal::UnknownDisplay)
        );
        assert_eq!(
            configure(&forgotten, &connecting(RIGHT, 0)),
            Body::Refused(Refusal::UnknownDisplay)
        );
        assert_eq!(known.calls(), [(5, true)]);
        assert_eq!(forgotten.calls(), [(7, true)]);

        // Back already (a disconnect that never happened): no call.
        let back = FakeDisplays::new(vec![(1, LEFT, true), (2, RIGHT, true)], vec![1, 2]);
        assert_eq!(
            configure(&back, &connecting(RIGHT, 2)),
            Body::Configured { display: 2 }
        );
        assert_eq!(back.calls(), []);
    }

    /// ADR 0017: a recovery's reconnect reads the active IDs again in the
    /// same turn as the call and makes no call while any display is active:
    /// one musterd listed, one plugged back since, or one with no readable
    /// UUID. A person's reconnect is not held back.
    #[test]
    fn a_recovery_reconnect_is_refused_while_any_display_is_active() {
        // The built-in display (1) is disconnected; another is active.
        let replugged = FakeDisplays::new(vec![(1, LEFT, true), (2, RIGHT, true)], vec![2]);
        assert_eq!(
            configure(&replugged, &recovering(LEFT, 1)),
            Body::Refused(Refusal::DisplayActive)
        );
        // An active display whose UUID cannot be read.
        let mut unnamed = FakeDisplays::new(vec![(1, LEFT, true), (9, THIRD, true)], vec![9]);
        unnamed.unnamed = vec![9];
        assert_eq!(
            configure(&unnamed, &recovering(LEFT, 1)),
            Body::Refused(Refusal::DisplayActive)
        );
        // Also when the display to bring back no longer resolves.
        let gone = FakeDisplays::new(vec![(2, RIGHT, true)], vec![2]);
        assert_eq!(
            configure(&gone, &recovering(LEFT, 0)),
            Body::Refused(Refusal::DisplayActive)
        );
        assert_eq!(replugged.calls(), []);
        assert_eq!(unnamed.calls(), []);
        assert_eq!(gone.calls(), []);
        // A person's reconnect is made whatever else is active.
        let mut person = recovering(LEFT, 1);
        person.recover = false;
        assert_eq!(
            configure(&replugged, &person),
            Body::Configured { display: 1 }
        );
        assert_eq!(replugged.calls(), [(1, true)]);
    }

    /// ADR 0017: with no display active the recovery's call is made, found
    /// by UUID or by its last ID; a display active already is answered with
    /// no call, and one that cannot be found is unknown.
    #[test]
    fn a_recovery_reconnect_runs_with_no_display_active() {
        let dark = FakeDisplays::new(vec![(1, LEFT, true), (2, RIGHT, false)], vec![]);
        assert_eq!(
            configure(&dark, &recovering(LEFT, 1)),
            Body::Configured { display: 1 }
        );
        let mut forgotten = FakeDisplays::new(vec![(1, LEFT, false)], vec![]);
        forgotten.unresolved = vec![LEFT];
        assert_eq!(
            configure(&forgotten, &recovering(LEFT, 1)),
            Body::Configured { display: 1 }
        );
        assert_eq!(
            configure(&forgotten, &recovering(LEFT, 0)),
            Body::Refused(Refusal::UnknownDisplay)
        );
        assert_eq!(dark.calls(), [(1, true)]);
        assert_eq!(forgotten.calls(), [(1, true)]);
        // Back by itself since musterd's list: no call.
        let back = FakeDisplays::new(vec![(1, LEFT, true)], vec![1]);
        assert_eq!(
            configure(&back, &recovering(LEFT, 1)),
            Body::Configured { display: 1 }
        );
        assert_eq!(back.calls(), []);
        let mut failing = FakeDisplays::new(vec![(1, LEFT, true)], vec![]);
        failing.fail = Some((ConfigurationStep::Enable, 1001));
        assert_eq!(
            configure(&failing, &recovering(LEFT, 1)),
            Body::NotConfigured {
                step: ConfigurationStep::Enable,
                error: 1001
            }
        );
    }

    #[test]
    fn a_missing_or_failing_configuration_call_is_reported() {
        let mut missing = FakeDisplays::new(vec![(1, LEFT, true), (2, RIGHT, true)], vec![1, 2]);
        missing.available = false;
        assert_eq!(
            configure(&missing, &disconnecting(RIGHT, &[])),
            Body::Refused(Refusal::NoControl)
        );
        assert_eq!(missing.calls(), []);

        let mut failing = FakeDisplays::new(vec![(1, LEFT, true), (2, RIGHT, true)], vec![1, 2]);
        failing.fail = Some((ConfigurationStep::Enable, 1001));
        assert_eq!(
            configure(&failing, &disconnecting(RIGHT, &[])),
            Body::NotConfigured {
                step: ConfigurationStep::Enable,
                error: 1001
            }
        );
    }

    #[test]
    fn gamma_ratios_follow_the_scaled_table() {
        let base = Curve {
            red: vec![0.0, 0.5, 0.9],
            green: vec![0.0, 0.4, 0.8],
            blue: vec![0.0, 0.45, 0.85],
        };
        assert_eq!(base.peak(), 0.9);
        let dimmed = base.scaled(0.25);
        assert!((dimmed.ratio_to(&base) - 0.25).abs() < 1e-6);
        assert!(control::gamma_verified(0.25, dimmed.ratio_to(&base)));
        assert_eq!(base.scaled(0.0).ratio_to(&base), 0.0);
        let black = base.scaled(0.0);
        assert_eq!(base.ratio_to(&black), 0.0, "a black base measures nothing");
    }
}
