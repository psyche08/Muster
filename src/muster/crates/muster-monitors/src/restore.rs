// Portions of this file are ported from Flowbar's
// Sources/Flowbar/Displays/DeskBrightness.swift (the saved hardware level and
// software baseline, the guard that never re-reads a dimmed display, and a
// restore that clears only what verifies), under the MIT License; the
// copyright notice and license text are in docs/third-party/flowbar-MIT.txt.

//! The restore record and the dim and restore state machines
//! (architecture §7.5, §7.8).
//!
//! musterd keeps one [`Record`] in kv `monitors.restore` and is its only
//! writer. For each display UUID an [`Entry`] holds the levels a desk-wide
//! dim replaced, who asked for the newest dim, and a restore that could not
//! finish yet.
//!
//! - **Commit before change.** [`DimRun`] and [`RestoreRun`] are driven one
//!   [`Step`] at a time. Every step that changes a display is preceded by a
//!   [`Step::Commit`] of what would be needed to undo it, and a failed commit
//!   ends the run before any change.
//! - **Guarded capture.** A dim reads and saves the current level only when
//!   the entry holds no outstanding dim. A second dim, or a Retry after a
//!   partial failure, never saves "black" as the level to restore, and a
//!   display at gamma 0 is never read for its baseline.
//! - **Latest-wins origin.** Each dim sets [`Origin::DeskDim`] to its own
//!   requester. A slider commit sets [`Origin::Slider`]: the dim is no longer
//!   in effect, so the release chord, which restores only the dims this Mac
//!   requested ([`Scope::RequestedBy`]), leaves it alone, while an ordinary
//!   Restore still returns the level from before the dim.
//! - **Pending restores.** A restore that cannot finish (DDC in its quiet
//!   window, a cover, an unverified write) keeps the unfinished parts and
//!   records [`PendingRestore`], so it completes later, across helper and
//!   musterd restarts. Requests apply in arrival order, so a newer dim or a
//!   newer slider commit drops a restore that is still waiting.
//! - **Locked, not covered:** DisplayServices and gamma parts restore at
//!   once; DDC parts wait ([`DdcReach::Quiet`]). **Covered:** the whole
//!   restore waits.
//! - **The record and the controller.** While an entry decides what its
//!   display shows ([`Entry::decides_level`]: a dim in effect or a restore
//!   waiting), [`crate::control::Controller`] puts no stored level back on
//!   that display, at start, on a reconnect or after a revert;
//!   [`Record::reverted`] says what it needs instead.
//!
//! An entry with [`Origin::DeskDim`] always holds a saved value: a run
//! commits a new dim origin only together with a captured level.

use std::collections::BTreeMap;

use muster_core::DeviceId;
use serde::{Deserialize, Serialize};

use crate::control::Method;
use crate::outcome::{DimOutcome, RestoreOutcome};

/// A saved hardware level.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Hardware {
    DisplayServices(f32),
    Ddc { raw: u16, max: u16 },
}

impl Hardware {
    pub fn method(self) -> Method {
        match self {
            Hardware::DisplayServices(_) => Method::DisplayServices,
            Hardware::Ddc { .. } => Method::Ddc,
        }
    }

    /// The same control at level zero.
    pub fn zero(self) -> Hardware {
        match self {
            Hardware::DisplayServices(_) => Hardware::DisplayServices(0.0),
            Hardware::Ddc { max, .. } => Hardware::Ddc { raw: 0, max },
        }
    }

    pub fn level(self) -> f32 {
        match self {
            Hardware::DisplayServices(level) => level,
            Hardware::Ddc { raw, max } => crate::ddc::Reading {
                current: raw,
                maximum: max,
            }
            .level(),
        }
    }

    fn valid(self) -> bool {
        match self {
            Hardware::DisplayServices(level) => crate::valid_level(level),
            Hardware::Ddc { raw, max } => max > 0 && raw <= max,
        }
    }
}

/// Who set the display's current state last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Origin {
    /// The person's own slider, key or a direct level request.
    Slider,
    /// A desk-wide dim. `requester` is the authenticated caller (this device
    /// for a local call), never a payload field; `request` only correlates
    /// replies and is never compared for order.
    DeskDim { requester: DeviceId, request: u64 },
}

/// A restore that has not finished yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingRestore {
    pub requester: DeviceId,
    pub request: u64,
    /// Only DDC parts remain, waiting for the quiet window.
    pub ddc_only: bool,
    /// Wall-clock Unix milliseconds when it was deferred.
    pub at: u64,
}

/// One display's entry.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// The hardware level a dim replaced.
    pub hardware: Option<Hardware>,
    /// The software scale a dim replaced (1.0 without a software level).
    pub gamma_scale: Option<f32>,
    /// Whether this Mac's helper applies a software scale for this display
    /// now: the dim's 0, or the person's level ([`Origin::Slider`]). False
    /// after every revert.
    pub gamma_applied: bool,
    pub origin: Origin,
    pub pending_restore: Option<PendingRestore>,
    /// Wall-clock Unix milliseconds of the last change.
    pub at: u64,
}

impl Entry {
    /// A dim is outstanding while its origin is a desk dim or a dim-time
    /// value is still saved. A [`Origin::Slider`] entry with nothing saved is
    /// not one.
    pub fn outstanding(&self) -> bool {
        matches!(self.origin, Origin::DeskDim { .. }) || self.saved()
    }

    fn saved(&self) -> bool {
        self.hardware.is_some() || self.gamma_scale.is_some()
    }

    /// Whether this entry, not the owner's desired level, decides what the
    /// display shows: a dim still in effect, or a restore still waiting.
    pub fn decides_level(&self) -> bool {
        matches!(self.origin, Origin::DeskDim { .. }) || self.pending_restore.is_some()
    }

    /// Whether the newest dim on this display, still in effect, came from
    /// `device`.
    pub fn dimmed_by(&self, device: &DeviceId) -> bool {
        matches!(self.origin, Origin::DeskDim { requester, .. } if requester == *device)
    }

