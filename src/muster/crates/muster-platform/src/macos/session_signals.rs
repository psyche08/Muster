//! Session signals (ADR 0427): system sleep and wake, screen lock and unlock,
//! the screens sleeping and waking, the session leaving and returning to the
//! console (fast user switching), and the console login finishing.
//!
//! Everything runs on one thread of its own with a `CFRunLoop`, never on
//! musterd's main thread, which serves the window server (ADR 0164):
//!
//! - the IOKit system power port (`IORegisterForSystemPower`), whose
//!   notification port source sits on that run loop;
//! - a timer about every 250 ms that reads [`super::lock::session_state`] and
//!   `CGDisplayIsAsleep` and reports the edges between two readings. This
//!   poll is the source of truth for lock, login, console and screens:
//!   distributed and `NSWorkspace` notifications arrive only on a main run
//!   loop, and not at all when musterd runs outside the app bundle;
//! - `notify_register_dispatch` for `kCGNotifyGUISessionUserChanged` and
//!   `kCGNotifyGUIConsoleSessionChanged`. They report nothing themselves:
//!   each one makes the poll run at once, so login and console edges do not
//!   wait for the timer.
//!
//! Power messages are acknowledged by these rules:
//!
//! - `kIOMessageCanSystemSleep` (idle sleep asks first) is allowed at once
//!   with `IOAllowPowerChange`. musterd never calls `IOCancelPowerChange`: it
//!   does not veto idle sleep.
//! - `kIOMessageSystemWillSleep` is allowed after the registered will-sleep
//!   hooks return, waiting at most [`WILL_SLEEP_BOUND`]; with no hooks, right
//!   after the signal is reported.
//! - `kIOMessageSystemWillNotSleep`, `kIOMessageSystemWillPowerOn` and
//!   `kIOMessageSystemHasPoweredOn` are not acknowledged: IOKit expects no
//!   answer to them.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use core_foundation::base::TCFType;
use core_foundation::runloop::{CFRunLoop, CFRunLoopSource, CFRunLoopTimer};
use core_foundation_sys::base::kCFAllocatorDefault;
use core_foundation_sys::date::CFAbsoluteTimeGetCurrent;
use core_foundation_sys::runloop::{
    CFRunLoopAddSource, CFRunLoopGetCurrent, CFRunLoopSourceContext, CFRunLoopSourceCreate,
    CFRunLoopSourceInvalidate, CFRunLoopSourceRef, CFRunLoopSourceSignal, CFRunLoopTimerContext,
    CFRunLoopTimerInvalidate, CFRunLoopTimerRef, CFRunLoopTimerSetTolerance, CFRunLoopWakeUp,
    kCFRunLoopDefaultMode,
};
use core_foundation_sys::string::CFStringRef;

use super::lock::{SessionState, session_state};

/// How often the session and the screens are read.
pub const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// The longest a will-sleep acknowledgement waits for the will-sleep hooks.
/// IOKit lets a client take up to 30 s, but a sleep that waits on musterd is
/// a lid that does not go dark.
pub const WILL_SLEEP_BOUND: Duration = Duration::from_secs(1);

/// One change the signals thread reports, in the order it saw them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Signal {
    /// `kIOMessageSystemWillSleep`: the system is going to sleep.
    WillSleep,
    /// `kIOMessageSystemWillNotSleep`: an idle sleep that was asked about
    /// will not happen.
    SleepCancelled,
    /// `kIOMessageSystemWillPowerOn`: early in a wake, before most devices.
    WillPowerOn,
    /// `kIOMessageSystemHasPoweredOn`: the system and its devices are awake.
    DidWake,
    /// The session's screen lock came on.
    ScreenLocked,
    /// The session's screen lock went off.
    ScreenUnlocked,
    /// Every online display is asleep.
    ScreensDidSleep,
    /// Some online display is awake again.
    ScreensDidWake,
    /// The session left the console (another user switched in).
    SessionResignedActive,
    /// The session is on the console again.
    SessionBecameActive,
    /// The console login finished.
    LoginDone,
    /// The session no longer reports a finished login (logging out).
    LoginEnded,
}

impl Signal {
    /// A stable token for logs.
    pub fn name(self) -> &'static str {
        match self {
            Self::WillSleep => "will-sleep",
            Self::SleepCancelled => "sleep-cancelled",
            Self::WillPowerOn => "will-power-on",
            Self::DidWake => "did-wake",
            Self::ScreenLocked => "screen-locked",
            Self::ScreenUnlocked => "screen-unlocked",
            Self::ScreensDidSleep => "screens-did-sleep",
            Self::ScreensDidWake => "screens-did-wake",
            Self::SessionResignedActive => "session-resigned-active",
            Self::SessionBecameActive => "session-became-active",
            Self::LoginDone => "login-done",
            Self::LoginEnded => "login-ended",
        }
    }
}

/// One reading of the session and the screens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Observed {
    pub on_console: bool,
    pub login_done: bool,
    pub screen_locked: bool,
    pub screens_asleep: bool,
}

impl Observed {
    /// A session that cannot be read counts as off the console, not logged
    /// in and locked, as [`super::lock::MacPlatform`] reads it.
    pub fn new(session: Option<SessionState>, screens_asleep: bool) -> Self {
        let session = session.unwrap_or(SessionState {
            on_console: false,
            login_done: false,
            screen_locked: true,
        });
        Self {
            on_console: session.on_console,
            login_done: session.login_done,
            screen_locked: session.screen_locked,
            screens_asleep,
        }
    }
}

