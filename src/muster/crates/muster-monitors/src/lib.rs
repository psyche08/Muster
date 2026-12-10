//! Display brightness rules for Muster's Displays (ADR 0421).
//!
//! Everything here is a decision, not an action. The crate never touches a
//! display, a clock, a file or a thread: the monitors helper
//! (`muster-panel --monitors`) performs DisplayServices, DDC/CI and gamma
//! calls, musterd keeps the store and the clock, and both ask this crate what
//! to do next.
//!
//! - [`control`]: the method order (DisplayServices, then DDC/CI, then
//!   gamma), verification tolerances, desired versus applied levels,
//!   latest-wins writes per display and the DDC circuit breaker.
//! - [`ddc`]: DDC/CI VCP 0x10 frames, checksums and the reply parser, for
//!   chip 0x37 and 0xB7 (behind an MCDP29xx bridge).
//! - [`quiet`]: when no DDC request may be sent (lock, unlock, wake,
//!   reconfiguration, covers, lock-together) and what a read returns then.
//! - [`restore`]: the restore record, guarded capture, latest-wins origin,
//!   pending restores, and the dim and restore state machines.
//! - [`disconnect`]: the last-display guard and the disconnected list.
//! - [`recover`]: when and which display to reconnect once no display is
//!   left active (ADR 0448).
//! - [`inventory`]: display records keyed by UUID, refresh coalescing and
//!   the Settings detail line.
//! - [`outcome`]: typed per-display and per-Mac results.
//!
//! Times are [`Mono`] stamps on the caller's monotonic clock and wall-clock
//! Unix milliseconds where a value is persisted. Levels are fractions in
//! `0.0..=1.0`.

pub mod control;
pub mod ddc;
pub mod disconnect;
pub mod inventory;
pub mod outcome;
pub mod quiet;
pub mod recover;
pub mod restore;

use std::time::Duration;

/// A monotonic instant, in milliseconds on the caller's clock. The crate
/// compares stamps it is given and never reads a clock itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Mono(pub u64);

impl Mono {
    /// This instant plus `duration`, saturating.
    pub fn after(self, duration: Duration) -> Mono {
        let millis = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        Mono(self.0.saturating_add(millis))
    }

    /// How long after `earlier` this instant is; zero if it is not later.
    pub fn since(self, earlier: Mono) -> Duration {
        Duration::from_millis(self.0.saturating_sub(earlier.0))
    }
}

/// Whether a display UUID is in the form `CGDisplayCreateUUIDFromDisplayID`
/// renders: 36 characters of hex digits and dashes. Records keyed by
/// anything else are dropped when they are read back.
pub fn valid_uuid(uuid: &str) -> bool {
    uuid.len() == 36 && uuid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// Whether `level` is a brightness fraction this crate accepts.
pub fn valid_level(level: f32) -> bool {
    level.is_finite() && (0.0..=1.0).contains(&level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_arithmetic_saturates() {
        assert_eq!(Mono(5).after(Duration::from_millis(10)), Mono(15));
        assert_eq!(Mono(u64::MAX).after(Duration::from_secs(1)), Mono(u64::MAX));
        assert_eq!(Mono(15).since(Mono(5)), Duration::from_millis(10));
        assert_eq!(Mono(5).since(Mono(15)), Duration::ZERO);
    }

    #[test]
    fn uuids_and_levels_are_validated() {
        assert!(valid_uuid("6B7E6A1C-2C4F-4B8A-9E77-0A1B2C3D4E5F"));
        assert!(!valid_uuid("6B7E6A1C-2C4F-4B8A-9E77-0A1B2C3D4E5"));
        assert!(!valid_uuid("../../6B7E6A1C-2C4F-4B8A-9E77-0A1B2C3D"));
        assert!(valid_level(0.0) && valid_level(1.0) && valid_level(0.5));
        assert!(!valid_level(-0.01) && !valid_level(1.01) && !valid_level(f32::NAN));
    }
}
