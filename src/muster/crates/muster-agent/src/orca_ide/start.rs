//! Starting Orca when Muster needs it and no Orca runs (ADR 0011).
//!
//! Orca's sessions are read through its runtime, which only a running Orca
//! serves (ADR 0011): with Orca closed, Muster lists none of them and can
//! create none. This module decides when Muster starts Orca. The host
//! starts it through Launch Services in the background and hidden, with
//! Orca's own flag for a launch that takes no foreground ([`ARGS`]). That
//! is the desktop app the person would start themselves: when they open
//! Orca later, Launch Services shows them the same instance.
//!
//! Muster starts Orca
//! - on its own account once per daemon run, after Orca has been absent for
//!   [`GRACE`], unless an Orca ended while this daemon watched it;
//! - when an operation needs Orca's runtime and asks for it
//!   ([`Starter::want`]).
//!
//! An Orca that ended while the daemon watched it was quit by the person,
//! or replaced itself for an update: Muster does not start it again on its
//! own account. The owner turns all of this off with
//! `muster debug orca-start off`.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The arguments of a new Orca launch: Orca's own flag for a launch that
/// shows its window without taking the foreground, the one its `orca open`
/// command passes. Launch Services hands arguments only to a new instance.
pub const ARGS: &[&str] = &["--orca-background-open"];

/// How long Orca must be absent before Muster starts it on its own
/// account: a login item or an update that relaunches Orca comes first.
pub const GRACE: Duration = Duration::from_secs(30);

/// How long a start is given to bring Orca's runtime up before another
/// one may be asked for, and how long an operation waits for it.
pub const WAIT: Duration = Duration::from_secs(60);

/// What one read of Orca's runtime found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// The runtime answered.
    Live,
    /// The launch that served the runtime still runs, but the runtime did
    /// not answer.
    Process,
    /// No Orca that this daemon knows of runs. Another one may run whose
    /// runtime is not readable; the host starts nothing then.
    Absent,
}

#[derive(Debug)]
struct State {
    enabled: bool,
    /// The runtime answered since Orca was last absent.
    seen_live: bool,
    /// An Orca ended while this daemon watched it.
    quit: bool,
    /// The start on Muster's own account was made.
    tried: bool,
    /// Since when Orca has been absent.
    absent_since: Option<Instant>,
    /// When Muster last asked the host to start Orca.
    started: Option<Instant>,
    /// When an operation asked for Orca.
    wanted: Option<Instant>,
    /// When the host last could not start Orca.
    declined: Option<Instant>,
}

/// When Muster starts Orca. One per Orca link.
#[derive(Debug)]
pub struct Starter {
    state: Mutex<State>,
}

impl Default for Starter {
    fn default() -> Self {
        Self::new(true)
    }
}

impl Starter {
    pub fn new(enabled: bool) -> Self {
        Self {
            state: Mutex::new(State {
                enabled,
                seen_live: false,
                quit: false,
                tried: false,
                absent_since: None,
                started: None,
                wanted: None,
                declined: None,
            }),
        }
    }

    pub fn enabled(&self) -> bool {
        self.state.lock().unwrap().enabled
    }

    /// The owner's switch. Turning it on again lets Muster start Orca on
    /// its own account once more, as at a daemon start.
    pub fn set_enabled(&self, enabled: bool) {
        let mut state = self.state.lock().unwrap();
        if enabled && !state.enabled {
            state.tried = false;
            state.quit = false;
        }
        state.enabled = enabled;
        if !enabled {
            state.wanted = None;
        }
    }