/// Turns successive readings into edges. The first reading is the baseline
/// and reports nothing. Edges that one reading shows together are reported
/// in the order console, login, lock, screens.
#[derive(Debug, Default)]
struct Edges {
    last: Option<Observed>,
}

impl Edges {
    fn observe(&mut self, now: Observed) -> Vec<Signal> {
        let Some(before) = self.last.replace(now) else {
            return Vec::new();
        };
        let mut edges = Vec::new();
        let mut edge = |was: bool, is: bool, rose: Signal, fell: Signal| {
            if was != is {
                edges.push(if is { rose } else { fell });
            }
        };
        edge(
            before.on_console,
            now.on_console,
            Signal::SessionBecameActive,
            Signal::SessionResignedActive,
        );
        edge(
            before.login_done,
            now.login_done,
            Signal::LoginDone,
            Signal::LoginEnded,
        );
        edge(
            before.screen_locked,
            now.screen_locked,
            Signal::ScreenLocked,
            Signal::ScreenUnlocked,
        );
        edge(
            before.screens_asleep,
            now.screens_asleep,
            Signal::ScreensDidSleep,
            Signal::ScreensDidWake,
        );
        edges
    }
}

// IOKit's system power messages, `iokit_common_msg(n)` in <IOKit/IOMessage.h>.
const CAN_SYSTEM_SLEEP: u32 = 0xE000_0270;
const SYSTEM_WILL_SLEEP: u32 = 0xE000_0280;
const SYSTEM_WILL_NOT_SLEEP: u32 = 0xE000_0290;
const SYSTEM_HAS_POWERED_ON: u32 = 0xE000_0300;
const SYSTEM_WILL_POWER_ON: u32 = 0xE000_0320;

/// How a power message is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ack {
    /// `IOAllowPowerChange` at once.
    Now,
    /// `IOAllowPowerChange` after the will-sleep hooks, bounded.
    AfterHooks,
    /// No answer: IOKit expects none.
    Never,
}

/// What a system power message means and how it is answered.
fn power_message(message: u32) -> (Option<Signal>, Ack) {
    match message {
        CAN_SYSTEM_SLEEP => (None, Ack::Now),
        SYSTEM_WILL_SLEEP => (Some(Signal::WillSleep), Ack::AfterHooks),
        SYSTEM_WILL_NOT_SLEEP => (Some(Signal::SleepCancelled), Ack::Never),
        SYSTEM_WILL_POWER_ON => (Some(Signal::WillPowerOn), Ack::Never),
        SYSTEM_HAS_POWERED_ON => (Some(Signal::DidWake), Ack::Never),
        _ => (None, Ack::Never),
    }
}

/// Receives every signal, on the signals thread; it must return promptly.
type Sink = Arc<dyn Fn(Signal) + Send + Sync>;
type Hook = Arc<dyn Fn() + Send + Sync>;

/// A registered will-sleep hook, for [`SessionSignals::remove_will_sleep_hook`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WillSleepHook(u64);

#[derive(Default)]
struct HookList {
    next: u64,
    hooks: Vec<(u64, Hook)>,
}

#[derive(Clone, Default)]
struct Hooks(Arc<Mutex<HookList>>);

impl Hooks {
    fn add(&self, hook: Hook) -> WillSleepHook {
        let mut list = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        list.next += 1;
        let id = list.next;
        list.hooks.push((id, hook));
        WillSleepHook(id)
    }

    fn remove(&self, hook: WillSleepHook) {
        let mut list = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        list.hooks.retain(|(id, _)| *id != hook.0);
    }

    /// Runs every hook in the order they were added, on a thread of its own,
    /// and waits at most `bound`. `true` when they all returned in time. A
    /// hook that overruns keeps running; the sleep does not wait for it.
    fn run(&self, bound: Duration) -> bool {
        let hooks: Vec<Hook> = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hooks
            .iter()
            .map(|(_, hook)| hook.clone())
            .collect();
        if hooks.is_empty() {
            return true;
        }
        let (done, finished) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("muster-will-sleep".into())
            .spawn(move || {
                for hook in hooks {
                    guarded("a will-sleep hook", || hook());
                }
                let _ = done.send(());
            });
        match spawned {
            Ok(_) => finished.recv_timeout(bound).is_ok(),
            Err(error) => {
                log::warn!("session signals: cannot run the will-sleep hooks: {error}");
                false
            }
        }
    }
}

/// The power half of the signals thread: reports a power message and answers
/// it by the rules in the module documentation.
struct Power {
    sink: Sink,
    hooks: Hooks,
    bound: Duration,
}

impl Power {
    /// `allow` is `IOAllowPowerChange` for this registration. Nothing here
    /// can cancel a power change.
    fn handle(&self, message: u32, notification: isize, allow: &dyn Fn(isize)) {
        let (signal, ack) = power_message(message);
        if let Some(signal) = signal {
            (self.sink)(signal);
        }
        match ack {
            Ack::Now => {
                log::debug!("session signals: idle sleep asked; allowed");
                allow(notification);
            }
            Ack::AfterHooks => {
                if !self.hooks.run(self.bound) {
                    log::warn!(
                        "session signals: will-sleep hooks did not return within {:?}; allowing the sleep",
                        self.bound
                    );
                }
                allow(notification);
            }
            Ack::Never => {}
        }
    }
}

