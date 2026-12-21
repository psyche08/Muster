//! Session signals (ADR 0017), the part that needs no operating system: the
//! signals themselves, one reading of the session and the screens, the edges
//! between two readings, what each system power message means and how it is
//! answered, and the will-sleep hooks.
//!
//! The macOS adapter, `macos::session_signals`, runs these on a run-loop
//! thread of its own. There is no other adapter yet, so on other systems only
//! this module's tests use them; they run on every host.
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

use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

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
    /// in and locked, as the macOS platform's lock check reads it.
    pub fn unreadable_session(screens_asleep: bool) -> Self {
        Self {
            on_console: false,
            login_done: false,
            screen_locked: true,
            screens_asleep,
        }
    }
}

/// Turns successive readings into edges. The first reading is the baseline
/// and reports nothing. Edges that one reading shows together are reported
/// in the order console, login, lock, screens.
#[derive(Debug, Default)]
pub(crate) struct Edges {
    last: Option<Observed>,
}

impl Edges {
    pub(crate) fn observe(&mut self, now: Observed) -> Vec<Signal> {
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
pub(crate) type Sink = Arc<dyn Fn(Signal) + Send + Sync>;
pub(crate) type Hook = Arc<dyn Fn() + Send + Sync>;

/// A registered will-sleep hook, to remove it again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WillSleepHook(u64);

#[derive(Default)]
struct HookList {
    next: u64,
    hooks: Vec<(u64, Hook)>,
}

/// The will-sleep hooks, shared by the handle that registers them and the
/// power handler that runs them.
#[derive(Clone, Default)]
pub(crate) struct Hooks(Arc<Mutex<HookList>>);

impl Hooks {
    pub(crate) fn add(&self, hook: Hook) -> WillSleepHook {
        let mut list = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        list.next += 1;
        let id = list.next;
        list.hooks.push((id, hook));
        WillSleepHook(id)
    }

    pub(crate) fn remove(&self, hook: WillSleepHook) {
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
pub(crate) struct Power {
    sink: Sink,
    hooks: Hooks,
    bound: Duration,
}

impl Power {
    /// `bound` is how long a will-sleep waits for `hooks`.
    pub(crate) fn new(sink: Sink, hooks: Hooks, bound: Duration) -> Self {
        Self { sink, hooks, bound }
    }

    /// `allow` is `IOAllowPowerChange` for this registration. Nothing here
    /// can cancel a power change.
    pub(crate) fn handle(&self, message: u32, notification: isize, allow: &dyn Fn(isize)) {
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

/// Runs `f` and keeps a panic from unwinding into a C caller.
pub(crate) fn guarded(what: &str, f: impl FnOnce()) {
    if std::panic::catch_unwind(AssertUnwindSafe(f)).is_err() {
        log::error!("session signals: {what} panicked");
    }
}

/// Runs on every host. The helpers are shared with the macOS adapter's tests.
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::time::Instant;

    pub(crate) fn reading(
        on_console: bool,
        login_done: bool,
        locked: bool,
        asleep: bool,
    ) -> Observed {
        Observed {
            on_console,
            login_done,
            screen_locked: locked,
            screens_asleep: asleep,
        }
    }

    pub(crate) const ACTIVE: Observed = Observed {
        on_console: true,
        login_done: true,
        screen_locked: false,
        screens_asleep: false,
    };

    pub(crate) fn recording_sink() -> (Sink, Arc<Mutex<Vec<Signal>>>) {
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
        let power = Power::new(sink, Hooks::default(), WILL_SLEEP_BOUND);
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
        // A bound well past the two 20 ms hooks: on a loaded CI runner their
        // sleeps can run several times over.
        let power = Power::new(sink, Hooks::default(), Duration::from_secs(1));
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
        assert!(waited >= Duration::from_secs(1), "{waited:?}");
        assert!(waited < Duration::from_millis(2500), "{waited:?}");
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
            Observed::unreadable_session(false),
            reading(false, false, true, false)
        );
    }
}