    /// An operation needs Orca's runtime: the next read that finds Orca
    /// absent starts it. Whether Muster may start Orca at all.
    pub fn want(&self, now: Instant) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.enabled {
            state.wanted = Some(now);
        }
        state.enabled
    }

    /// The host could not start Orca: Orca is not installed, or an Orca
    /// whose runtime cannot be read runs. An operation waiting for it stops
    /// waiting; one that asks later may try again at once.
    pub fn not_started(&self, now: Instant) {
        let mut state = self.state.lock().unwrap();
        state.started = None;
        state.declined = Some(now);
    }

    /// Whether the host could not start Orca at or after `since`.
    pub fn declined_since(&self, since: Instant) -> bool {
        self.state
            .lock()
            .unwrap()
            .declined
            .is_some_and(|at| at >= since)
    }

    /// Records what one read found. Whether the host is to start Orca now.
    pub fn after_read(&self, seen: Seen, now: Instant) -> bool {
        let mut state = self.state.lock().unwrap();
        match seen {
            Seen::Live => {
                state.seen_live = true;
                state.absent_since = None;
                state.started = None;
                state.wanted = None;
                false
            }
            Seen::Process => {
                state.absent_since = None;
                false
            }
            Seen::Absent => {
                if std::mem::take(&mut state.seen_live) {
                    state.quit = true;
                }
                let since = *state.absent_since.get_or_insert(now);
                if !state.enabled {
                    return false;
                }
                let settling = state
                    .started
                    .is_some_and(|at| now.saturating_duration_since(at) < WAIT);
                if settling {
                    return false;
                }
                let wanted = state
                    .wanted
                    .take()
                    .is_some_and(|at| now.saturating_duration_since(at) < WAIT);
                let own =
                    !state.quit && !state.tried && now.saturating_duration_since(since) >= GRACE;
                if !(wanted || own) {
                    return false;
                }
                state.tried = true;
                state.started = Some(now);
                true
            }
        }
    }

    /// The owner's view, for `muster debug orca-start`.
    pub fn describe(&self) -> &'static str {
        let state = self.state.lock().unwrap();
        if !state.enabled {
            "off: Muster never starts Orca"
        } else if state.quit {
            "on: Orca was quit while Muster watched it, so Muster starts it again only when an operation needs it"
        } else {
            "on: when Orca is not running, Muster starts it in the background, hidden, once per daemon run and whenever an operation needs it"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }

    #[test]
    fn a_start_the_host_could_not_make_ends_the_wait_and_may_be_asked_again() {
        let starter = Starter::default();
        let t = Instant::now();
        assert!(starter.want(t));
        assert!(starter.after_read(Seen::Absent, t));
        assert!(!starter.declined_since(t));
        starter.not_started(at(t, 1));
        assert!(starter.declined_since(t));
        assert!(!starter.declined_since(at(t, 2)));
        // Not settling: the next request tries again at once, while Muster
        // does not try again on its own account.
        assert!(!starter.after_read(Seen::Absent, at(t, 40)));
        assert!(starter.want(at(t, 41)));
        assert!(starter.after_read(Seen::Absent, at(t, 41)));
    }

    #[test]
    fn an_absent_orca_is_started_once_after_the_grace() {
        let starter = Starter::default();
        let t = Instant::now();
        assert!(!starter.after_read(Seen::Absent, t));
        assert!(!starter.after_read(Seen::Absent, at(t, 29)));
        assert!(starter.after_read(Seen::Absent, at(t, 30)));
        // The start is given its time, and is not repeated on Muster's own
        // account when it brought nothing up.
        assert!(!starter.after_read(Seen::Absent, at(t, 31)));
        assert!(!starter.after_read(Seen::Absent, at(t, 200)));
    }

    #[test]
    fn an_orca_quit_under_watch_is_started_only_when_asked() {
        let starter = Starter::default();
        let t = Instant::now();
        assert!(!starter.after_read(Seen::Live, t));
        assert!(!starter.after_read(Seen::Absent, at(t, 10)));
        assert!(!starter.after_read(Seen::Absent, at(t, 100)));
        assert!(starter.want(at(t, 101)));
        assert!(starter.after_read(Seen::Absent, at(t, 102)));
        // One start for one request.
        assert!(!starter.after_read(Seen::Absent, at(t, 104)));
    }

    #[test]
    fn a_running_orca_is_never_started() {
        let starter = Starter::default();
        let t = Instant::now();
        assert!(starter.want(t));
        for second in 0..120 {
            assert!(!starter.after_read(Seen::Process, at(t, second)));
        }
        assert!(!starter.after_read(Seen::Live, at(t, 121)));
    }

    #[test]
    fn a_request_starts_at_once_and_waits_for_the_start() {
        let starter = Starter::default();
        let t = Instant::now();
        assert!(starter.want(t));
        assert!(starter.after_read(Seen::Absent, at(t, 1)));
        assert!(starter.want(at(t, 2)));
        // Still settling: the second request rides on the first start.
        assert!(!starter.after_read(Seen::Absent, at(t, 3)));
        assert!(starter.want(at(t, 70)));
        assert!(starter.after_read(Seen::Absent, at(t, 71)));
    }

    #[test]
    fn a_stale_request_starts_nothing() {
        let starter = Starter::default();
        let t = Instant::now();
        assert!(!starter.after_read(Seen::Live, t));
        assert!(!starter.after_read(Seen::Absent, at(t, 1)));
        assert!(starter.want(at(t, 2)));
        assert!(!starter.after_read(Seen::Absent, at(t, 2 + WAIT.as_secs())));
    }

    #[test]
    fn the_switch_stops_every_start_and_resets_when_turned_on() {
        let starter = Starter::new(false);
        let t = Instant::now();
        assert!(!starter.want(t));
        assert!(!starter.after_read(Seen::Absent, at(t, 1)));
        assert!(!starter.after_read(Seen::Absent, at(t, 100)));
        starter.set_enabled(true);
        assert!(starter.after_read(Seen::Absent, at(t, 101)));
        starter.set_enabled(false);
        assert!(!starter.want(at(t, 200)));
        assert!(!starter.after_read(Seen::Absent, at(t, 201)));
    }

    #[test]
    fn a_live_orca_clears_the_wait() {
        let starter = Starter::default();
        let t = Instant::now();
        assert!(starter.want(t));
        assert!(starter.after_read(Seen::Absent, at(t, 1)));
        assert!(!starter.after_read(Seen::Live, at(t, 5)));
        // Quit afterwards: a new request starts it at once.
        assert!(!starter.after_read(Seen::Absent, at(t, 8)));
        assert!(starter.want(at(t, 9)));
        assert!(starter.after_read(Seen::Absent, at(t, 10)));
    }
}