/// Makes the signals thread poll at once. Callable from any thread.
#[derive(Clone)]
struct Nudge(Arc<NudgeTarget>);

struct NudgeTarget {
    source: CFRunLoopSource,
    run_loop: CFRunLoop,
}

// SAFETY: both are retained Core Foundation objects, and the only calls made
// through them, `CFRunLoopSourceSignal` and `CFRunLoopWakeUp`, are the ones
// Core Foundation documents for signalling a run loop from another thread.
unsafe impl Send for NudgeTarget {}
unsafe impl Sync for NudgeTarget {}

impl Nudge {
    fn poke(&self) {
        // SAFETY: retained, so both objects are live; see `NudgeTarget`.
        unsafe {
            CFRunLoopSourceSignal(self.0.source.as_concrete_TypeRef());
            CFRunLoopWakeUp(self.0.run_loop.as_concrete_TypeRef());
        }
    }
}

/// What the signals thread asks of the system. [`MacOs`] is the real one;
/// tests inject their own. Every method runs on the signals thread.
trait Os: Send + 'static {
    /// Registers for system power messages on this thread's run loop; each
    /// message goes to `power`.
    fn register_power(&mut self, power: Arc<Power>) -> Result<(), String>;
    /// Undoes `register_power`, after the run loop stopped.
    fn deregister_power(&mut self);
    /// Asks to hear of login and console changes, each of which calls
    /// `nudge` (from any thread).
    fn watch_session(&mut self, nudge: Nudge) -> Result<(), String>;
    /// Undoes `watch_session`; no `nudge` call starts after it returns.
    fn unwatch_session(&mut self);
    /// One reading of the session and the screens.
    fn read(&mut self) -> Observed;
}

#[derive(Clone, Copy, Debug)]
struct Options {
    interval: Duration,
    will_sleep_bound: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            interval: POLL_INTERVAL,
            will_sleep_bound: WILL_SLEEP_BOUND,
        }
    }
}

/// The signals thread's own state, reached from the run loop's callbacks.
struct Loop {
    os: Box<dyn Os>,
    sink: Sink,
    edges: Edges,
    current: Arc<Mutex<Option<Observed>>>,
    stop: Arc<AtomicBool>,
}

impl Loop {
    fn poll(&mut self) {
        if self.stop.load(Ordering::Acquire) {
            CFRunLoop::get_current().stop();
            return;
        }
        let now = self.os.read();
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) = Some(now);
        for signal in self.edges.observe(now) {
            (self.sink)(signal);
        }
    }
}

/// Runs `f` and keeps a panic from unwinding into the C caller.
fn guarded(what: &str, f: impl FnOnce()) {
    if std::panic::catch_unwind(AssertUnwindSafe(f)).is_err() {
        log::error!("session signals: {what} panicked");
    }
}

extern "C" fn timer_fired(_timer: CFRunLoopTimerRef, info: *mut c_void) {
    // SAFETY: `info` is the thread's `Loop`, alive until after the timer is
    // invalidated; run loop callbacks on one thread never overlap.
    guarded("the poll", || unsafe { &mut *info.cast::<Loop>() }.poll());
}

extern "C" fn nudged(info: *const c_void) {
    // SAFETY: as in `timer_fired`; the source is invalidated before the
    // `Loop` is freed.
    guarded("the poll", || {
        unsafe { &mut *info.cast_mut().cast::<Loop>() }.poll()
    });
}

/// What the starting thread needs to stop the signals thread.
struct Started {
    run_loop: CFRunLoop,
    nudge: Nudge,
}

fn mode() -> CFStringRef {
    // SAFETY: an immutable constant exported by Core Foundation.
    unsafe { kCFRunLoopDefaultMode }
}

