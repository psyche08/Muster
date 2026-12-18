//! The standing unlock (ADR 0511). Once this Mac has been locked, with no
//! local input, for the owner's delay, it unlocks itself under the Locked Use
//! cover and stays so until local input locks it again. The lease rules live
//! in Shared Rust (`muster_core::locked_use`); this loop only decides when to
//! ask for one.

use std::sync::Weak;
use std::time::{Duration, Instant};

use crate::Daemon;

const TICK: Duration = Duration::from_secs(1);

pub(crate) async fn run(daemon: Weak<Daemon>) {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut due = Due::default();
    loop {
        tick.tick().await;
        let Some(daemon) = daemon.upgrade() else {
            return;
        };
        let delay = {
            let policy = daemon.policy().read().unwrap();
            muster_core::StandingUnlock::active_in(&policy).then(|| policy.standing.delay())
        };
        let now = Instant::now();
        let locked = daemon.platform().locked();
        let idle = muster_platform::macos::input::user_input_idle();
        // A Remote viewer drives the real lock screen; an unlock under the
        // cover would end its session (ADR 0533).
        let viewer = daemon.desktop_occupancy.engaged();
        if !due.ready(delay, locked && !viewer, idle, now) {
            continue;
        }
        // Another lease owns the console, or this one already holds.
        if daemon.locked_use.holds_standing() || daemon.locked_use.writes.try_read().is_err() {
            continue;
        }
        due.tried(now);
        match daemon.locked_use.standing(daemon.clone()).await {
            Ok(_) => log::info!("Standing unlock: the console is unlocked under cover"),
            Err(error) => log::warn!("Standing unlock not started: {error}"),
        }
    }
}

/// When to ask: the console locked, with no local input, for the delay, and
/// at most once per delay while asking fails. The caller reports a console
/// with a Remote viewer as not locked, so the delay counts again from when the
/// viewer leaves (ADR 0533).
#[derive(Default)]
struct Due {
    locked_since: Option<Instant>,
    last_try: Option<Instant>,
}

impl Due {
    fn ready(
        &mut self,
        delay: Option<Duration>,
        locked: bool,
        input_idle: Duration,
        now: Instant,
    ) -> bool {
        if !locked {
            self.locked_since = None;
            return false;
        }
        let since = *self.locked_since.get_or_insert(now);
        let Some(delay) = delay else {
            return false;
        };
        now.saturating_duration_since(since) >= delay
            && input_idle >= delay
            && self
                .last_try
                .is_none_or(|at| now.saturating_duration_since(at) >= delay)
    }

    fn tried(&mut self, now: Instant) {
        self.last_try = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn asks_once_locked_and_untouched_for_the_delay() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut due = Due::default();
        // Off: never, however long it has been locked.
        assert!(!due.ready(None, true, MINUTE * 5, at(0)));
        assert!(!due.ready(None, true, MINUTE * 5, at(300)));
        // The lock is counted from when it was first seen locked.
        let mut due = Due::default();
        assert!(!due.ready(Some(MINUTE), true, MINUTE * 5, at(0)));
        assert!(!due.ready(Some(MINUTE), true, MINUTE * 5, at(59)));
        assert!(due.ready(Some(MINUTE), true, MINUTE * 5, at(60)));
        // Recent local input waits, even after a long lock.
        assert!(!due.ready(Some(MINUTE), true, Duration::from_secs(10), at(61)));
        // A failed attempt is retried only after another delay.
        due.tried(at(61));
        assert!(!due.ready(Some(MINUTE), true, MINUTE * 5, at(100)));
        assert!(due.ready(Some(MINUTE), true, MINUTE * 5, at(121)));
        // An unlock restarts the count.
        assert!(!due.ready(Some(MINUTE), false, MINUTE * 5, at(130)));
        assert!(!due.ready(Some(MINUTE), true, MINUTE * 5, at(131)));
        assert!(due.ready(Some(MINUTE), true, MINUTE * 5, at(191)));
    }
}