    fn marker(at: u64) -> Entry {
        Entry {
            hardware: None,
            gamma_scale: None,
            gamma_applied: true,
            origin: Origin::Slider,
            pending_restore: None,
            at,
        }
    }

    fn valid(&self) -> bool {
        self.hardware.is_none_or(Hardware::valid)
            && self.gamma_scale.is_none_or(crate::valid_level)
            && (self.saved() || !self.outstanding() || self.pending_restore.is_some())
    }
}

/// Which outstanding dims a restore undoes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Every outstanding entry, whoever dimmed it: the panel's Restore,
    /// `restore_desk`, the CLI and every local restore.
    All,
    /// Only dims still in effect that this device requested: the release
    /// chord on that device, and a remote restore by a requester that no
    /// longer holds the Displays right.
    RequestedBy(DeviceId),
}

/// What a display needs after its gamma table reverted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reapply {
    /// Put the dim's gamma 0 back once the displays have settled.
    Dim,
    /// Put the person's software level back (the desired level).
    Desired,
    /// Finish this restore instead, so a revert under a lock is never
    /// blackened again.
    Restore(PendingRestore),
}

/// The restore record of this Mac's displays.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Record {
    entries: BTreeMap<String, Entry>,
}

impl Record {
    pub fn get(&self, uuid: &str) -> Option<&Entry> {
        self.entries.get(uuid)
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, &Entry)> {
        self.entries
            .iter()
            .map(|(uuid, entry)| (uuid.as_str(), entry))
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Applies a [`Step::Commit`]; persist the record afterwards.
    pub fn set(&mut self, uuid: &str, entry: Option<Entry>) {
        match entry {
            Some(entry) => self.entries.insert(uuid.to_owned(), entry),
            None => self.entries.remove(uuid),
        };
    }

    /// The displays a restore in `scope` undoes.
    pub fn restore_targets(&self, scope: Scope) -> Vec<String> {
        self.entries
            .iter()
            .filter(|(_, entry)| match scope {
                Scope::All => entry.outstanding(),
                Scope::RequestedBy(device) => entry.dimmed_by(&device),
            })
            .map(|(uuid, _)| uuid.clone())
            .collect()
    }

    /// Restores to finish once the displays have settled or a cover is gone.
    pub fn pending_restores(&self) -> Vec<(String, PendingRestore)> {
        self.entries
            .iter()
            .filter_map(|(uuid, entry)| Some((uuid.clone(), entry.pending_restore?)))
            .collect()
    }

    /// Whether `uuid`'s entry decides what the display shows
    /// ([`Entry::decides_level`]).
    pub fn decides_level(&self, uuid: &str) -> bool {
        self.entries.get(uuid).is_some_and(Entry::decides_level)
    }

    /// A slider level on `uuid` verified with `method`. Returns whether the
    /// record changed.
    ///
    /// - An entry with saved values keeps them (Restore still returns the
    ///   level from before the dim), but its dim is no longer in effect.
    /// - The person's level arrived after any restore still waiting, so that
    ///   restore is dropped: finishing it later would put the pre-dim level
    ///   over the newer one.
    /// - A software level below 1.0 is marked so that it is reapplied after a
    ///   revert. A hardware level clears the mark: the controller sets any
    ///   software scale back to 1.0 before it writes one.
    pub fn slider_committed(&mut self, uuid: &str, method: Method, level: f32, at: u64) -> bool {
        let applied = method == Method::Gamma && level < 1.0;
        let before = self.entries.get(uuid).copied();
        let after = match before {
            Some(mut entry) => {
                entry.origin = Origin::Slider;
                entry.gamma_applied = applied;
                entry.pending_restore = None;
                entry.at = at;
                (entry.saved() || entry.gamma_applied).then_some(entry)
            }
            None if applied => Some(Entry::marker(at)),
            None => None,
        };
        self.set(uuid, after);
        before != after
    }

    /// Every gamma table reverted (the helper exited, or a cover was
    /// released). Marks nothing applied and says what each display needs.
    /// [`crate::control::Controller::reverted`] runs for the same revert and
    /// skips the displays answered with [`Reapply::Dim`] or
    /// [`Reapply::Restore`]; [`Reapply::Desired`] needs nothing beyond the
    /// controller's own reapply.
    pub fn reverted(&mut self) -> Vec<(String, Reapply)> {
        let mut needs = Vec::new();
        for (uuid, entry) in &mut self.entries {
            let need = if let Some(pending) = entry.pending_restore {
                Some(Reapply::Restore(pending))
            } else if matches!(entry.origin, Origin::DeskDim { .. }) && entry.gamma_scale.is_some()
            {
                Some(Reapply::Dim)
            } else if entry.gamma_applied {
                Some(Reapply::Desired)
            } else {
                None
            };
            entry.gamma_applied = false;
            if let Some(need) = need {
                needs.push((uuid.clone(), need));
            }
        }
        needs
    }

    /// A reapplied software scale verified on `uuid`.
    pub fn gamma_reapplied(&mut self, uuid: &str) {
        if let Some(entry) = self.entries.get_mut(uuid) {
            entry.gamma_applied = true;
        }
    }

    /// The kv value of `monitors.restore`.
    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// Reads kv `monitors.restore` back, one entry at a time. An entry that
    /// does not parse (a variant from a newer build, a `null` level, a hand
    /// edit) or has an invalid UUID or level is dropped on its own: a level
    /// that cannot be read back cannot be put back either, and the other
    /// displays keep theirs. Unreadable text reads as an empty record.
    pub fn decode(bytes: &[u8]) -> Record {
        let raw: BTreeMap<String, serde_json::Value> =
            serde_json::from_slice(bytes).unwrap_or_default();
        let entries = raw
            .into_iter()
            .filter_map(|(uuid, value)| {
                let entry: Entry = serde_json::from_value(value).ok()?;
                (crate::valid_uuid(&uuid) && entry.valid()).then_some((uuid, entry))
            })
            .collect();
        Record { entries }
    }
}

/// What a display can do for a dim or a restore right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reach {
    /// DisplayServices can change it.
    pub display_services: bool,
    pub ddc: DdcReach,
    /// Gamma works on it.
    pub gamma: bool,
}