/// The body of the signals thread.
fn run(
    os: Box<dyn Os>,
    sink: Sink,
    hooks: Hooks,
    options: Options,
    current: Arc<Mutex<Option<Observed>>>,
    stop: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<Started, String>>,
) {
    let run_loop = CFRunLoop::get_current();
    let power = Arc::new(Power {
        sink: sink.clone(),
        hooks,
        bound: options.will_sleep_bound,
    });
    // Every access below goes through this pointer, which the callbacks
    // share. It is freed at the end, once they can no longer run.
    //
    // SAFETY (for each `&mut *state` and `&*state` below): `state` is live
    // until the `Box::from_raw` at the end, and only this thread touches it,
    // one call at a time.
    let state = Box::into_raw(Box::new(Loop {
        os,
        sink,
        edges: Edges::default(),
        current,
        stop,
    }));
    if let Err(error) = unsafe { &mut *state }.os.register_power(power) {
        // SAFETY: nothing else holds the pointer yet.
        drop(unsafe { Box::from_raw(state) });
        let _ = ready.send(Err(error));
        return;
    }

    let mut source_context = CFRunLoopSourceContext {
        version: 0,
        info: state.cast(),
        retain: None,
        release: None,
        copyDescription: None,
        equal: None,
        hash: None,
        schedule: None,
        cancel: None,
        perform: nudged,
    };
    // SAFETY: a version 0 source; the call copies the context.
    let source_ref = unsafe { CFRunLoopSourceCreate(kCFAllocatorDefault, 0, &mut source_context) };
    if source_ref.is_null() {
        unsafe { &mut *state }.os.deregister_power();
        // SAFETY: no source or timer holds the pointer.
        drop(unsafe { Box::from_raw(state) });
        let _ = ready.send(Err(
            "cannot create the session signals run loop source".into()
        ));
        return;
    }
    // SAFETY: a +1 reference from a create function.
    let source = unsafe { CFRunLoopSource::wrap_under_create_rule(source_ref) };
    run_loop.add_source(&source, mode());
    let nudge = Nudge(Arc::new(NudgeTarget {
        source: source.clone(),
        run_loop: run_loop.clone(),
    }));
    if let Err(error) = unsafe { &mut *state }.os.watch_session(nudge.clone()) {
        log::warn!(
            "session signals: login and console notifications unavailable; polling only: {error}"
        );
    }

    // The baseline, so `SessionSignals::current` answers once `start` returns.
    unsafe { &mut *state }.poll();
    let interval = options.interval.as_secs_f64();
    let mut timer_context = CFRunLoopTimerContext {
        version: 0,
        info: state.cast(),
        retain: None,
        release: None,
        copyDescription: None,
    };
    let timer = CFRunLoopTimer::new(
        // SAFETY: reads the clock.
        unsafe { CFAbsoluteTimeGetCurrent() } + interval,
        interval,
        0,
        0,
        timer_fired,
        &mut timer_context,
    );
    // SAFETY: a live timer; the tolerance lets the system coalesce wakeups.
    unsafe { CFRunLoopTimerSetTolerance(timer.as_concrete_TypeRef(), interval / 10.0) };
    run_loop.add_timer(&timer, mode());
    let _ = ready.send(Ok(Started {
        run_loop: run_loop.clone(),
        nudge,
    }));

    // A stop asked for between this check and the next run is still seen:
    // the nudge stays signalled until the run loop serves it, and the loop
    // returns at least once a second to look at the flag.
    while !unsafe { &*state }.stop.load(Ordering::Acquire) {
        CFRunLoop::run_in_mode(mode(), Duration::from_secs(1), false);
    }

    // Teardown, in the reverse order of the registrations. Invalidating the
    // timer and the source removes them from the run loop, so their
    // callbacks cannot run again.
    // SAFETY: live objects created above.
    unsafe { CFRunLoopTimerInvalidate(timer.as_concrete_TypeRef()) };
    unsafe { &mut *state }.os.unwatch_session();
    // SAFETY: as above.
    unsafe { CFRunLoopSourceInvalidate(source.as_concrete_TypeRef()) };
    unsafe { &mut *state }.os.deregister_power();
    // SAFETY: the timer and the source are invalid and the power port is
    // gone, so no callback can reach `state` any more.
    drop(unsafe { Box::from_raw(state) });
}

/// The running signals thread. Dropping it stops the thread.
pub struct SessionSignals {
    stop: Arc<AtomicBool>,
    run_loop: CFRunLoop,
    nudge: Nudge,
    thread: Mutex<Option<JoinHandle<()>>>,
    hooks: Hooks,
    current: Arc<Mutex<Option<Observed>>>,
}

impl SessionSignals {
    /// Starts the signals thread; `sink` receives every signal on it and must
    /// return promptly. Fails if the system power port cannot be registered.
    pub fn start(sink: impl Fn(Signal) + Send + Sync + 'static) -> Result<Self, String> {
        Self::start_with(Box::<MacOs>::default(), Arc::new(sink), Options::default())
    }

    fn start_with(os: Box<dyn Os>, sink: Sink, options: Options) -> Result<Self, String> {
        let hooks = Hooks::default();
        let stop = Arc::new(AtomicBool::new(false));
        let current = Arc::new(Mutex::new(None));
        let (ready, started) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("muster-session-signals".into())
            .spawn({
                let (hooks, current, stop) = (hooks.clone(), current.clone(), stop.clone());
                move || run(os, sink, hooks, options, current, stop, ready)
            })
            .map_err(|error| format!("cannot start the session signals thread: {error}"))?;
        match started.recv() {
            Ok(Ok(Started { run_loop, nudge })) => Ok(Self {
                stop,
                run_loop,
                nudge,
                thread: Mutex::new(Some(thread)),
                hooks,
                current,
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = thread.join();
                Err("the session signals thread ended while starting".into())
            }
        }
    }

    /// The latest reading of the session and the screens.
    pub fn current(&self) -> Option<Observed> {
        *self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds a hook that runs before a will-sleep is acknowledged. The
    /// acknowledgement waits for every hook, at most [`WILL_SLEEP_BOUND`] in
    /// all; hooks run in the order they were added, off the signals thread.
    pub fn add_will_sleep_hook(&self, hook: impl Fn() + Send + Sync + 'static) -> WillSleepHook {
        self.hooks.add(Arc::new(hook))
    }

    pub fn remove_will_sleep_hook(&self, hook: WillSleepHook) {
        self.hooks.remove(hook);
    }

    /// Stops the thread and releases every registration. Later calls do
    /// nothing.
    pub fn stop(&self) {
        let Some(thread) = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return;
        };
        self.stop.store(true, Ordering::Release);
        self.nudge.poke();
        self.run_loop.stop();
        if thread.thread().id() == std::thread::current().id() {
            // Asked from a signal on the thread itself: it ends when the
            // callback returns, and cannot wait for itself.
            return;
        }
        if thread.join().is_err() {
            log::error!("session signals: the thread panicked");
        }
    }
}

impl Drop for SessionSignals {
    fn drop(&mut self) {
        self.stop();
    }
}

type IoObject = u32;
type IoConnect = u32;
type IoNotificationPort = *mut c_void;
type IoServiceInterestCallback =
    extern "C" fn(refcon: *mut c_void, service: IoObject, message: u32, argument: *mut c_void);

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IORegisterForSystemPower(
        refcon: *mut c_void,
        port: *mut IoNotificationPort,
        callback: IoServiceInterestCallback,
        notifier: *mut IoObject,
    ) -> IoConnect;
    fn IODeregisterForSystemPower(notifier: *mut IoObject) -> c_int;
    fn IONotificationPortGetRunLoopSource(port: IoNotificationPort) -> CFRunLoopSourceRef;
    fn IONotificationPortDestroy(port: IoNotificationPort);
    fn IOServiceClose(connect: IoConnect) -> c_int;
    fn IOAllowPowerChange(kernel_port: IoConnect, notification: isize) -> c_int;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetOnlineDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayIsAsleep(display: u32) -> u32;
}

