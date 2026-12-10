//! Typed results of dims, restores and remote level changes (architecture
//! §7.5), per display and per Mac. They are codes: app-core renders their
//! text, and musterd sends them as they are.
//!
//! A target refuses a dim, and a remote level change, while it is locked or
//! covered; a value sent then is never queued, so it cannot land blind
//! after the unlock. A restore is never refused: on a locked target its
//! DisplayServices and gamma parts apply at once and only DDC waits, and
//! under a cover all of it waits ([`crate::restore::RestoreRun`]).

/// Why a target refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refusal {
    Locked,
    Covered,
}

/// One display's dim.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DimOutcome {
    /// DisplayServices or DDC at zero, verified.
    HardwareZero,
    /// Gamma at zero, verified.
    SoftwareBlack,
    /// Gamma written, read-back unverified.
    SoftwareBlackUnverified,
    /// Nothing could dim it.
    Unavailable,
    /// Only DDC could, and it is in its quiet window; nothing was changed.
    Deferred,
    Refused(Refusal),
}

/// One display's restore.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RestoreOutcome {
    Restored,
    /// Some part did not verify; the record keeps it and finishes later.
    RestoreUnverified,
    /// Nothing was outstanding.
    Unchanged,
    /// Waiting for the quiet window (DDC) or a cover's release; recorded.
    Deferred,
}

/// A Mac's state when a dim or a restore reaches it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Target {
    pub locked: bool,
    /// A privacy cover, Locked Use or a blackout is up.
    pub covered: bool,
}

/// Whether a target applies a dim at all. Checked once per request, before
/// any display is touched.
pub fn dim_admission(target: Target) -> Result<(), Refusal> {
    if target.covered {
        Err(Refusal::Covered)
    } else if target.locked {
        Err(Refusal::Locked)
    } else {
        Ok(())
    }
}

/// Whether a target applies another Mac's `set_level`. Local changes are
/// not refused for a lock; they wait as [`crate::control`] says.
pub fn remote_level_admission(target: Target) -> Result<(), Refusal> {
    dim_admission(target)
}

/// One Mac's result in the requester's outcome strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MacOutcome {
    Done,
    /// Done, at least one display with gamma.
    DoneSoftware,
    Unverified,
    Deferred,
    RefusedLocked,
    RefusedCovered,
    Unchanged,
    /// At least one display could not be dimmed; Retry keeps saved levels.
    Failed,
}

/// Folds a Mac's per-display dim results, the most pressing first.
pub fn dim_summary(displays: &[DimOutcome]) -> MacOutcome {
    let any = |wanted: DimOutcome| displays.contains(&wanted);
    if displays.is_empty() {
        MacOutcome::Unchanged
    } else if any(DimOutcome::Refused(Refusal::Covered)) {
        MacOutcome::RefusedCovered
    } else if any(DimOutcome::Refused(Refusal::Locked)) {
        MacOutcome::RefusedLocked
    } else if any(DimOutcome::Unavailable) {
        MacOutcome::Failed
    } else if any(DimOutcome::SoftwareBlackUnverified) {
        MacOutcome::Unverified
    } else if any(DimOutcome::Deferred) {
        MacOutcome::Deferred
    } else if any(DimOutcome::SoftwareBlack) {
        MacOutcome::DoneSoftware
    } else {
        MacOutcome::Done
    }
}

