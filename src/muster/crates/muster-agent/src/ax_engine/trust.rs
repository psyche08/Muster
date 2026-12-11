//! Whether the daemon may drive a desktop app, and how a refusal is named
//! (ADR 0414).
//!
//! Three facts used to collapse into one "identity check failed": the
//! daemon's Accessibility trust, a locked screen, and the target's code
//! signature. They need different fixes. macOS can report a trusted
//! process as untrusted while the screen is locked, and a fresh process
//! can see a transient denial before TCC answers, so an untrusted reading
//! is read again for a short while and then explained by the lock first.
//!
//! The lock only explains an untrusted reading. It is never a pre-check:
//! Locked Use drives apps behind the lock (ADR 0131, ADR 0351).
use std::time::Duration;

use crate::Error;
use crate::ax_engine::failure::{AxFailure, Kind};

/// How long an untrusted reading is read again before it counts.
pub const SETTLE: Duration = Duration::from_millis(1500);
/// How often it is read again meanwhile.
pub const INTERVAL: Duration = Duration::from_millis(100);

/// Why the daemon may not drive the target, in the order they are checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Untrusted while the screen is locked: macOS may say so behind the
    /// lock, so the lock is the first thing to remove.
    ScreenLocked,
    /// Untrusted with the screen unlocked, after the reading settled.
    PermissionMissing,
    /// The process is not the app its profile names.
    SignatureMismatch,
}

impl Refusal {
    /// The refusal for these facts, or `None` to proceed. `trusted` is the
    /// settled Accessibility reading.
    pub fn of(trusted: bool, screen_locked: bool, signature_matches: bool) -> Option<Self> {
        if !trusted {
            Some(if screen_locked {
                Self::ScreenLocked
            } else {
                Self::PermissionMissing
            })
        } else if !signature_matches {
            Some(Self::SignatureMismatch)
        } else {
            None
        }
    }

    /// The service error, with `provider` naming the app.
    pub fn into_error(self, provider: &str) -> Error {
        match self {
            Self::ScreenLocked => AxFailure::new(Kind::ScreenLocked, "trust").into_error(
                "Accessibility reads as not granted while the screen is locked; unlock the Mac and try again",
            ),
            Self::PermissionMissing => AxFailure::new(Kind::PermissionMissing, "trust")
                .into_error(
                    "musterd lacks Accessibility permission, or its grant is stale; turn Muster off and on in System Settings › Privacy & Security › Accessibility",
                ),
            Self::SignatureMismatch => {
                Error::Invalid(crate::display!(agent_errors::NOT_PROVIDER_DESKTOP_APP, provider = provider))
            }
        }
    }
}

/// Reads `trusted` until it says yes or [`SETTLE`] has passed, sleeping
/// [`INTERVAL`] between reads with `sleep`. A trusted process answers on
/// the first read and never waits.
pub fn settled(mut trusted: impl FnMut() -> bool, mut sleep: impl FnMut(Duration)) -> bool {
    let mut waited = Duration::ZERO;
    loop {
        if trusted() {
            return true;
        }
        if waited >= SETTLE {
            return false;
        }
        sleep(INTERVAL);
        waited += INTERVAL;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ax_engine::failure::Recovery;

    #[test]
    fn the_lock_explains_an_untrusted_reading_before_the_permission_does() {
        assert_eq!(Refusal::of(false, true, true), Some(Refusal::ScreenLocked));
        assert_eq!(Refusal::of(false, true, false), Some(Refusal::ScreenLocked));
        assert_eq!(
            Refusal::of(false, false, true),
            Some(Refusal::PermissionMissing)
        );
        assert_eq!(
            Refusal::of(false, false, false),
            Some(Refusal::PermissionMissing)
        );
    }

    #[test]
    fn a_locked_screen_never_refuses_a_trusted_daemon() {
        // Locked Use drives apps behind the lock.
        assert_eq!(Refusal::of(true, true, true), None);
        assert_eq!(Refusal::of(true, false, true), None);
        assert_eq!(
            Refusal::of(true, true, false),
            Some(Refusal::SignatureMismatch)
        );
    }

    #[test]
    fn each_refusal_keeps_its_own_error_and_recovery() {
        assert!(matches!(
            Refusal::SignatureMismatch.into_error("codex"),
            Error::Invalid(m) if m == "the process is not the codex desktop app"
        ));
        for refusal in [Refusal::ScreenLocked, Refusal::PermissionMissing] {
            assert!(matches!(refusal.into_error("codex"), Error::Unavailable(_)));
        }
        assert_eq!(Kind::ScreenLocked.recovery(), Recovery::UnlockMac);
        assert_eq!(
            Kind::PermissionMissing.recovery(),
            Recovery::ToggleAccessibility
        );
    }

    #[test]
    fn an_untrusted_reading_is_read_again_until_it_settles() {
        let mut slept = Duration::ZERO;
        let mut reads = 0;
        assert!(!settled(
            || {
                reads += 1;
                false
            },
            |d| slept += d
        ));
        assert_eq!(slept, SETTLE);
        assert_eq!(reads, 16);
        // A transient denial that passes.
        let mut reads = 0;
        assert!(settled(
            || {
                reads += 1;
                reads == 3
            },
            |_| {}
        ));
        // A trusted process never waits.
        assert!(settled(|| true, |_| panic!("waited")));
    }
}