/// Whether a run may use DDC on a display. musterd takes it from
/// [`crate::control::Controller::ddc_reach`], which also holds the breaker.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DdcReach {
    /// No DDC channel, "Use DDC/CI" off, or the breaker backing off or
    /// switched to gamma.
    #[default]
    Unavailable,
    /// [`crate::quiet::Quiet::ddc`] allows a request now.
    Ready,
    /// Paused by the quiet rules, a lock included: wait.
    Quiet,
}

/// How a write ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Written {
    Verified,
    /// Written, but the read-back did not match.
    Unverified,
    /// The call failed.
    Failed,
}

/// The next thing a run needs done. Answer it with [`Answer`].
///
/// The display's [`crate::control::Controller`] hears about every step that
/// reaches the display: a DDC read or write is bracketed by
/// [`ddc_started`] and [`ddc_finished`] (a write first waits for
/// [`ddc_write_at`]), and a gamma write is reported with [`gamma_written`].
///
/// [`ddc_started`]: crate::control::Controller::ddc_started
/// [`ddc_finished`]: crate::control::Controller::ddc_finished
/// [`ddc_write_at`]: crate::control::Controller::ddc_write_at
/// [`gamma_written`]: crate::control::Controller::gamma_written
#[derive(Clone, Debug, PartialEq)]
pub enum Step<O> {
    /// Read the display's current level with DisplayServices or DDC;
    /// answer [`Answer::Hardware`].
    ReadHardware(Method),
    /// Read the software scale in effect; answer [`Answer::Gamma`].
    ReadGamma,
    /// Persist this entry for the display (`None` removes it) before
    /// anything else; answer [`Answer::Committed`].
    Commit(Option<Entry>),
    /// Write this hardware level and verify it; answer [`Answer::Written`].
    WriteHardware(Hardware),
    /// Apply this gamma scale and verify it; answer [`Answer::Written`].
    WriteGamma(f32),
    Done(O),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    Hardware(Option<Hardware>),
    Gamma(Option<f32>),
    Committed(bool),
    Written(Written),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum DimState {
    Start,
    Capturing,
    CommittingDim,
    ZeroingHardware,
    ReadingGamma,
    CommittingGamma,
    ZeroingGamma,
    CommittingApplied(DimOutcome),
    Done(DimOutcome),
}

/// One display's part of a dim, after the Mac admitted it
/// ([`crate::outcome::dim_admission`]).
#[derive(Clone, Debug)]
pub struct DimRun {
    entry: Entry,
    capture: bool,
    reach: Reach,
    state: DimState,
}

impl DimRun {
    /// `current` is the display's entry now; the dim's origin is
    /// `requester`, `request`; `at` is wall-clock Unix milliseconds.
    pub fn new(
        current: Option<&Entry>,
        requester: DeviceId,
        request: u64,
        reach: Reach,
        at: u64,
    ) -> DimRun {
        let capture = !current.is_some_and(Entry::outstanding);
        let mut entry = match current {
            Some(entry) if !capture => *entry,
            // A slider marker keeps saying a software level is applied.
            Some(entry) => Entry {
                gamma_applied: entry.gamma_applied,
                ..Entry::marker(at)
            },
            None => Entry {
                gamma_applied: false,
                ..Entry::marker(at)
            },
        };
        entry.origin = Origin::DeskDim { requester, request };
        // Arrival order: this dim supersedes a restore still waiting.
        entry.pending_restore = None;
        entry.at = at;
        DimRun {
            entry,
            capture,
            reach,
            state: DimState::Start,
        }
    }

    pub fn start(&mut self) -> Step<DimOutcome> {
        if !self.capture {
            return self.commit(DimState::CommittingDim);
        }
        let hardware = if self.reach.display_services {
            Some(Method::DisplayServices)
        } else if self.reach.ddc == DdcReach::Ready {
            Some(Method::Ddc)
        } else {
            None
        };
        match hardware {
            Some(method) => {
                self.state = DimState::Capturing;
                Step::ReadHardware(method)
            }
            None => self.gamma_fallback(),
        }
    }

    pub fn next(&mut self, answer: Answer) -> Step<DimOutcome> {
        match (self.state, answer) {
            (DimState::Capturing, Answer::Hardware(level)) => match level.filter(|h| h.valid()) {
                Some(level) => {
                    self.entry.hardware = Some(level);
                    self.commit(DimState::CommittingDim)
                }
                None => self.gamma_fallback(),
            },
            (DimState::CommittingDim, Answer::Committed(true)) => self.zero(),
            (DimState::ZeroingHardware, Answer::Written(Written::Verified)) => {
                self.done(DimOutcome::HardwareZero)
            }
            (DimState::ZeroingHardware, Answer::Written(_)) => self.gamma_fallback(),
            (DimState::ReadingGamma, Answer::Gamma(scale)) => {
                match scale.filter(|s| crate::valid_level(*s)) {
                    Some(scale) => {
                        self.entry.gamma_scale = Some(scale);
                        self.commit(DimState::CommittingGamma)
                    }
                    None => self.done(self.unreachable()),
                }
            }
            (DimState::CommittingGamma, Answer::Committed(true)) => self.zero_gamma(),
            (DimState::ZeroingGamma, Answer::Written(Written::Failed)) => {
                self.done(DimOutcome::Unavailable)
            }
            (DimState::ZeroingGamma, Answer::Written(written)) => {
                let outcome = if written == Written::Verified {
                    DimOutcome::SoftwareBlack
                } else {
                    DimOutcome::SoftwareBlackUnverified
                };
                self.entry.gamma_applied = true;
                self.commit(DimState::CommittingApplied(outcome))
            }
            (DimState::CommittingApplied(outcome), Answer::Committed(_)) => self.done(outcome),
            // A failed commit ends the run before the change it guards.
            (DimState::CommittingDim | DimState::CommittingGamma, Answer::Committed(false)) => {
                self.done(DimOutcome::Unavailable)
            }
            (DimState::Done(outcome), _) => Step::Done(outcome),
            _ => self.done(DimOutcome::Unavailable),
        }
    }