// libnotify and libdispatch, both in libSystem.
unsafe extern "C" {
    fn notify_register_dispatch(
        name: *const c_char,
        token: *mut c_int,
        queue: *mut c_void,
        handler: *const c_void,
    ) -> u32;
    fn notify_cancel(token: c_int) -> u32;
    fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> *mut c_void;
    fn dispatch_sync_f(queue: *mut c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
    fn dispatch_release(object: *mut c_void);
}

const NOTIFY_STATUS_OK: u32 = 0;
/// `kCGNotifyGUISessionUserChanged` (<CoreGraphics/CGSession.h>).
const GUI_SESSION_USER_CHANGED: &CStr = c"com.apple.coregraphics.GUISessionUserChanged";
/// `kCGNotifyGUIConsoleSessionChanged` (<CoreGraphics/CGSession.h>).
const GUI_CONSOLE_SESSION_CHANGED: &CStr = c"com.apple.coregraphics.GUIConsoleSessionChanged";

/// The power registration: the root domain connection, its notification
/// port and notifier, and the context the callback receives.
struct PowerPort {
    root: IoConnect,
    port: IoNotificationPort,
    notifier: IoObject,
    context: *mut PowerContext,
}

struct PowerContext {
    power: Arc<Power>,
    /// Set right after registration, before the port's source is on the run
    /// loop, so before any message can arrive.
    root: IoConnect,
}

extern "C" fn power_message_received(
    refcon: *mut c_void,
    _service: IoObject,
    message: u32,
    argument: *mut c_void,
) {
    guarded("a power message", || {
        // SAFETY: `refcon` is the `PowerContext` that `register_power` made;
        // it is freed only after the port is destroyed.
        let context = unsafe { &*refcon.cast::<PowerContext>() };
        // The notification id comes as the message argument.
        context
            .power
            .handle(message, argument as isize, &|notification| {
                // SAFETY: the root domain connection of this registration.
                let status = unsafe { IOAllowPowerChange(context.root, notification) };
                if status != 0 {
                    log::warn!("session signals: IOAllowPowerChange returned {status:#x}");
                }
            });
    });
}

/// The login and console notifications on a private serial queue.
struct SessionWatch {
    queue: *mut c_void,
    tokens: Vec<c_int>,
}

extern "C" fn drained(_context: *mut c_void) {}

/// The real system.
#[derive(Default)]
struct MacOs {
    power: Option<PowerPort>,
    session: Option<SessionWatch>,
}

// SAFETY: a `MacOs` is moved to the signals thread before it holds anything;
// its handles are made, used and released on that thread only.
unsafe impl Send for MacOs {}

impl Os for MacOs {
    fn register_power(&mut self, power: Arc<Power>) -> Result<(), String> {
        let context = Box::into_raw(Box::new(PowerContext { power, root: 0 }));
        let mut port: IoNotificationPort = std::ptr::null_mut();
        let mut notifier: IoObject = 0;
        // SAFETY: out-pointers to locals; `context` stays live until
        // `deregister_power` frees it.
        let root = unsafe {
            IORegisterForSystemPower(
                context.cast(),
                &mut port,
                power_message_received,
                &mut notifier,
            )
        };
        if root == 0 || port.is_null() {
            // SAFETY: a failed registration releases what it made and never
            // calls back, so the context is still only ours.
            drop(unsafe { Box::from_raw(context) });
            return Err("IORegisterForSystemPower failed".into());
        }
        // SAFETY: no message is delivered before the source below is on the
        // run loop and the loop runs, so nothing reads `context` yet.
        unsafe { (*context).root = root };
        // SAFETY: the port owns its source; this run loop keeps it until the
        // port is destroyed.
        unsafe {
            CFRunLoopAddSource(
                CFRunLoopGetCurrent(),
                IONotificationPortGetRunLoopSource(port),
                mode(),
            )
        };
        self.power = Some(PowerPort {
            root,
            port,
            notifier,
            context,
        });
        Ok(())
    }

    fn deregister_power(&mut self) {
        let Some(mut power) = self.power.take() else {
            return;
        };
        // SAFETY: the registration's own handles, released once, in the
        // order <IOKit/pwr_mgt/IOPMLib.h> gives: the notifier, then the port
        // (which destroys its run loop source), then the root connection.
        unsafe {
            IODeregisterForSystemPower(&mut power.notifier);
            IONotificationPortDestroy(power.port);
            IOServiceClose(power.root);
            drop(Box::from_raw(power.context));
        }
    }

    fn watch_session(&mut self, nudge: Nudge) -> Result<(), String> {
        // SAFETY: a NUL-terminated label; NULL attributes make a serial queue.
        let queue = unsafe {
            dispatch_queue_create(
                c"dev.linsheng.musterd.session-signals".as_ptr(),
                std::ptr::null(),
            )
        };
        if queue.is_null() {
            return Err("cannot create a dispatch queue".into());
        }
        let handler = block2::RcBlock::new(move |_token: c_int| nudge.poke());
        let mut tokens = Vec::new();
        let mut failures = Vec::new();
        for name in [GUI_SESSION_USER_CHANGED, GUI_CONSOLE_SESSION_CHANGED] {
            let mut token: c_int = 0;
            // SAFETY: a NUL-terminated name, a live queue and a heap block,
            // which the call copies.
            let status = unsafe {
                notify_register_dispatch(
                    name.as_ptr(),
                    &mut token,
                    queue,
                    (&*handler as *const block2::Block<dyn Fn(c_int)>).cast(),
                )
            };
            if status == NOTIFY_STATUS_OK {
                tokens.push(token);
            } else {
                failures.push(format!("{}: status {status}", name.to_string_lossy()));
            }
        }
        self.session = Some(SessionWatch { queue, tokens });
        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures.join("; "))
        }
    }

    fn unwatch_session(&mut self) {
        let Some(watch) = self.session.take() else {
            return;
        };
        // SAFETY: this registration's tokens and queue, released once. The
        // empty synchronous call waits out a handler that was already queued.
        unsafe {
            for token in watch.tokens {
                notify_cancel(token);
            }
            dispatch_sync_f(watch.queue, std::ptr::null_mut(), drained);
            dispatch_release(watch.queue);
        }
    }

    fn read(&mut self) -> Observed {
        Observed::new(session_state(), screens_asleep())
    }
}