/// Folds a Mac's per-display restore results, the most pressing first.
pub fn restore_summary(displays: &[RestoreOutcome]) -> MacOutcome {
    if displays.contains(&RestoreOutcome::RestoreUnverified) {
        MacOutcome::Unverified
    } else if displays.contains(&RestoreOutcome::Deferred) {
        MacOutcome::Deferred
    } else if displays.contains(&RestoreOutcome::Restored) {
        MacOutcome::Done
    } else {
        MacOutcome::Unchanged
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mono;
    use crate::quiet::{Quiet, Signal};
    use crate::restore::tests::{DISPLAY, Fake, NATIVE, OTHER, mac};
    use crate::restore::{DdcReach, Hardware, Reach, Record};

    /// A locked Mac refuses a dim and records nothing; on Restore its
    /// DisplayServices and gamma displays come back at once and its DDC
    /// display waits, recorded, until the quiet window opens.
    #[test]
    fn locked_refuses_dim_defers_only_ddc_restore() {
        let gamma_only = "0A000000-0000-4000-8000-00000000000A";
        let reach_ddc = |quiet: &Quiet, now: Mono| Reach {
            display_services: false,
            ddc: if quiet.ddc(now).is_ok() {
                DdcReach::Ready
            } else {
                DdcReach::Quiet
            },
            gamma: true,
        };
        let gamma = Reach {
            display_services: false,
            ddc: DdcReach::Unavailable,
            gamma: true,
        };
        let mut quiet = Quiet::new(Mono(0));
        let mut record = Record::default();
        let mut builtin = Fake::new(Some(Hardware::DisplayServices(0.8)));
        let mut ddc = Fake::new(Some(Hardware::Ddc { raw: 50, max: 100 }));
        let mut software = Fake::new(None);
        let unlocked = Target::default();
        let locked = Target {
            locked: true,
            covered: false,
        };

        // Dimmed while unlocked.
        let now = Mono(5_000);
        assert_eq!(dim_admission(unlocked), Ok(()));
        let dims = [
            builtin.dim(&mut record, DISPLAY, mac(1), NATIVE),
            ddc.dim(&mut record, OTHER, mac(1), reach_ddc(&quiet, now)),
            software.dim(&mut record, gamma_only, mac(1), gamma),
        ];
        assert_eq!(
            dims,
            [
                DimOutcome::HardwareZero,
                DimOutcome::HardwareZero,
                DimOutcome::SoftwareBlack
            ]
        );
        assert_eq!(dim_summary(&dims), MacOutcome::DoneSoftware);

        // Locked: a dim is refused before any display is touched.
        quiet.signal(Signal::Locked, Mono(10_000));
        let before = record.clone();
        assert_eq!(dim_admission(locked), Err(Refusal::Locked));
        assert_eq!(remote_level_admission(locked), Err(Refusal::Locked));
        assert_eq!(
            dim_summary(&[DimOutcome::Refused(Refusal::Locked); 3]),
            MacOutcome::RefusedLocked
        );
        assert_eq!(record, before);

        // Restore while locked.
        let now = Mono(11_000);
        let restores = [
            builtin.restore(&mut record, DISPLAY, mac(1), NATIVE, false),
            ddc.restore(&mut record, OTHER, mac(1), reach_ddc(&quiet, now), false),
            software.restore(&mut record, gamma_only, mac(1), gamma, false),
        ];
        assert_eq!(
            restores,
            [
                RestoreOutcome::Restored,
                RestoreOutcome::Deferred,
                RestoreOutcome::Restored
            ]
        );
        assert_eq!(restore_summary(&restores), MacOutcome::Deferred);
        assert_eq!(builtin.hardware, Some(Hardware::DisplayServices(0.8)));
        assert_eq!(software.scale, 1.0);
        assert_eq!(ddc.hardware, Some(Hardware::Ddc { raw: 0, max: 100 }));
        assert!(!ddc.log.iter().any(|s| s == "write-hardware 0.5"));
        let pending = record.pending_restores();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].0, OTHER);
        assert!(pending[0].1.ddc_only);

        // Unlocked and settled: the recorded restore finishes.
        quiet.signal(Signal::Unlocked, Mono(20_000));
        let now = Mono(23_000);
        let requester = pending[0].1.requester;
        assert_eq!(
            ddc.restore(&mut record, OTHER, requester, reach_ddc(&quiet, now), false),
            RestoreOutcome::Restored
        );
        assert_eq!(ddc.hardware, Some(Hardware::Ddc { raw: 50, max: 100 }));
        assert!(record.is_empty());
    }

    #[test]
    fn covered_refuses_before_locked_and_restore_waits() {
        let both = Target {
            locked: true,
            covered: true,
        };
        assert_eq!(dim_admission(both), Err(Refusal::Covered));
        let mut record = Record::default();
        let mut display = Fake::new(Some(Hardware::DisplayServices(0.5)));
        display.dim(&mut record, DISPLAY, mac(1), NATIVE);
        assert_eq!(
            display.restore(&mut record, DISPLAY, mac(1), NATIVE, both.covered),
            RestoreOutcome::Deferred
        );
        assert_eq!(display.hardware, Some(Hardware::DisplayServices(0.0)));
    }

    #[test]
    fn summaries_put_the_most_pressing_first() {
        use DimOutcome as D;
        use RestoreOutcome as R;
        assert_eq!(dim_summary(&[]), MacOutcome::Unchanged);
        assert_eq!(dim_summary(&[D::HardwareZero]), MacOutcome::Done);
        assert_eq!(
            dim_summary(&[D::HardwareZero, D::Unavailable, D::SoftwareBlack]),
            MacOutcome::Failed
        );
        assert_eq!(
            dim_summary(&[D::SoftwareBlack, D::SoftwareBlackUnverified]),
            MacOutcome::Unverified
        );
        assert_eq!(
            dim_summary(&[D::SoftwareBlack, D::Deferred]),
            MacOutcome::Deferred
        );
        assert_eq!(restore_summary(&[]), MacOutcome::Unchanged);
        assert_eq!(
            restore_summary(&[R::Unchanged, R::Restored]),
            MacOutcome::Done
        );
        assert_eq!(
            restore_summary(&[R::Deferred, R::RestoreUnverified]),
            MacOutcome::Unverified
        );
    }
}