    fn commit(&mut self, state: DimState) -> Step<DimOutcome> {
        self.state = state;
        Step::Commit(Some(self.entry))
    }

    fn zero(&mut self) -> Step<DimOutcome> {
        if self.entry.gamma_scale.is_some() {
            // The dim already fell back to gamma: stay there.
            return self.zero_gamma();
        }
        match self.entry.hardware {
            Some(level) if self.reaches(level) => {
                self.state = DimState::ZeroingHardware;
                Step::WriteHardware(level.zero())
            }
            _ => self.gamma_fallback(),
        }
    }

    fn gamma_fallback(&mut self) -> Step<DimOutcome> {
        if !self.reach.gamma {
            return self.done(self.unreachable());
        }
        if self.entry.gamma_scale.is_some() {
            return self.zero_gamma();
        }
        self.state = DimState::ReadingGamma;
        Step::ReadGamma
    }

    fn zero_gamma(&mut self) -> Step<DimOutcome> {
        self.state = DimState::ZeroingGamma;
        Step::WriteGamma(0.0)
    }

    fn reaches(&self, level: Hardware) -> bool {
        match level {
            Hardware::DisplayServices(_) => self.reach.display_services,
            Hardware::Ddc { .. } => self.reach.ddc == DdcReach::Ready,
        }
    }

    /// Nothing could dim the display: worth waiting only when DDC is merely
    /// in its quiet window.
    fn unreachable(&self) -> DimOutcome {
        if !self.reach.display_services && self.reach.ddc == DdcReach::Quiet {
            DimOutcome::Deferred
        } else {
            DimOutcome::Unavailable
        }
    }

