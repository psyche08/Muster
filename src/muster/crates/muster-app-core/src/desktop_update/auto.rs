//! Unattended update policy (ADR 0021, cadence and install timing from
//! ADR 0021). The shell only stores the owner's on/off choice; this decides
//! when to check, download and install, reusing the same signed feed,
//! verified package and daemon lease as the manual buttons.
use std::time::{Duration, Instant};

/// Delay before the first check, so startup and reconnects settle first.
pub const FIRST_CHECK: Duration = Duration::from_secs(120);
/// Between feed checks: every hour (ADR 0021).
pub const CHECK_EVERY: Duration = Duration::from_secs(3600);
/// How often a downloaded update looks again for a moment with no work in
/// progress. Short, so the restart follows the end of that work closely.
pub const TICK: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
pub struct Schedule {
    /// Bumped on every on/off change; ticks from an older loop are ignored.
    pub generation: u64,
    pub next_check: Option<Instant>,
    /// An unattended install failed after stopping the service. Wait for the
    /// next check instead of stopping the daemon again every tick.
    pub install_failed: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Check,
    Download,
    Install,
    Wait,
}

pub struct Observed {
    pub can_check: bool,
    pub can_download: bool,
    pub can_install: bool,
    /// The core's own guards: no send, terminal, Locked Use or cover. Work
    /// running in the daemon (a CLI turn, a remote desktop) is the daemon's
    /// to report: it refuses the unattended lease, and the next tick retries.
    pub quiet: bool,
}

/// A downloaded update installs as soon as nothing is in progress; nobody
/// has to leave the keyboard alone first (ADR 0021 replaces archived ADR 0088's
/// 15-minute idle wait).
pub fn step(schedule: &Schedule, now: Instant, seen: &Observed) -> Step {
    if seen.can_install && !schedule.install_failed {
        return if seen.quiet {
            Step::Install
        } else {
            Step::Wait
        };
    }
    if seen.can_download {
        return Step::Download;
    }
    if seen.can_check && schedule.next_check.is_some_and(|at| now >= at) {
        return Step::Check;
    }
    Step::Wait
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen() -> Observed {
        Observed {
            can_check: true,
            can_download: false,
            can_install: false,
            quiet: true,
        }
    }

    #[test]
    fn checks_every_hour_and_only_when_due() {
        assert_eq!(CHECK_EVERY, Duration::from_secs(3600));
        let now = Instant::now();
        let mut schedule = Schedule::default();
        assert_eq!(step(&schedule, now, &seen()), Step::Wait);
        schedule.next_check = Some(now + TICK);
        assert_eq!(step(&schedule, now, &seen()), Step::Wait);
        schedule.next_check = Some(now);
        assert_eq!(step(&schedule, now, &seen()), Step::Check);
        let busy = Observed {
            can_check: false,
            ..seen()
        };
        assert_eq!(step(&schedule, now, &busy), Step::Wait);
    }

    #[test]
    fn downloads_an_available_update_at_once() {
        let schedule = Schedule::default();
        let available = Observed {
            can_download: true,
            ..seen()
        };
        assert_eq!(step(&schedule, Instant::now(), &available), Step::Download);
    }

    #[test]
    fn installs_at_once_unless_work_is_in_progress() {
        let schedule = Schedule::default();
        let now = Instant::now();
        let ready = Observed {
            can_install: true,
            ..seen()
        };
        // No idle period: a downloaded update installs on the next tick.
        assert_eq!(step(&schedule, now, &ready), Step::Install);
        let busy = Observed {
            quiet: false,
            ..ready
        };
        assert_eq!(step(&schedule, now, &busy), Step::Wait);
        // A busy Mac keeps the downloaded update instead of checking again.
        let later = Schedule {
            next_check: Some(now),
            ..Default::default()
        };
        assert_eq!(
            step(
                &later,
                now,
                &Observed {
                    can_install: true,
                    quiet: false,
                    ..seen()
                }
            ),
            Step::Wait
        );
    }

    #[test]
    fn a_failed_install_waits_for_the_next_check() {
        let now = Instant::now();
        let schedule = Schedule {
            next_check: Some(now + CHECK_EVERY),
            install_failed: true,
            ..Default::default()
        };
        let ready = Observed {
            can_install: true,
            ..seen()
        };
        assert_eq!(step(&schedule, now, &ready), Step::Wait);
        let later = Schedule {
            next_check: Some(now),
            ..schedule
        };
        assert_eq!(step(&later, now, &ready), Step::Check);
    }
}
