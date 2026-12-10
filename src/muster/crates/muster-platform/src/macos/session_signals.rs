//! Session signals on macOS (ADR 0427): system sleep and wake, screen lock
//! and unlock, the screens sleeping and waking, the session leaving and
//! returning to the console (fast user switching), and the console login
//! finishing. This module is the thread and its system calls. What each
//! signal means, the edges between two readings, how power messages are
//! acknowledged and the will-sleep hooks are in [`crate::session_signals`],
//! which needs no operating system and is tested on every host.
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

use std::ffi::{CStr, c_char, c_int, c_void};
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

use crate::session_signals::{Edges, Hooks, Power, Sink, guarded};
pub use crate::session_signals::{Observed, Signal, WILL_SLEEP_BOUND, WillSleepHook};

/// How often the session and the screens are read.
pub const POLL_INTERVAL: Duration = Duration::from_millis(250);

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
    let power = Arc::new(Power::new(sink.clone(), hooks, options.will_sleep_bound));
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
        observed(session_state(), screens_asleep())
    }
}

/// One reading from the session dictionary and the displays.
fn observed(session: Option<SessionState>, screens_asleep: bool) -> Observed {
    match session {
        Some(session) => Observed {
            on_console: session.on_console,
            login_done: session.login_done,
            screen_locked: session.screen_locked,
            screens_asleep,
        },
        None => Observed::unreadable_session(screens_asleep),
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

/// Run only on macOS: they use the macOS session types and drive a real run
/// loop. The OS-free tests are in [`crate::session_signals`].
#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_signals::tests::{ACTIVE, reading, recording_sink};
    use std::collections::VecDeque;
    use std::time::Instant;

    #[test]
    fn observed_maps_the_session_dictionary() {
        let session = SessionState {
            on_console: true,
            login_done: true,
            screen_locked: false,
        };
        assert_eq!(observed(Some(session), false), ACTIVE);
        assert_eq!(
            observed(Some(session), true),
            reading(true, true, false, true)
        );
        // An unreadable session reads locked, off the console, not logged in.
        assert_eq!(observed(None, true), Observed::unreadable_session(true));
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

    /// The real registrations, made and released: IOKit power, the notify
    /// names and the Core Graphics reads. It shows that they start and stop
    /// in the session that runs the test, not how they behave without a GUI
    /// session: a reading exists whether or not the session could be read.
    #[test]
    fn real_registrations_start_and_stop() {
        let signals = SessionSignals::start(|_| {}).unwrap();
        assert!(signals.current().is_some());
        signals.stop();
    }
}