/// Every online display is asleep. No display, or a list that cannot be
/// read, is not "asleep": a missing display is a different suspension.
fn screens_asleep() -> bool {
    const MAX: usize = 32;
    let mut displays = [0u32; MAX];
    let mut count = 0u32;
    // SAFETY: the buffer holds MAX ids; `count` receives how many were set.
    let error = unsafe { CGGetOnlineDisplayList(MAX as u32, displays.as_mut_ptr(), &mut count) };
    if error != 0 {
        return false;
    }
    let online = &displays[..(count as usize).min(MAX)];
    // SAFETY: plain queries by display id.
    !online.is_empty()
        && online
            .iter()
            .all(|&display| unsafe { CGDisplayIsAsleep(display) } != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashSet, VecDeque};
    use std::time::Instant;

    fn reading(on_console: bool, login_done: bool, locked: bool, asleep: bool) -> Observed {
        Observed {
            on_console,
            login_done,
            screen_locked: locked,
            screens_asleep: asleep,
        }
    }

    const ACTIVE: Observed = Observed {
        on_console: true,
        login_done: true,
        screen_locked: false,
        screens_asleep: false,
    };

    fn recording_sink() -> (Sink, Arc<Mutex<Vec<Signal>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink: Sink = Arc::new({
            let seen = seen.clone();
            move |signal| seen.lock().unwrap().push(signal)
        });
        (sink, seen)
    }

    /// `iokit_common_msg(n)`: `sys_iokit | sub_iokit_common | n`.
    fn iokit_common_msg(message: u32) -> u32 {
        (0x38 << 26) | message
    }

    #[test]
    fn maps_every_notification() {
        assert_eq!(CAN_SYSTEM_SLEEP, iokit_common_msg(0x270));
        assert_eq!(SYSTEM_WILL_SLEEP, iokit_common_msg(0x280));
        assert_eq!(SYSTEM_WILL_NOT_SLEEP, iokit_common_msg(0x290));
        assert_eq!(SYSTEM_HAS_POWERED_ON, iokit_common_msg(0x300));
        assert_eq!(SYSTEM_WILL_POWER_ON, iokit_common_msg(0x320));

        let (sink, seen) = recording_sink();
        let power = Power {
            sink,
            hooks: Hooks::default(),
            bound: WILL_SLEEP_BOUND,
        };
        // (message, signal, acknowledged)
        let table = [
            (CAN_SYSTEM_SLEEP, None, true),
            (SYSTEM_WILL_SLEEP, Some(Signal::WillSleep), true),
            (SYSTEM_WILL_NOT_SLEEP, Some(Signal::SleepCancelled), false),
            (SYSTEM_WILL_POWER_ON, Some(Signal::WillPowerOn), false),
            (SYSTEM_HAS_POWERED_ON, Some(Signal::DidWake), false),
            // kIOMessageSystemWillRestart, kIOMessageSystemCapabilityChange
            // and a stray value: neither reported nor answered.
            (iokit_common_msg(0x310), None, false),
            (iokit_common_msg(0x340), None, false),
            (0, None, false),
        ];
        for (index, (message, signal, acknowledged)) in table.into_iter().enumerate() {
            let notification = 100 + index as isize;
            let allowed = Mutex::new(Vec::new());
            power.handle(message, notification, &|id| {
                allowed.lock().unwrap().push(id)
            });
            let allowed = allowed.into_inner().unwrap();
            let expected: Vec<isize> = if acknowledged {
                vec![notification]
            } else {
                Vec::new()
            };
            assert_eq!(allowed, expected, "acknowledgement of {message:#x}");
            let reported: Vec<Signal> = seen.lock().unwrap().drain(..).collect();
            assert_eq!(
                reported,
                signal.into_iter().collect::<Vec<_>>(),
                "signal of {message:#x}"
            );
        }

        // Log tokens are distinct.
        let every = [
            Signal::WillSleep,
            Signal::SleepCancelled,
            Signal::WillPowerOn,
            Signal::DidWake,
            Signal::ScreenLocked,
            Signal::ScreenUnlocked,
            Signal::ScreensDidSleep,
            Signal::ScreensDidWake,
            Signal::SessionResignedActive,
            Signal::SessionBecameActive,
            Signal::LoginDone,
            Signal::LoginEnded,
        ];
        let names: HashSet<&str> = every.iter().map(|s| s.name()).collect();
        assert_eq!(names.len(), every.len());
    }

    #[test]
    fn will_sleep_acknowledged_after_hooks_within_bound() {
        let order = Arc::new(Mutex::new(Vec::new()));
        let (sink, _) = recording_sink();
        let power = Power {
            sink,
            hooks: Hooks::default(),
            bound: Duration::from_millis(200),
        };
        for name in ["first", "second"] {
            let order = order.clone();
            power.hooks.add(Arc::new(move || {
                std::thread::sleep(Duration::from_millis(20));
                order.lock().unwrap().push(name);
            }));
        }
        power.handle(SYSTEM_WILL_SLEEP, 1, &|_| order.lock().unwrap().push("ack"));
        assert_eq!(*order.lock().unwrap(), ["first", "second", "ack"]);

        // A hook that overruns does not hold the sleep past the bound.
        order.lock().unwrap().clear();
        let stuck = power
            .hooks
            .add(Arc::new(|| std::thread::sleep(Duration::from_secs(3))));
        let started = Instant::now();
        power.handle(SYSTEM_WILL_SLEEP, 2, &|_| order.lock().unwrap().push("ack"));
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(200), "{waited:?}");
        assert!(waited < Duration::from_secs(2), "{waited:?}");
        assert_eq!(order.lock().unwrap().last(), Some(&"ack"));

        // A removed hook no longer runs; idle sleep never waits for hooks.
        power.hooks.remove(stuck);
        order.lock().unwrap().clear();
        // The two quick hooks are still there and would show if they ran.
        power.handle(CAN_SYSTEM_SLEEP, 3, &|_| order.lock().unwrap().push("ack"));
        assert_eq!(*order.lock().unwrap(), ["ack"]);
    }

    #[test]
    fn edges_report_each_change_once_after_the_baseline() {
        let mut edges = Edges::default();
        assert!(edges.observe(ACTIVE).is_empty(), "baseline");
        assert!(edges.observe(ACTIVE).is_empty());
        assert_eq!(
            edges.observe(reading(false, false, true, true)),
            [
                Signal::SessionResignedActive,
                Signal::LoginEnded,
                Signal::ScreenLocked,
                Signal::ScreensDidSleep,
            ]
        );
        assert_eq!(
            edges.observe(ACTIVE),
            [
                Signal::SessionBecameActive,
                Signal::LoginDone,
                Signal::ScreenUnlocked,
                Signal::ScreensDidWake,
            ]
        );
        // An unreadable session reads locked, off the console, not logged in.
        assert_eq!(
            Observed::new(None, false),
            reading(false, false, true, false)
        );
    }

    /// A scripted system: records what was registered and answers readings
    /// in order, repeating the last one.
    #[derive(Clone, Default)]
    struct Fake {
        calls: Arc<Mutex<Vec<&'static str>>>,
        readings: Arc<Mutex<VecDeque<Observed>>>,
        reads: Arc<Mutex<usize>>,
        nudge: Arc<Mutex<Option<Nudge>>>,
        fail_power: bool,
    }

    impl Fake {
        fn with(readings: impl IntoIterator<Item = Observed>) -> Self {
            let fake = Self::default();
            fake.readings.lock().unwrap().extend(readings);
            fake
        }
        fn calls(&self) -> Vec<&'static str> {
            self.calls.lock().unwrap().clone()
        }
        fn reads(&self) -> usize {
            *self.reads.lock().unwrap()
        }
    }

    impl Os for Fake {
        fn register_power(&mut self, _power: Arc<Power>) -> Result<(), String> {
            self.calls.lock().unwrap().push("register_power");
            if self.fail_power {
                Err("no power port".into())
            } else {
                Ok(())
            }
        }
        fn deregister_power(&mut self) {
            self.calls.lock().unwrap().push("deregister_power");
        }
        fn watch_session(&mut self, nudge: Nudge) -> Result<(), String> {
            self.calls.lock().unwrap().push("watch_session");
            *self.nudge.lock().unwrap() = Some(nudge);
            Ok(())
        }
        fn unwatch_session(&mut self) {
            self.calls.lock().unwrap().push("unwatch_session");
            self.nudge.lock().unwrap().take();
        }
        fn read(&mut self) -> Observed {
            *self.reads.lock().unwrap() += 1;
            let mut readings = self.readings.lock().unwrap();
            if readings.len() > 1 {
                readings.pop_front().unwrap()
            } else {
                readings.front().copied().unwrap_or(ACTIVE)
            }
        }
    }

    fn options(interval: Duration) -> Options {
        Options {
            interval,
            will_sleep_bound: WILL_SLEEP_BOUND,
        }
    }

    /// Waits until `seen` holds `count` signals, or five seconds.
    fn wait_for(seen: &Mutex<Vec<Signal>>, count: usize) -> Vec<Signal> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while seen.lock().unwrap().len() < count && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        seen.lock().unwrap().clone()
    }

    #[test]
    fn registers_once_and_stops() {
        let fake = Fake::with([ACTIVE]);
        let (sink, _) = recording_sink();
        let signals = SessionSignals::start_with(
            Box::new(fake.clone()),
            sink,
            options(Duration::from_millis(5)),
        )
        .unwrap();
        assert_eq!(fake.calls(), ["register_power", "watch_session"]);
        assert_eq!(
            signals.current(),
            Some(ACTIVE),
            "the baseline is read before start returns"
        );
        std::thread::sleep(Duration::from_millis(50));
        assert!(fake.reads() > 1, "the timer polls");

        signals.stop();
        assert_eq!(
            fake.calls(),
            [
                "register_power",
                "watch_session",
                "unwatch_session",
                "deregister_power"
            ]
        );
        assert!(fake.nudge.lock().unwrap().is_none());
        let reads = fake.reads();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(fake.reads(), reads, "no poll after stop");

        // Stopping again, and dropping, release nothing twice.
        signals.stop();
        drop(signals);
        assert_eq!(fake.calls().len(), 4);

        // Dropping a running instance stops it too.
        let fake = Fake::with([ACTIVE]);
        let (sink, _) = recording_sink();
        drop(
            SessionSignals::start_with(Box::new(fake.clone()), sink, options(POLL_INTERVAL))
                .unwrap(),
        );
        assert_eq!(fake.calls().last(), Some(&"deregister_power"));
    }

    #[test]
    fn start_fails_without_the_power_port() {
        let fake = Fake {
            fail_power: true,
            ..Fake::default()
        };
        let (sink, _) = recording_sink();
        let result =
            SessionSignals::start_with(Box::new(fake.clone()), sink, options(POLL_INTERVAL));
        assert_eq!(result.err().as_deref(), Some("no power port"));
        assert_eq!(fake.calls(), ["register_power"]);
        assert_eq!(fake.reads(), 0);
    }

    #[test]
    fn poll_edges_from_injected_reader() {
        let fake = Fake::with([
            ACTIVE,                             // baseline
            reading(true, true, true, false),   // lock
            reading(true, true, true, true),    // screens sleep
            reading(true, true, true, true),    // no change
            reading(true, true, true, false),   // screens wake
            reading(true, true, false, false),  // unlock
            reading(false, true, false, false), // switched out
            reading(true, true, false, false),  // switched back
        ]);
        let (sink, seen) = recording_sink();
        let signals =
            SessionSignals::start_with(Box::new(fake), sink, options(Duration::from_millis(5)))
                .unwrap();
        let expected = [
            Signal::ScreenLocked,
            Signal::ScreensDidSleep,
            Signal::ScreensDidWake,
            Signal::ScreenUnlocked,
            Signal::SessionResignedActive,
            Signal::SessionBecameActive,
        ];
        assert_eq!(wait_for(&seen, expected.len()), expected);
        // The last reading repeats: nothing more is reported.
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(seen.lock().unwrap().len(), expected.len());
        assert_eq!(signals.current(), Some(ACTIVE));
    }

    #[test]
    fn session_notification_polls_at_once() {
        let fake = Fake::with([ACTIVE]);
        let (sink, seen) = recording_sink();
        // A timer that never fires during the test: only the nudge polls.
        let signals = SessionSignals::start_with(
            Box::new(fake.clone()),
            sink,
            options(Duration::from_secs(3600)),
        )
        .unwrap();
        {
            let mut readings = fake.readings.lock().unwrap();
            readings.clear();
            readings.push_back(reading(false, true, false, false));
        }
        let nudge = fake.nudge.lock().unwrap().clone().unwrap();
        nudge.poke();
        assert_eq!(wait_for(&seen, 1), [Signal::SessionResignedActive]);
        drop(signals);
        // A nudge after the stop is harmless.
        nudge.poke();
    }

    /// The real registrations, made and released without needing a GUI
    /// session: IOKit power, the notify names and the Core Graphics reads.
    #[test]
    fn real_registrations_start_and_stop() {
        let signals = SessionSignals::start(|_| {}).unwrap();
        assert!(signals.current().is_some());
        signals.stop();
    }
}
