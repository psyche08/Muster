//! This Mac's session as the desk sees it (ADR 0429; desk-and-displays
//! §5.8): the sleep, lock, console and screens signals of
//! `session_signals` (ADR 0427), turned into the suspensions of
//! `muster_desk::policy::Availability`.
//!
//! The daemon keeps one feed, which the signals thread writes; the desk
//! service with the macOS input adapter reads it. A service under test
//! keeps a feed of its own, which the test drives, so that no test depends
//! on whether the machine that runs it is locked.

use std::sync::{Mutex, PoisonError};

use muster_desk::policy::{Availability, Suspension};
use muster_platform::session_signals::{Observed, Signal};

/// The latest session reading and whether a sleep is under way.
#[derive(Default)]
pub(crate) struct Feed {
    state: Mutex<State>,
}

#[derive(Clone, Copy, Default)]
struct State {
    /// `None` until the signals thread reports its baseline: nothing is
    /// known, so nothing is suspended (the shim still refuses to post on a
    /// locked console, R63, R74).
    observed: Option<Observed>,
    /// Between `WillSleep` and `DidWake` (or `SleepCancelled`).
    asleep: bool,
    power_edge: u64,
    lock_edge: u64,
}

/// A session on the console, logged in, unlocked, with its screens awake:
/// what an edge applies to before the baseline arrived.
const ACTIVE: Observed = Observed {
    on_console: true,
    login_done: true,
    screen_locked: false,
    screens_asleep: false,
};

impl Feed {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A whole reading: the signals thread's baseline.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn observe(&self, observed: Observed) {
        self.state().observed = Some(observed);
    }

    /// One signal, on the signals thread. It only stores, so the sink
    /// returns at once (ADR 0427).
    pub(crate) fn signal(&self, signal: Signal) {
        let mut state = self.state();
        let mut observed = state.observed.unwrap_or(ACTIVE);
        if matches!(
            signal,
            Signal::WillSleep | Signal::DidWake | Signal::SleepCancelled | Signal::WillPowerOn
        ) {
            state.power_edge = state.power_edge.wrapping_add(1);
        }
        match signal {
            Signal::WillSleep => {
                state.asleep = true;
                return;
            }
            Signal::DidWake | Signal::SleepCancelled => {
                state.asleep = false;
                return;
            }
            Signal::WillPowerOn => return,
            Signal::ScreenLocked => {
                if !observed.screen_locked {
                    state.lock_edge = state.lock_edge.wrapping_add(1);
                }
                observed.screen_locked = true;
            }
            Signal::ScreenUnlocked => observed.screen_locked = false,
            Signal::ScreensDidSleep => observed.screens_asleep = true,
            Signal::ScreensDidWake => observed.screens_asleep = false,
            Signal::SessionResignedActive => observed.on_console = false,
            Signal::SessionBecameActive => observed.on_console = true,
            Signal::LoginDone => observed.login_done = true,
            Signal::LoginEnded => observed.login_done = false,
        }
        state.observed = Some(observed);
    }

    /// Edges only. Neither startup snapshots nor login changes publish a lock.
    pub(crate) fn lock_edges(&self) -> (u64, u64) {
        let state = self.state();
        (state.lock_edge, state.power_edge)
    }

    /// A sleep is under way: nothing may be injected any more. Only an
    /// engine thread's jobs ask, so only macOS uses it outside tests.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn asleep(&self) -> bool {
        self.state().asleep
    }

    /// The suspensions the signals give (§5.8): `Lock` while the screen is
    /// locked or the login is not done, `Session` off the console,
    /// `Screens` while every display sleeps, `Sleep` during a sleep. The
    /// desk engine adds `Displays` and Locked Use.
    pub(crate) fn availability(&self) -> Availability {
        let state = *self.state();
        let mut availability = Availability::default();
        if let Some(o) = state.observed {
            availability.set(Suspension::Lock, o.screen_locked || !o.login_done);
            availability.set(Suspension::Session, !o.on_console);
            availability.set(Suspension::Screens, o.screens_asleep);
        }
        availability.set(Suspension::Sleep, state.asleep);
        availability
    }
}

#[cfg(test)]
mod tests {
    use muster_desk::policy::MacState;

    use super::*;

    fn suspended(feed: &Feed) -> Vec<Suspension> {
        let availability = feed.availability();
        Suspension::ALL
            .into_iter()
            .filter(|s| availability.suspended(*s))
            .collect()
    }

    #[test]
    fn signals_map_to_suspensions() {
        let feed = Feed::default();
        assert!(suspended(&feed).is_empty(), "nothing known, nothing held");

        feed.observe(Observed {
            on_console: true,
            login_done: false,
            screen_locked: false,
            screens_asleep: false,
        });
        assert_eq!(suspended(&feed), [Suspension::Lock]);
        assert_eq!(feed.availability().state(), MacState::PointerOnly);
        feed.signal(Signal::LoginDone);
        assert!(suspended(&feed).is_empty());

        feed.signal(Signal::ScreenLocked);
        feed.signal(Signal::ScreensDidSleep);
        feed.signal(Signal::SessionResignedActive);
        assert_eq!(
            suspended(&feed),
            [Suspension::Lock, Suspension::Session, Suspension::Screens]
        );
        feed.signal(Signal::SessionBecameActive);
        feed.signal(Signal::ScreensDidWake);
        feed.signal(Signal::ScreenUnlocked);
        assert!(suspended(&feed).is_empty());

        // A sleep lasts from will-sleep to did-wake, or until it is
        // cancelled; the early power-on changes nothing.
        feed.signal(Signal::WillSleep);
        assert!(feed.asleep());
        assert_eq!(suspended(&feed), [Suspension::Sleep]);
        feed.signal(Signal::WillPowerOn);
        assert!(feed.asleep());
        feed.signal(Signal::DidWake);
        assert!(!feed.asleep());
        feed.signal(Signal::WillSleep);
        feed.signal(Signal::SleepCancelled);
        assert!(suspended(&feed).is_empty());
    }

    #[test]
    fn an_edge_before_the_baseline_applies_to_an_active_session() {
        let feed = Feed::default();
        feed.signal(Signal::ScreenLocked);
        assert_eq!(suspended(&feed), [Suspension::Lock]);
    }
}