    fn done(&mut self, outcome: DimOutcome) -> Step<DimOutcome> {
        self.state = DimState::Done(outcome);
        Step::Done(outcome)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum RestoreState {
    Start,
    CommittingCovered,
    Gamma,
    Hardware,
    Committing(RestoreOutcome),
    Done(RestoreOutcome),
}

/// One display's part of a restore. Restore is never refused: under a cover
/// it is deferred and recorded.
#[derive(Clone, Debug)]
pub struct RestoreRun {
    entry: Option<Entry>,
    pending: PendingRestore,
    reach: Reach,
    covered: bool,
    deferred: bool,
    unverified: bool,
    state: RestoreState,
}

impl RestoreRun {
    /// `requester` and `request` identify the restore (from the
    /// authenticated caller, or from the [`PendingRestore`] it finishes).
    pub fn new(
        current: Option<&Entry>,
        requester: DeviceId,
        request: u64,
        reach: Reach,
        covered: bool,
        at: u64,
    ) -> RestoreRun {
        RestoreRun {
            entry: current.copied(),
            pending: PendingRestore {
                requester,
                request,
                ddc_only: false,
                at,
            },
            reach,
            covered,
            deferred: false,
            unverified: false,
            state: RestoreState::Start,
        }
    }

    pub fn start(&mut self) -> Step<RestoreOutcome> {
        let Some(entry) = self.entry.as_mut().filter(|e| e.outstanding()) else {
            return self.done(RestoreOutcome::Unchanged);
        };
        if !entry.saved() {
            // A dim origin with nothing saved: nothing to put back.
            self.state = RestoreState::Committing(RestoreOutcome::Unchanged);
            return Step::Commit(None);
        }
        if self.covered {
            entry.pending_restore = Some(self.pending);
            entry.at = self.pending.at;
            self.state = RestoreState::CommittingCovered;
            return Step::Commit(Some(*entry));
        }
        self.restore_gamma()
    }

    pub fn next(&mut self, answer: Answer) -> Step<RestoreOutcome> {
        match (self.state, answer) {
            (RestoreState::CommittingCovered, Answer::Committed(true)) => {
                self.done(RestoreOutcome::Deferred)
            }
            (RestoreState::CommittingCovered, Answer::Committed(false)) => {
                self.done(RestoreOutcome::RestoreUnverified)
            }
            (RestoreState::Gamma, Answer::Written(written)) => {
                if written != Written::Verified {
                    self.unverified = true;
                } else if let Some(entry) = self.entry.as_mut() {
                    // The software level the dim replaced is back; below
                    // 1.0 it stays applied and is reapplied after a revert.
                    entry.gamma_applied = entry.gamma_scale.is_some_and(|scale| scale < 1.0);
                    entry.gamma_scale = None;
                }
                self.restore_hardware()
            }
            (RestoreState::Hardware, Answer::Written(written)) => {
                if written == Written::Verified {
                    if let Some(entry) = self.entry.as_mut() {
                        entry.hardware = None;
                    }
                } else {
                    self.unverified = true;
                }
                self.finish()
            }
            (RestoreState::Committing(outcome), Answer::Committed(true)) => self.done(outcome),
            (RestoreState::Committing(_), Answer::Committed(false)) => {
                self.done(RestoreOutcome::RestoreUnverified)
            }
            (RestoreState::Done(outcome), _) => Step::Done(outcome),
            _ => self.done(RestoreOutcome::RestoreUnverified),
        }
    }

    fn restore_gamma(&mut self) -> Step<RestoreOutcome> {
        let scale = self.entry.and_then(|e| e.gamma_scale);
        match scale {
            Some(scale) if self.reach.gamma => {
                self.state = RestoreState::Gamma;
                Step::WriteGamma(scale)
            }
            Some(_) => {
                self.unverified = true;
                self.restore_hardware()
            }
            None => self.restore_hardware(),
        }
    }

    fn restore_hardware(&mut self) -> Step<RestoreOutcome> {
        let Some(level) = self.entry.and_then(|e| e.hardware) else {
            return self.finish();
        };
        let ready = match level {
            Hardware::DisplayServices(_) => self.reach.display_services,
            Hardware::Ddc { .. } => match self.reach.ddc {
                DdcReach::Ready => true,
                DdcReach::Quiet => {
                    self.deferred = true;
                    return self.finish();
                }
                DdcReach::Unavailable => false,
            },
        };
        if !ready {
            self.unverified = true;
            return self.finish();
        }
        self.state = RestoreState::Hardware;
        Step::WriteHardware(level)
    }

    fn finish(&mut self) -> Step<RestoreOutcome> {
        let Some(mut entry) = self.entry else {
            return self.done(RestoreOutcome::Unchanged);
        };
        entry.at = self.pending.at;
        if !entry.saved() {
            // Everything verified. A software level the dim replaced is
            // applied again and stays marked for reapplying.
            self.state = RestoreState::Committing(RestoreOutcome::Restored);
            let marker = entry.gamma_applied.then(|| Entry::marker(self.pending.at));
            return Step::Commit(marker);
        }
        let ddc_only = entry.gamma_scale.is_none()
            && matches!(entry.hardware, Some(Hardware::Ddc { .. }))
            && !self.unverified;
        entry.pending_restore = Some(PendingRestore {
            ddc_only,
            ..self.pending
        });
        let outcome = if self.unverified {
            RestoreOutcome::RestoreUnverified
        } else {
            RestoreOutcome::Deferred
        };
        self.state = RestoreState::Committing(outcome);
        Step::Commit(Some(entry))
    }

    fn done(&mut self, outcome: RestoreOutcome) -> Step<RestoreOutcome> {
        self.state = RestoreState::Done(outcome);
        Step::Done(outcome)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const DISPLAY: &str = "0D000000-0000-4000-8000-00000000000D";
    pub(crate) const OTHER: &str = "0F000000-0000-4000-8000-00000000000F";

    pub(crate) fn mac(n: u8) -> DeviceId {
        DeviceId([n; 32])
    }

    /// A display the runs drive: its current levels and what works.
    #[derive(Clone, Debug)]
    pub(crate) struct Fake {
        pub hardware: Option<Hardware>,
        pub scale: f32,
        pub hardware_writes: Written,
        pub gamma_writes: Written,
        pub commits: bool,
        /// Every step, in order.
        pub log: Vec<String>,
    }

    impl Fake {
        pub(crate) fn new(hardware: Option<Hardware>) -> Fake {
            Fake {
                hardware,
                scale: 1.0,
                hardware_writes: Written::Verified,
                gamma_writes: Written::Verified,
                commits: true,
                log: Vec::new(),
            }
        }

        fn answer<O: std::fmt::Debug>(
            &mut self,
            step: &Step<O>,
            record: &mut Record,
            uuid: &str,
        ) -> Answer {
            self.log.push(match step {
                Step::ReadHardware(_) => "read-hardware".into(),
                Step::ReadGamma => "read-gamma".into(),
                Step::Commit(_) => "commit".into(),
                Step::WriteHardware(level) => format!("write-hardware {}", level.level()),
                Step::WriteGamma(scale) => format!("write-gamma {scale}"),
                Step::Done(outcome) => format!("done {outcome:?}"),
            });
            match step {
                Step::ReadHardware(_) => Answer::Hardware(self.hardware),
                Step::ReadGamma => Answer::Gamma(Some(self.scale)),
                Step::Commit(entry) => {
                    if self.commits {
                        record.set(uuid, *entry);
                    }
                    Answer::Committed(self.commits)
                }
                Step::WriteHardware(level) => {
                    if self.hardware_writes != Written::Failed {
                        self.hardware = Some(*level);
                    }
                    Answer::Written(self.hardware_writes)
                }
                Step::WriteGamma(scale) => {
                    if self.gamma_writes != Written::Failed {
                        self.scale = *scale;
                    }
                    Answer::Written(self.gamma_writes)
                }
                Step::Done(_) => unreachable!(),
            }
        }

        pub(crate) fn dim(
            &mut self,
            record: &mut Record,
            uuid: &str,
            requester: DeviceId,
            reach: Reach,
        ) -> DimOutcome {
            let mut run = DimRun::new(record.get(uuid), requester, 1, reach, 1_000);
            let mut step = run.start();
            loop {
                if let Step::Done(outcome) = step {
                    self.log.push(format!("done {outcome:?}"));
                    return outcome;
                }
                let answer = self.answer(&step, record, uuid);
                step = run.next(answer);
            }
        }

        pub(crate) fn restore(
            &mut self,
            record: &mut Record,
            uuid: &str,
            requester: DeviceId,
            reach: Reach,
            covered: bool,
        ) -> RestoreOutcome {
            let mut run = RestoreRun::new(record.get(uuid), requester, 2, reach, covered, 2_000);
            let mut step = run.start();
            loop {
                if let Step::Done(outcome) = step {
                    self.log.push(format!("done {outcome:?}"));
                    return outcome;
                }
                let answer = self.answer(&step, record, uuid);
                step = run.next(answer);
            }
        }

        fn level(&self) -> f32 {
            self.hardware.map_or(0.0, Hardware::level)
        }
    }

    pub(crate) const NATIVE: Reach = Reach {
        display_services: true,
        ddc: DdcReach::Unavailable,
        gamma: true,
    };
    pub(crate) const GAMMA_ONLY: Reach = Reach {
        display_services: false,
        ddc: DdcReach::Unavailable,
        gamma: true,
    };
    pub(crate) const DDC_READY: Reach = Reach {
        display_services: false,
        ddc: DdcReach::Ready,
        gamma: true,
    };

    #[test]
    fn commit_before_change() {
        let mut record = Record::default();
        let mut display = Fake::new(Some(Hardware::DisplayServices(0.7)));
        assert_eq!(
            display.dim(&mut record, DISPLAY, mac(1), NATIVE),
            DimOutcome::HardwareZero
        );
        assert_eq!(
            display.log,
            [
                "read-hardware",
                "commit",
                "write-hardware 0",
                "done HardwareZero"
            ]
        );
        let entry = record.get(DISPLAY).unwrap();
        assert_eq!(entry.hardware, Some(Hardware::DisplayServices(0.7)));
        assert!(entry.dimmed_by(&mac(1)));

        // The gamma fallback commits its baseline before its own change.
        let mut record = Record::default();
        let mut display = Fake::new(Some(Hardware::DisplayServices(0.7)));
        display.hardware_writes = Written::Unverified;
        assert_eq!(
            display.dim(&mut record, DISPLAY, mac(1), NATIVE),
            DimOutcome::SoftwareBlack
        );
        assert_eq!(
            display.log,
            [
                "read-hardware",
                "commit",
                "write-hardware 0",
                "read-gamma",
                "commit",
                "write-gamma 0",
                "commit",
                "done SoftwareBlack"
            ]
        );
        let entry = record.get(DISPLAY).unwrap();
        assert_eq!(entry.gamma_scale, Some(1.0));
        assert!(entry.gamma_applied);

        // A commit that fails stops the run before any change.
        let mut record = Record::default();
        let mut display = Fake::new(Some(Hardware::DisplayServices(0.7)));
        display.commits = false;
        assert_eq!(
            display.dim(&mut record, DISPLAY, mac(1), NATIVE),
            DimOutcome::Unavailable
        );
        assert!(!display.log.iter().any(|s| s.starts_with("write")));
        assert_eq!(display.level(), 0.7);
        assert!(record.is_empty());
    }

    #[test]
    fn second_dim_keeps_original_level() {
        // Hardware path: Mac-A dims, then Mac-C dims again.
        let mut record = Record::default();
        let mut display = Fake::new(Some(Hardware::Ddc { raw: 70, max: 100 }));
        display.dim(&mut record, DISPLAY, mac(1), DDC_READY);
        assert_eq!(display.level(), 0.0);
        display.log.clear();
        assert_eq!(
            display.dim(&mut record, DISPLAY, mac(3), DDC_READY),
            DimOutcome::HardwareZero
        );
        assert_eq!(
            display.log,
            ["commit", "write-hardware 0", "done HardwareZero"],
            "no re-read of a dimmed display"
        );
        let entry = record.get(DISPLAY).unwrap();
        assert_eq!(entry.hardware, Some(Hardware::Ddc { raw: 70, max: 100 }));
        assert!(entry.dimmed_by(&mac(3)) && !entry.dimmed_by(&mac(1)));
        assert_eq!(
            display.restore(&mut record, DISPLAY, mac(2), DDC_READY, false),
            RestoreOutcome::Restored
        );
        assert_eq!(display.hardware, Some(Hardware::Ddc { raw: 70, max: 100 }));
        assert!(record.is_empty());

        // Gamma path, from a software level of 0.8: no gamma read at 0.
        let mut record = Record::default();
        let mut display = Fake::new(None);
        display.scale = 0.8;
        assert_eq!(
            display.dim(&mut record, DISPLAY, mac(1), GAMMA_ONLY),
            DimOutcome::SoftwareBlack
        );
        display.log.clear();
        display.dim(&mut record, DISPLAY, mac(3), GAMMA_ONLY);
        assert_eq!(
            display.log,
            ["commit", "write-gamma 0", "commit", "done SoftwareBlack"]
        );
        assert_eq!(record.get(DISPLAY).unwrap().gamma_scale, Some(0.8));
        display.restore(&mut record, DISPLAY, mac(2), GAMMA_ONLY, false);
        assert_eq!(display.scale, 0.8);
        // The software level is applied again and stays marked.
        assert_eq!(record.get(DISPLAY), Some(&Entry::marker(2_000)));

        // A Retry after a partial failure keeps the saved level too.
        let mut record = Record::default();
        let mut display = Fake::new(Some(Hardware::DisplayServices(0.6)));
        display.hardware_writes = Written::Failed;
        let broken = Reach {
            gamma: false,
            ..NATIVE
        };
        assert_eq!(
            display.dim(&mut record, DISPLAY, mac(1), broken),
            DimOutcome::Unavailable
        );
        display.hardware_writes = Written::Verified;
        display.hardware = Some(Hardware::DisplayServices(0.0));
        display.dim(&mut record, DISPLAY, mac(1), NATIVE);
        assert_eq!(
            record.get(DISPLAY).unwrap().hardware,
            Some(Hardware::DisplayServices(0.6))
        );
    }

    #[test]
    fn slider_entry_does_not_block_dim_save() {
        // A software level set with the slider is marked, not saved.
        let mut record = Record::default();
        assert!(record.slider_committed(DISPLAY, Method::Gamma, 0.6, 500));
        let marker = *record.get(DISPLAY).unwrap();
        assert!(!marker.outstanding());
        assert!(record.restore_targets(Scope::All).is_empty());
        let mut display = Fake::new(None);
        display.scale = 0.6;
        display.dim(&mut record, DISPLAY, mac(1), GAMMA_ONLY);
        assert_eq!(display.log[0], "read-gamma", "the first dim captures");
        assert_eq!(record.get(DISPLAY).unwrap().gamma_scale, Some(0.6));
        display.restore(&mut record, DISPLAY, mac(1), GAMMA_ONLY, false);
        assert_eq!(display.scale, 0.6);

        // On a hardware display too.
        let mut record = Record::default();
        record.set(
            DISPLAY,
            Some(Entry {
                gamma_applied: false,
                ..Entry::marker(500)
            }),
        );
        let mut display = Fake::new(Some(Hardware::DisplayServices(0.45)));
        display.dim(&mut record, DISPLAY, mac(1), NATIVE);
        assert_eq!(display.log[0], "read-hardware");
        assert_eq!(
            record.get(DISPLAY).unwrap().hardware,
            Some(Hardware::DisplayServices(0.45))
        );

        // Back to full software brightness, the marker goes.
        let mut record = Record::default();
        record.slider_committed(DISPLAY, Method::Gamma, 0.6, 500);
        assert!(record.slider_committed(DISPLAY, Method::Gamma, 1.0, 600));
        assert!(record.is_empty());
        assert!(!record.slider_committed(DISPLAY, Method::DisplayServices, 0.3, 700));
    }

    #[test]
    fn slider_after_a_dim_ends_it_but_restore_returns_the_old_level() {
        let mut record = Record::default();
        let mut display = Fake::new(Some(Hardware::DisplayServices(0.7)));
        display.dim(&mut record, DISPLAY, mac(1), NATIVE);
        display.hardware = Some(Hardware::DisplayServices(0.3));
        assert!(record.slider_committed(DISPLAY, Method::DisplayServices, 0.3, 1_500));
        let entry = record.get(DISPLAY).unwrap();
        assert_eq!(entry.origin, Origin::Slider);
        assert!(entry.outstanding(), "the dim-time level is still saved");
        assert!(
            record
                .restore_targets(Scope::RequestedBy(mac(1)))
                .is_empty()
        );
        assert_eq!(record.restore_targets(Scope::All), [DISPLAY]);
        display.restore(&mut record, DISPLAY, mac(2), NATIVE, false);
        assert_eq!(display.level(), 0.7);
        // A dim now finds it outstanding and does not save 0.3.
        let mut record = Record::default();
        display.dim(&mut record, DISPLAY, mac(1), NATIVE);
        record.slider_committed(DISPLAY, Method::DisplayServices, 0.3, 1_500);
        display.hardware = Some(Hardware::DisplayServices(0.3));
        display.dim(&mut record, DISPLAY, mac(3), NATIVE);
        assert_eq!(
            record.get(DISPLAY).unwrap().hardware,
            Some(Hardware::DisplayServices(0.7))
        );
    }

    #[test]
    fn entry_cleared_only_on_verify() {
        let mut record = Record::default();
        let mut display = Fake::new(Some(Hardware::DisplayServices(0.7)));
        display.dim(&mut record, DISPLAY, mac(1), NATIVE);
        display.hardware_writes = Written::Unverified;
        assert_eq!(
            display.restore(&mut record, DISPLAY, mac(1), NATIVE, false),
            RestoreOutcome::RestoreUnverified
        );
        let entry = record.get(DISPLAY).unwrap();
        assert_eq!(entry.hardware, Some(Hardware::DisplayServices(0.7)));
        let pending = entry.pending_restore.unwrap();
        assert!(!pending.ddc_only);
        assert_eq!(record.pending_restores()[0].0, DISPLAY);
        display.hardware_writes = Written::Verified;
        assert_eq!(
            display.restore(&mut record, DISPLAY, mac(1), NATIVE, false),
            RestoreOutcome::Restored
        );
        assert!(record.is_empty());

        // Two parts: the one that verifies is cleared, the other kept.
        let mut record = Record::default();
        let mut display = Fake::new(Some(Hardware::DisplayServices(0.7)));
        display.hardware_writes = Written::Unverified;
        display.dim(&mut record, DISPLAY, mac(1), NATIVE);
        let entry = record.get(DISPLAY).unwrap();
        assert!(entry.hardware.is_some() && entry.gamma_scale.is_some());
        display.hardware_writes = Written::Failed;
        display.restore(&mut record, DISPLAY, mac(1), NATIVE, false);
        let entry = record.get(DISPLAY).unwrap();
        assert_eq!(entry.gamma_scale, None);
        assert_eq!(entry.hardware, Some(Hardware::DisplayServices(0.7)));
        assert_eq!(display.scale, 1.0);

        // Nothing outstanding: unchanged, nothing written.
        let mut display = Fake::new(Some(Hardware::DisplayServices(0.7)));
        assert_eq!(
            display.restore(&mut Record::default(), DISPLAY, mac(1), NATIVE, false),
            RestoreOutcome::Unchanged
        );
        assert_eq!(display.log, ["done Unchanged"]);
    }

    #[test]
    fn covered_restore_waits_and_a_newer_dim_supersedes_it() {
        let mut record = Record::default();
        let mut display = Fake::new(None);
        display.dim(&mut record, DISPLAY, mac(1), GAMMA_ONLY);
        display.log.clear();
        assert_eq!(
            display.restore(&mut record, DISPLAY, mac(2), GAMMA_ONLY, true),
            RestoreOutcome::Deferred
        );
        assert_eq!(display.log, ["commit", "done Deferred"]);
        assert_eq!(display.scale, 0.0);
        let pending = record.get(DISPLAY).unwrap().pending_restore.unwrap();
        assert_eq!((pending.requester, pending.ddc_only), (mac(2), false));
        // After the cover: the revert restores instead of reapplying the dim.
        assert_eq!(
            record.reverted(),
            [(DISPLAY.to_owned(), Reapply::Restore(pending))]
        );
        // A dim that arrives before the restore finished wins.
        display.dim(&mut record, DISPLAY, mac(3), GAMMA_ONLY);
        let entry = record.get(DISPLAY).unwrap();
        assert_eq!(entry.pending_restore, None);
        assert_eq!(entry.gamma_scale, Some(1.0));
        assert!(entry.dimmed_by(&mac(3)));
    }

    #[test]
    fn reverts_reapply_dims_and_software_levels() {
        let mut record = Record::default();
        Fake::new(None).dim(&mut record, DISPLAY, mac(1), GAMMA_ONLY);
        record.slider_committed(OTHER, Method::Gamma, 0.5, 100);
        let hardware_only = "0C000000-0000-4000-8000-00000000000C";
        Fake::new(Some(Hardware::DisplayServices(0.4))).dim(
            &mut record,
            hardware_only,
            mac(1),
            NATIVE,
        );
        assert_eq!(
            record.reverted(),
            [
                (DISPLAY.to_owned(), Reapply::Dim),
                (OTHER.to_owned(), Reapply::Desired)
            ]
        );
        assert!(record.entries().all(|(_, e)| !e.gamma_applied));
        record.gamma_reapplied(DISPLAY);
        assert!(record.get(DISPLAY).unwrap().gamma_applied);
    }

    #[test]
    fn restore_scope_follows_the_newest_dim() {
        let mut record = Record::default();
        let mut first = Fake::new(Some(Hardware::DisplayServices(0.5)));
        let mut second = Fake::new(Some(Hardware::DisplayServices(0.5)));
        first.dim(&mut record, DISPLAY, mac(1), NATIVE);
        second.dim(&mut record, OTHER, mac(1), NATIVE);
        second.dim(&mut record, OTHER, mac(3), NATIVE);
        assert_eq!(
            record.restore_targets(Scope::RequestedBy(mac(1))),
            [DISPLAY]
        );
        assert_eq!(record.restore_targets(Scope::RequestedBy(mac(3))), [OTHER]);
        assert_eq!(record.restore_targets(Scope::All), [DISPLAY, OTHER]);
        assert!(
            record
                .restore_targets(Scope::RequestedBy(mac(2)))
                .is_empty()
        );
    }

    #[test]
    fn ddc_in_its_quiet_window_dims_with_software_or_waits() {
        let quiet = Reach {
            ddc: DdcReach::Quiet,
            ..DDC_READY
        };
        let mut record = Record::default();
        let mut display = Fake::new(Some(Hardware::Ddc { raw: 60, max: 100 }));
        assert_eq!(
            display.dim(&mut record, DISPLAY, mac(1), quiet),
            DimOutcome::SoftwareBlack
        );
        assert_eq!(display.log[0], "read-gamma", "no DDC read while quiet");
        assert_eq!(record.get(DISPLAY).unwrap().hardware, None);

        let mut record = Record::default();
        let no_gamma = Reach {
            gamma: false,
            ..quiet
        };
        assert_eq!(
            display.dim(&mut record, DISPLAY, mac(1), no_gamma),
            DimOutcome::Deferred
        );
        assert!(record.is_empty(), "nothing changed, nothing recorded");
    }

    /// Latest wins by arrival: a person's level that lands while a restore
    /// waits for the DDC quiet window drops that restore, so the pre-dim
    /// level never lands over it. An ordinary Restore can still bring the
    /// pre-dim level back.
    #[test]
    fn a_slider_commit_supersedes_a_waiting_restore() {
        let quiet = Reach {
            ddc: DdcReach::Quiet,
            ..DDC_READY
        };
        let mut record = Record::default();
        let mut display = Fake::new(Some(Hardware::Ddc { raw: 70, max: 100 }));
        display.dim(&mut record, DISPLAY, mac(3), DDC_READY);
        assert_eq!(
            display.restore(&mut record, DISPLAY, mac(2), quiet, false),
            RestoreOutcome::Deferred
        );
        assert!(record.pending_restores()[0].1.ddc_only);
        assert!(record.decides_level(DISPLAY));

        assert!(record.slider_committed(DISPLAY, Method::Ddc, 0.4, 3_000));
        assert!(record.pending_restores().is_empty());
        assert!(!record.decides_level(DISPLAY));
        assert!(record.reverted().is_empty());
        assert_eq!(record.restore_targets(Scope::All), [DISPLAY]);
        display.hardware = Some(Hardware::Ddc { raw: 40, max: 100 });
        display.restore(&mut record, DISPLAY, mac(2), DDC_READY, false);
        assert_eq!(display.hardware, Some(Hardware::Ddc { raw: 70, max: 100 }));

        // A hardware level clears a software level's mark: nothing is left
        // to reapply after a revert.
        let mut record = Record::default();
        record.slider_committed(OTHER, Method::Gamma, 0.5, 100);
        assert!(record.slider_committed(OTHER, Method::Ddc, 0.5, 200));
        assert!(record.is_empty());
    }

    #[test]
    fn record_round_trips_and_drops_bad_entries() {
        let mut record = Record::default();
        Fake::new(Some(Hardware::Ddc { raw: 30, max: 100 })).dim(
            &mut record,
            DISPLAY,
            mac(1),
            DDC_READY,
        );
        record.slider_committed(OTHER, Method::Gamma, 0.5, 100);
        assert_eq!(Record::decode(&record.encode()), record);

        let mut bad = record.clone();
        bad.set("not-a-uuid", record.get(DISPLAY).copied());
        bad.set(
            "0E000000-0000-4000-8000-00000000000E",
            Some(Entry {
                hardware: Some(Hardware::DisplayServices(3.0)),
                ..*record.get(DISPLAY).unwrap()
            }),
        );
        bad.set(
            "0A000000-0000-4000-8000-00000000000A",
            Some(Entry {
                hardware: None,
                gamma_scale: None,
                ..*record.get(DISPLAY).unwrap()
            }),
        );
        assert_eq!(Record::decode(&bad.encode()), record);

        // Entries that do not parse (a variant from a newer build, a null
        // level) are dropped one by one; the valid ones stay.
        let mut text: serde_json::Value = serde_json::from_slice(&record.encode()).unwrap();
        let entries = text.as_object_mut().unwrap();
        let mut newer = entries[DISPLAY].clone();
        newer["origin"] = serde_json::json!({ "Elsewhere": {} });
        entries.insert("0B000000-0000-4000-8000-00000000000B".into(), newer);
        let mut null = entries[DISPLAY].clone();
        null["hardware"] = serde_json::json!({ "DisplayServices": null });
        entries.insert("0C000000-0000-4000-8000-00000000000C".into(), null);
        let text = serde_json::to_vec(&text).unwrap();
        assert_eq!(Record::decode(&text), record);
        assert!(Record::decode(b"{").is_empty());
    }
}
