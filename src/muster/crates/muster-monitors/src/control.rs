// Portions of this file are ported from Flowbar's
// Sources/Flowbar/Displays/DeskBrightness.swift (verification tolerances, the
// per-panel retry at the latest level) and its tests in
// Tests/FlowbarTests/DisplayControllerTests.swift, under the MIT License; the
// copyright notice and license text are in docs/third-party/flowbar-MIT.txt.

//! Which method sets a display's brightness, when a write may go, and what
//! counts as done.
//!
//! For each display the first method that works is used:
//!
//! | Method | Verify |
//! |---|---|
//! | DisplayServices (the built-in display, Apple displays) | up to 3 reads at 150 ms, \|Δ\| < 0.001 |
//! | DDC/CI VCP 0x10 (external displays) | exact raw read-back, up to 2 reads at 250 ms |
//! | Gamma scale (everything else, and the dim fallback) | \|peak ratio − level\| < 0.015 |
//!
//! Each display holds a **desired** level (the owner's last commit) and an
//! **applied** level (the last verified one). Writes are latest-wins per
//! display: one queued level, replaced by every newer request, so a display
//! that is slow or failing never delays another. DDC is written only on
//! release, at most once per 250 ms, and only when [`Quiet::ddc`] allows it.
//!
//! **Putting levels back.** Once the displays have settled:
//!
//! - a display plugged in or reconnected while musterd runs gets its desired
//!   level, whatever the method ([`Appeared::Plugged`]);
//! - at start ([`Appeared::AtStart`]) and after a gamma revert only a
//!   software (gamma) level is put back. DisplayServices and DDC levels
//!   survive restarts and may have been changed since, with the brightness
//!   keys or the display's own buttons;
//! - nothing is put back on a display whose restore entry decides its level
//!   ([`crate::restore::Entry::decides_level`]: a dim in effect or a restore
//!   waiting). [`Record::reverted`] says what that display needs.
//!
//! **One software scale at a time.** A software scale below 1.0 that this
//! controller, or a dim or restore ([`Controller::gamma_written`]), left on a
//! display is set back to 1.0 just before a hardware level is written to it,
//! so a gamma level and a hardware level never multiply after the method
//! leaves gamma.
//!
//! **The DDC breaker.** A failed or unverified DDC operation backs that
//! display off for 30 s: a write from [`Controller::next_writes`], which is
//! retried at the latest level afterwards, or a read or a dim's or restore's
//! DDC step, which musterd reports with [`Controller::ddc_started`] and
//! [`Controller::ddc_finished`]. While it backs off, reads answer from the
//! cache and [`Controller::ddc_reach`] says [`DdcReach::Unavailable`]. Three
//! failures in 10 min switch the display to gamma until it reconnects (or
//! the person turns "Use DDC/CI" back on); the last failure is reported as
//! the reason.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::Mono;
use crate::quiet::{CachedRead, Quiet, ReadDecision};
use crate::restore::{DdcReach, Record};

/// DisplayServices read-back tolerance.
pub const DISPLAY_SERVICES_TOLERANCE: f32 = 0.001;
/// Gamma tolerance on the measured peak ratio.
pub const GAMMA_TOLERANCE: f32 = 0.015;
/// The shortest gap between two DDC writes to one display.
pub const DDC_WRITE_SPACING: Duration = Duration::from_millis(250);
/// How long a display waits after a failed or unverified DDC operation.
pub const DDC_BACKOFF: Duration = Duration::from_secs(30);
/// The window in which [`BREAKER_LIMIT`] failures switch a display to gamma.
pub const BREAKER_WINDOW: Duration = Duration::from_secs(10 * 60);
pub const BREAKER_LIMIT: usize = 3;
/// How often a continuous slider sends a preview while dragging.
pub const PREVIEW_INTERVAL: Duration = Duration::from_millis(50);

/// How a display's level is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Method {
    DisplayServices,
    Ddc,
    Gamma,
}

/// When a slider's value is applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ApplyMode {
    /// Only when the drag ends: DDC, and every other Mac's displays.
    OnRelease,
    /// Previews while dragging, then a verified commit on release.
    Continuous,
}

/// How a write is read back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Verify {
    /// Reads at most, the first after `interval`.
    pub reads: u8,
    pub interval: Duration,
}

impl Method {
    pub fn verify(self) -> Verify {
        match self {
            Method::DisplayServices => Verify {
                reads: 3,
                interval: Duration::from_millis(150),
            },
            Method::Ddc => Verify {
                reads: 2,
                interval: Duration::from_millis(250),
            },
            Method::Gamma => Verify {
                reads: 1,
                interval: Duration::ZERO,
            },
        }
    }

    /// How this Mac's slider applies a level with this method. Another
    /// Mac's displays are always [`ApplyMode::OnRelease`].
    pub fn apply_mode(self) -> ApplyMode {
        match self {
            Method::Ddc => ApplyMode::OnRelease,
            Method::DisplayServices | Method::Gamma => ApplyMode::Continuous,
        }
    }
}

/// Whether a DisplayServices read-back matches the level written.
pub fn display_services_verified(wanted: f32, read: f32) -> bool {
    read.is_finite() && (read - wanted).abs() < DISPLAY_SERVICES_TOLERANCE
}

/// Whether a gamma write took: `peak_ratio` is the measured peak of the live
/// table over its unscaled base.
pub fn gamma_verified(wanted: f32, peak_ratio: f32) -> bool {
    peak_ratio.is_finite() && (peak_ratio - wanted).abs() < GAMMA_TOLERANCE
}

/// Whether a DDC read-back is exactly the raw value written.
pub fn ddc_verified(written: u16, read: crate::ddc::Reading) -> bool {
    read.current == written
}

/// What the helper found a display can do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Caps {
    /// DisplayServices can change it.
    pub display_services: bool,
    /// A DDC/CI channel was found for it.
    pub ddc: bool,
    /// It has a gamma table.
    pub gamma: bool,
}

/// Why an operation did not verify, shown as the `unverified` reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Failure {
    /// The call itself failed.
    WriteFailed,
    /// Written, but the read-back did not match.
    Unverified,
    /// No valid reply to a read.
    NoReply,
    /// The operation passed its deadline in the helper.
    Deadline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BreakerState {
    Closed,
    Backoff {
        until: Mono,
    },
    /// Gamma until the display reconnects.
    Tripped,
}

/// One display's DDC circuit breaker.
#[derive(Clone, Debug, Default)]
pub struct Breaker {
    failures: Vec<Mono>,
    backoff_until: Option<Mono>,
    tripped: bool,
    reason: Option<Failure>,
}

impl Breaker {
    pub fn failed(&mut self, reason: Failure, now: Mono) {
        self.failures
            .retain(|at| now.since(*at) < BREAKER_WINDOW && *at <= now);
        self.failures.push(now);
        self.backoff_until = Some(now.after(DDC_BACKOFF));
        self.reason = Some(reason);
        if self.failures.len() >= BREAKER_LIMIT {
            self.tripped = true;
        }
    }

    /// A verified operation ends the backoff. Failures stay counted for
    /// their window.
    pub fn succeeded(&mut self) {
        self.backoff_until = None;
        self.reason = None;
    }

    pub fn state(&self, now: Mono) -> BreakerState {
        match self.backoff_until {
            _ if self.tripped => BreakerState::Tripped,
            Some(until) if now < until => BreakerState::Backoff { until },
            _ => BreakerState::Closed,
        }
    }

    /// The last failure, while it still matters.
    pub fn reason(&self) -> Option<Failure> {
        self.reason
    }

    /// A reconnect, or "Use DDC/CI" turned back on: try DDC again.
    pub fn reset(&mut self) {
        *self = Breaker::default();
    }
}

/// What musterd keeps per display in kv `monitors.desired`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// The owner's last committed level.
    pub desired: Option<f32>,
    /// The Settings switch "Use DDC/CI for this display".
    pub ddc_enabled: bool,
    /// The breaker switched the display to gamma, until it reconnects.
    pub ddc_tripped: bool,
}

impl Default for Saved {
    fn default() -> Saved {
        Saved {
            desired: None,
            ddc_enabled: true,
            ddc_tripped: false,
        }
    }
}

/// The kv value of `monitors.desired`.
pub fn encode_saved(saved: &BTreeMap<String, Saved>) -> Vec<u8> {
    serde_json::to_vec(saved).unwrap_or_default()
}

/// Reads kv `monitors.desired` back one entry at a time, dropping only the
/// entries that do not parse or have an invalid UUID or level. Unreadable
/// text reads as empty.
pub fn decode_saved(bytes: &[u8]) -> BTreeMap<String, Saved> {
    let raw: BTreeMap<String, serde_json::Value> =
        serde_json::from_slice(bytes).unwrap_or_default();
    raw.into_iter()
        .filter_map(|(uuid, value)| {
            let entry: Saved = serde_json::from_value(value).ok()?;
            (crate::valid_uuid(&uuid) && entry.desired.is_none_or(crate::valid_level))
                .then_some((uuid, entry))
        })
        .collect()
}

/// Whether a slider value is a preview or the committed level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    /// While dragging: latest wins, neither recorded nor verified.
    Preview,
    /// On release, a key step or a remote request: recorded and verified.
    Commit,
}

/// Why a level was not accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refused {
    UnknownDisplay,
    InvalidLevel,
    /// Nothing can change this display.
    NoControl,
    /// DDC is written only on release.
    PreviewNeedsContinuous,
}

/// Why a display is attached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Appeared {
    /// Online when musterd started. Only a software level is put back:
    /// DisplayServices and DDC levels survived the restart.
    AtStart,
    /// Plugged in or reconnected while musterd runs. The desired level is
    /// put back whatever the method.
    Plugged,
}

/// A DDC request that [`Controller::next_writes`] did not schedule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DdcOp {
    /// A read for a row ([`Controller::ddc_read`]), or a run's
    /// [`crate::restore::Step::ReadHardware`].
    Read,
    /// A run's [`crate::restore::Step::WriteHardware`].
    Write,
}

/// One write for the helper. Setting a software scale back to 1.0 before a
/// hardware write is an ordinary gamma write at 1.0.
#[derive(Clone, Debug, PartialEq)]
pub struct Write {
    pub id: u64,
    pub uuid: String,
    pub method: Method,
    pub level: f32,
    /// A commit: read back with [`Method::verify`]. Previews are not.
    pub verify: bool,
}

/// How a write ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WriteResult {
    Verified,
    Failed(Failure),
}

/// What the row shows about writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WriteState {
    Idle,
    /// Queued and free to go, or in flight.
    Pending,
    /// Waiting for the quiet window or a cover's release.
    Deferred,
    /// The last write failed; DDC retries after its backoff, others wait
    /// for Try Again.
    Failed,
    /// The DDC level shown was read more than a minute ago.
    Stale,
}

/// A display's control state for its row.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelState {
    pub method: Option<Method>,
    pub apply: ApplyMode,
    pub desired: Option<f32>,
    pub applied: Option<f32>,
    /// The level waiting or in flight.
    pub target: Option<f32>,
    pub write: WriteState,
    pub ddc_available: bool,
    pub ddc_enabled: bool,
    /// The DDC breaker's last failure while it backs off or has switched
    /// the display to gamma.
    pub unverified: Option<Failure>,
    /// DDC failed often enough that gamma is used instead.
    pub software_fallback: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cause {
    /// A person's slider, key or request.
    Person,
    /// A stored level put back: waits until the displays have settled.
    Reapply,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Queued {
    level: f32,
    verify: bool,
    cause: Cause,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct InFlight {
    id: u64,
    method: Method,
    level: f32,
    verify: bool,
    /// The software scale going back to 1.0 ahead of the queued hardware
    /// write, which stays queued.
    reset: bool,
}

#[derive(Clone, Debug)]
struct Panel {
    caps: Caps,
    ddc_enabled: bool,
    desired: Option<f32>,
    applied: Option<f32>,
    queued: Option<Queued>,
    in_flight: Option<InFlight>,
    /// A DDC request musterd sent for a read or a run.
    external: Option<DdcOp>,
    last_ddc_write: Option<Mono>,
    failed: bool,
    /// The last reset to 1.0 failed; the next person level tries again.
    reset_failed: bool,
    breaker: Breaker,
    cache: Option<CachedRead>,
}

impl Panel {
    fn new(caps: Caps, saved: Saved) -> Panel {
        let breaker = Breaker {
            tripped: saved.ddc_tripped,
            ..Breaker::default()
        };
        Panel {
            caps,
            ddc_enabled: saved.ddc_enabled,
            desired: saved.desired.filter(|l| crate::valid_level(*l)),
            applied: None,
            queued: None,
            in_flight: None,
            external: None,
            last_ddc_write: None,
            failed: false,
            reset_failed: false,
            breaker,
            cache: None,
        }
    }

    fn backing_off(&self, now: Mono) -> bool {
        matches!(self.breaker.state(now), BreakerState::Backoff { .. })
    }

    fn method(&self) -> Option<Method> {
        if self.caps.display_services {
            Some(Method::DisplayServices)
        } else if self.caps.ddc && self.ddc_enabled && !self.breaker.tripped {
            Some(Method::Ddc)
        } else if self.caps.gamma {
            Some(Method::Gamma)
        } else {
            None
        }
    }

    /// When the queued write may go, `None` if a signal must come first.
    fn ready_at(&self, quiet: &Quiet, now: Mono) -> Option<Mono> {
        let queued = self.queued?;
        if self.in_flight.is_some() || quiet.frozen().is_some() {
            return None;
        }
        let mut at = now;
        if queued.cause == Cause::Reapply && !quiet.settled(now) {
            at = at.max(quiet.settles_at(now)?);
        }
        if self.method()? == Method::Ddc {
            // A read or a run's step holds the channel; its end lets this go.
            if self.external.is_some() {
                return None;
            }
            if quiet.ddc(now).is_err() {
                at = at.max(quiet.opens_at(now)?);
            }
            if let BreakerState::Backoff { until } = self.breaker.state(now) {
                at = at.max(until);
            }
            if let Some(last) = self.last_ddc_write {
                at = at.max(last.after(DDC_WRITE_SPACING));
            }
        }
        Some(at)
    }

    fn queue(&mut self, level: f32, verify: bool, cause: Cause) {
        let verify = verify || self.queued.is_some_and(|q| q.verify);
        let cause = match self.queued {
            Some(q) if q.cause == Cause::Person => Cause::Person,
            _ => cause,
        };
        self.queued = Some(Queued {
            level,
            verify,
            cause,
        });
    }
}

/// The control state of this Mac's displays. The helper performs each
/// [`Write`] and reports it with [`Controller::finished`].
#[derive(Clone, Debug, Default)]
pub struct Controller {
    panels: BTreeMap<String, Panel>,
    next_id: u64,
    /// Displays that may hold a software scale below 1.0 from this
    /// controller or a run. Kept across a detach: the scale may still be
    /// there when the display returns. Cleared by a revert.
    scaled: BTreeSet<String>,
}

impl Controller {
    /// A display appeared. Once the displays have settled its desired level
    /// is put back as `appeared` says, unless `record` decides its level
    /// ([`Record::decides_level`]). At start musterd also runs
    /// [`Record::reverted`], since the old helper's gamma tables went with
    /// it.
    pub fn attach(
        &mut self,
        uuid: &str,
        caps: Caps,
        saved: Saved,
        appeared: Appeared,
        record: &Record,
    ) {
        let mut panel = Panel::new(caps, saved);
        let put_back = match appeared {
            Appeared::Plugged => panel.desired,
            Appeared::AtStart => panel
                .desired
                .filter(|level| panel.method() == Some(Method::Gamma) && *level < 1.0),
        };
        if let Some(level) = put_back.filter(|_| !record.decides_level(uuid)) {
            panel.queue(level, true, Cause::Reapply);
        }
        self.panels.insert(uuid.to_owned(), panel);
    }

    /// A display went away. What to keep for it; a later [`attach`] is a
    /// reconnect, so the breaker starts closed again.
    ///
    /// [`attach`]: Controller::attach
    pub fn detach(&mut self, uuid: &str) -> Option<Saved> {
        let panel = self.panels.remove(uuid)?;
        Some(Saved {
            desired: panel.desired,
            ddc_enabled: panel.ddc_enabled,
            ddc_tripped: false,
        })
    }

    /// What to persist for a display now.
    pub fn saved(&self, uuid: &str) -> Option<Saved> {
        let panel = self.panels.get(uuid)?;
        Some(Saved {
            desired: panel.desired,
            ddc_enabled: panel.ddc_enabled,
            ddc_tripped: panel.breaker.tripped,
        })
    }

    pub fn method(&self, uuid: &str) -> Option<Method> {
        self.panels.get(uuid)?.method()
    }

    /// A slider value, key step or remote request. A commit becomes the
    /// desired level; either replaces whatever waits for this display.
    pub fn set_level(
        &mut self,
        uuid: &str,
        level: f32,
        phase: Phase,
        _now: Mono,
    ) -> Result<(), Refused> {
        if !crate::valid_level(level) {
            return Err(Refused::InvalidLevel);
        }
        let panel = self.panels.get_mut(uuid).ok_or(Refused::UnknownDisplay)?;
        let method = panel.method().ok_or(Refused::NoControl)?;
        let commit = phase == Phase::Commit;
        if !commit && method.apply_mode() == ApplyMode::OnRelease {
            return Err(Refused::PreviewNeedsContinuous);
        }
        if commit {
            panel.desired = Some(level);
        }
        // A failed panel stays marked until a write verifies; a DDC one
        // still waits out its backoff, now at this level. A failed reset is
        // tried again.
        panel.reset_failed = false;
        panel.queue(level, commit, Cause::Person);
        Ok(())
    }

    /// The Settings switch "Use DDC/CI for this display". Turning it back on
    /// retries DDC. Either way the desired level is written with the new
    /// method, unless `record` decides the display's level.
    pub fn set_ddc(&mut self, uuid: &str, enabled: bool, record: &Record) {
        let Some(panel) = self.panels.get_mut(uuid) else {
            return;
        };
        panel.ddc_enabled = enabled;
        panel.reset_failed = false;
        if enabled {
            panel.breaker.reset();
        }
        if let Some(level) = panel.desired.filter(|_| !record.decides_level(uuid)) {
            panel.queue(level, true, Cause::Person);
        }
    }

    /// The writes that may go now, at most one per display. On a display
    /// whose method is not gamma but which may hold a software scale below
    /// 1.0, the scale goes back to 1.0 first and the hardware level follows
    /// in a later call.
    pub fn next_writes(&mut self, quiet: &Quiet, now: Mono) -> Vec<Write> {
        let mut writes = Vec::new();
        for (uuid, panel) in &mut self.panels {
            if panel.ready_at(quiet, now).is_none_or(|at| at > now) {
                continue;
            }
            let (Some(queued), Some(method)) = (panel.queued, panel.method()) else {
                continue;
            };
            let reset = method != Method::Gamma
                && panel.caps.gamma
                && !panel.reset_failed
                && self.scaled.contains(uuid);
            let (method, level, verify) = if reset {
                (Method::Gamma, 1.0, true)
            } else {
                panel.queued = None;
                (method, queued.level, queued.verify)
            };
            self.next_id += 1;
            let id = self.next_id;
            match method {
                Method::Ddc => panel.last_ddc_write = Some(now),
                Method::Gamma if level < 1.0 => {
                    self.scaled.insert(uuid.clone());
                }
                _ => {}
            }
            panel.in_flight = Some(InFlight {
                id,
                method,
                level,
                verify,
                reset,
            });
            writes.push(Write {
                id,
                uuid: uuid.clone(),
                method,
                level,
                verify,
            });
        }
        writes
    }

    /// Drops every stored level that waits to be put back (at start, on a
    /// plug or after a revert) and keeps what a person asked for. musterd
    /// calls it while another app changes brightness too (Flowbar's
    /// brightness sync, ADR 0432), so Muster makes no automatic write.
    /// Returns the displays whose stored level was dropped.
    pub fn drop_reapplies(&mut self) -> Vec<String> {
        let mut dropped = Vec::new();
        for (uuid, panel) in &mut self.panels {
            if panel.queued.is_some_and(|q| q.cause == Cause::Reapply) {
                panel.queued = None;
                dropped.push(uuid.clone());
            }
        }
        dropped
    }

    /// When a waiting write may go if nothing else happens, for one wake-up
    /// timer. `None` when nothing waits, or when only a signal (an unlock, a
    /// wake, a cover's release, the end of a DDC request) can let it go.
    pub fn next_due(&self, quiet: &Quiet, now: Mono) -> Option<Mono> {
        self.panels
            .values()
            .filter_map(|panel| panel.ready_at(quiet, now))
            .min()
    }

    /// The helper finished write `id`.
    pub fn finished(&mut self, id: u64, result: WriteResult, now: Mono) {
        let Some((uuid, panel)) = self
            .panels
            .iter_mut()
            .find(|(_, p)| p.in_flight.is_some_and(|f| f.id == id))
        else {
            return;
        };
        let Some(flight) = panel.in_flight.take() else {
            return;
        };
        if flight.reset {
            // The hardware write it went ahead of is still queued, and goes
            // next even if the reset failed.
            match result {
                WriteResult::Verified => {
                    self.scaled.remove(uuid);
                }
                WriteResult::Failed(_) => panel.reset_failed = true,
            }
            return;
        }
        match result {
            WriteResult::Verified => {
                panel.failed = false;
                if flight.verify {
                    panel.applied = Some(flight.level);
                }
                match flight.method {
                    Method::Ddc => {
                        panel.breaker.succeeded();
                        panel.cache = Some(CachedRead {
                            level: flight.level,
                            read_at: now,
                        });
                    }
                    Method::Gamma if flight.level >= 1.0 => {
                        self.scaled.remove(uuid);
                    }
                    _ => {}
                }
            }
            WriteResult::Failed(reason) => {
                panel.failed = true;
                if flight.method == Method::Ddc {
                    panel.breaker.failed(reason, now);
                    // Retried at the latest level after the backoff, or by
                    // gamma at once if the breaker has switched it.
                    if panel.queued.is_none() {
                        panel.queue(flight.level, flight.verify, Cause::Person);
                    }
                }
            }
        }
    }

    /// The helper exited or was killed. A DDC request in flight, this
    /// controller's or a run's, counts as a breaker failure and is not
    /// replayed; then it is a [`Controller::reverted`].
    pub fn helper_lost(&mut self, record: &Record, now: Mono) {
        for panel in self.panels.values_mut() {
            if let Some(flight) = panel.in_flight.take() {
                if !flight.reset {
                    panel.failed = true;
                }
                if flight.method == Method::Ddc {
                    panel.breaker.failed(Failure::Deadline, now);
                }
            }
            if panel.external.take().is_some() {
                panel.breaker.failed(Failure::Deadline, now);
            }
        }
        self.reverted(record);
    }

    /// Gamma tables went back to ColorSync (the helper exited or stopped
    /// before a cover, or the cover was released). Software levels are no
    /// longer applied; on gamma displays the desired level is put back once
    /// the displays have settled, except where `record` decides the level.
    /// musterd runs [`Record::reverted`] for the same revert, and that
    /// answers for those displays.
    pub fn reverted(&mut self, record: &Record) {
        self.scaled.clear();
        for (uuid, panel) in &mut self.panels {
            panel.reset_failed = false;
            if panel.method() != Some(Method::Gamma) {
                continue;
            }
            panel.applied = None;
            if record.decides_level(uuid) {
                continue;
            }
            if let Some(level) = panel.desired.filter(|l| *l < 1.0) {
                panel.queue(level, true, Cause::Reapply);
            }
        }
    }

    /// A dim or restore wrote software scale `level` to `uuid` (a run's
    /// [`crate::restore::Step::WriteGamma`], or a [`crate::restore::Reapply::Dim`]
    /// put back). A scale below 1.0 is set back to 1.0 before the next
    /// hardware write to the display, so a person's level after a software
    /// dim is seen; a verified 1.0 needs nothing.
    pub fn gamma_written(&mut self, uuid: &str, level: f32, verified: bool) {
        if level < 1.0 {
            self.scaled.insert(uuid.to_owned());
        } else if verified {
            self.scaled.remove(uuid);
        }
    }

    /// A level read from the display (DisplayServices on a list, or an
    /// allowed DDC read). It is what the display shows; the desired level
    /// stays the owner's.
    pub fn observed(&mut self, uuid: &str, level: f32, now: Mono) {
        let Some(panel) = self.panels.get_mut(uuid) else {
            return;
        };
        if !crate::valid_level(level) {
            return;
        }
        panel.applied = Some(level);
        if panel.method() == Some(Method::Ddc) {
            panel.cache = Some(CachedRead {
                level,
                read_at: now,
            });
        }
    }

    /// The answer to a DDC read request for a DDC display; `None` for any
    /// other display. While the breaker backs off nothing is read: the
    /// cached level is returned as stale, or [`ReadDecision::Unknown`].
    pub fn ddc_read(&self, uuid: &str, quiet: &Quiet, now: Mono) -> Option<ReadDecision> {
        let panel = self.panels.get(uuid)?;
        if panel.method()? != Method::Ddc {
            return None;
        }
        if panel.backing_off(now) {
            return Some(panel.cache.map_or(ReadDecision::Unknown, |cached| {
                ReadDecision::Cached {
                    level: cached.level,
                    stale: true,
                }
            }));
        }
        Some(quiet.ddc_read(panel.cache, now))
    }

    /// What a dim or a restore may do with DDC on `uuid` now:
    /// [`DdcReach::Ready`] only when the display uses DDC, its breaker is
    /// closed and [`Quiet::ddc`] allows a request.
    pub fn ddc_reach(&self, uuid: &str, quiet: &Quiet, now: Mono) -> DdcReach {
        match self.panels.get(uuid) {
            Some(panel) if panel.method() == Some(Method::Ddc) && !panel.backing_off(now) => {
                if quiet.ddc(now).is_ok() {
                    DdcReach::Ready
                } else {
                    DdcReach::Quiet
                }
            }
            _ => DdcReach::Unavailable,
        }
    }

    /// When a run's DDC write to `uuid` may be sent: [`DDC_WRITE_SPACING`]
    /// after the last DDC write to that display, or `now`.
    pub fn ddc_write_at(&self, uuid: &str, now: Mono) -> Mono {
        self.panels
            .get(uuid)
            .and_then(|panel| panel.last_ddc_write)
            .map_or(now, |last| last.after(DDC_WRITE_SPACING).max(now))
    }

    /// musterd sends `op` to `uuid`'s DDC channel for a read or a run. Until
    /// [`Controller::ddc_finished`], this controller's own DDC write to the
    /// display waits; a write also starts the spacing.
    pub fn ddc_started(&mut self, uuid: &str, op: DdcOp, now: Mono) {
        let Some(panel) = self.panels.get_mut(uuid) else {
            return;
        };
        panel.external = Some(op);
        if op == DdcOp::Write {
            panel.last_ddc_write = Some(now);
        }
    }

    /// The request from [`Controller::ddc_started`] ended. A failure (no
    /// valid reply, a write that did not verify, a deadline) counts in the
    /// breaker like a failed write; a success ends a backoff. A read's level
    /// goes to [`Controller::observed`].
    pub fn ddc_finished(&mut self, uuid: &str, result: Result<(), Failure>, now: Mono) {
        let Some(panel) = self.panels.get_mut(uuid) else {
            return;
        };
        if panel.external.take().is_none() {
            return;
        }
        match result {
            Ok(()) => panel.breaker.succeeded(),
            Err(reason) => panel.breaker.failed(reason, now),
        }
    }

    pub fn state(&self, uuid: &str, quiet: &Quiet, now: Mono) -> Option<PanelState> {
        let panel = self.panels.get(uuid)?;
        let method = panel.method();
        // A reset to 1.0 is not the level the row waits for.
        let target = panel
            .in_flight
            .filter(|f| !f.reset)
            .map(|f| f.level)
            .or(panel.queued.map(|q| q.level));
        let ddc = method == Some(Method::Ddc);
        let backoff = panel.backing_off(now);
        let write = if panel.in_flight.is_some() {
            WriteState::Pending
        } else if panel.queued.is_some() {
            if panel.failed && ddc && backoff {
                WriteState::Failed
            } else if quiet.frozen().is_some() || ddc && quiet.ddc(now).is_err() {
                WriteState::Deferred
            } else {
                WriteState::Pending
            }
        } else if panel.failed {
            WriteState::Failed
        } else if ddc
            && panel
                .cache
                .is_some_and(|c| now.since(c.read_at) >= crate::quiet::READ_BUDGET)
        {
            WriteState::Stale
        } else {
            WriteState::Idle
        };
        let software_fallback = panel.caps.ddc && panel.ddc_enabled && panel.breaker.tripped;
        Some(PanelState {
            method,
            apply: method.map_or(ApplyMode::OnRelease, Method::apply_mode),
            desired: panel.desired,
            applied: panel.applied,
            target,
            write,
            ddc_available: panel.caps.ddc,
            ddc_enabled: panel.ddc_enabled,
            unverified: (backoff || panel.breaker.tripped)
                .then(|| panel.breaker.reason())
                .flatten(),
            software_fallback,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quiet::{Screen, Signal};
    use crate::restore::tests as fake;
    use crate::restore::{Hardware, Reapply};

    const SLOW: &str = "05000000-0000-4000-8000-000000000005";
    const READY: &str = "0E000000-0000-4000-8000-00000000000E";
    const BUILT_IN: &str = "0B000000-0000-4000-8000-0000000000B1";

    const DDC: Caps = Caps {
        display_services: false,
        ddc: true,
        gamma: true,
    };
    const GAMMA: Caps = Caps {
        display_services: false,
        ddc: false,
        gamma: true,
    };
    const NATIVE: Caps = Caps {
        display_services: true,
        ddc: false,
        gamma: true,
    };

    fn at(seconds: f64) -> Mono {
        Mono((seconds * 1000.0).round() as u64)
    }

    fn screens(uuids: &[&str]) -> Vec<Screen> {
        uuids
            .iter()
            .enumerate()
            .map(|(i, uuid)| Screen {
                id: i as u32 + 1,
                uuid: (*uuid).into(),
                awake: true,
            })
            .collect()
    }

    fn settled(uuids: &[&str]) -> Quiet {
        let mut quiet = Quiet::new(at(0.0));
        quiet.signal(Signal::Screens(screens(uuids)), at(0.0));
        quiet
    }

    fn levels(writes: &[Write]) -> Vec<(&str, f32)> {
        writes.iter().map(|w| (w.uuid.as_str(), w.level)).collect()
    }

    fn desired(level: f32) -> Saved {
        Saved {
            desired: Some(level),
            ..Saved::default()
        }
    }

    /// Flowbar test 1's "newly attached screens" half, without Auto-sync: a
    /// display that appears gets its stored level once the displays settle.
    #[test]
    fn new_display_gets_desired_level_when_steady() {
        let mut quiet = settled(&[READY]);
        let mut control = Controller::default();
        control.attach(
            READY,
            DDC,
            desired(0.4),
            Appeared::Plugged,
            &Record::default(),
        );
        assert!(control.next_writes(&quiet, at(2.9)).is_empty());
        assert_eq!(control.next_due(&quiet, at(2.9)), Some(at(3.0)));
        let writes = control.next_writes(&quiet, at(3.0));
        assert_eq!(levels(&writes), [(READY, 0.4)]);
        assert!(writes[0].verify);
        control.finished(writes[0].id, WriteResult::Verified, at(3.5));
        assert_eq!(
            control.state(READY, &quiet, at(4.0)).unwrap().applied,
            Some(0.4)
        );

        // A gamma display plugged in later waits for the list to settle,
        // and a display with nothing stored gets no write.
        quiet.signal(Signal::Reconfigured(screens(&[READY, SLOW])), at(10.0));
        control.attach(
            SLOW,
            GAMMA,
            desired(0.6),
            Appeared::Plugged,
            &Record::default(),
        );
        quiet.signal(
            Signal::Reconfigured(screens(&[READY, SLOW, BUILT_IN])),
            at(11.0),
        );
        control.attach(
            BUILT_IN,
            NATIVE,
            Saved::default(),
            Appeared::Plugged,
            &Record::default(),
        );
        assert!(control.next_writes(&quiet, at(13.0)).is_empty());
        assert_eq!(
            control.state(SLOW, &quiet, at(13.0)).unwrap().write,
            WriteState::Pending
        );
        let writes = control.next_writes(&quiet, at(14.0));
        assert_eq!(levels(&writes), [(SLOW, 0.6)]);
        assert_eq!(writes[0].method, Method::Gamma);

        // A person's slider on a DisplayServices or gamma display goes at
        // once, even while the displays settle.
        quiet.signal(
            Signal::Reconfigured(screens(&[READY, SLOW, BUILT_IN])),
            at(20.0),
        );
        control
            .set_level(BUILT_IN, 0.7, Phase::Preview, at(20.0))
            .unwrap();
        assert_eq!(
            levels(&control.next_writes(&quiet, at(20.0))),
            [(BUILT_IN, 0.7)]
        );
    }

    /// Flowbar test 3: a failed display retries at the latest level and
    /// never delays another.
    #[test]
    fn failed_display_retries_latest_independently() {
        let quiet = settled(&[SLOW, READY]);
        let mut control = Controller::default();
        control.attach(
            SLOW,
            DDC,
            Saved::default(),
            Appeared::AtStart,
            &Record::default(),
        );
        control.attach(
            READY,
            DDC,
            Saved::default(),
            Appeared::AtStart,
            &Record::default(),
        );
        let round = |control: &mut Controller, now: f64, level: Option<f32>| {
            if let Some(level) = level {
                for uuid in [SLOW, READY] {
                    control
                        .set_level(uuid, level, Phase::Commit, at(now))
                        .unwrap();
                }
            }
            let writes = control.next_writes(&quiet, at(now));
            for write in &writes {
                let result = if write.uuid == READY || now >= 30.0 {
                    WriteResult::Verified
                } else {
                    WriteResult::Failed(Failure::Unverified)
                };
                control.finished(write.id, result, at(now));
            }
            writes
                .into_iter()
                .map(|w| (w.uuid, w.level))
                .collect::<Vec<_>>()
        };
        let both = |level: f32| vec![(SLOW.to_owned(), level), (READY.to_owned(), level)];
        assert_eq!(round(&mut control, 5.0, Some(0.5)), both(0.5));
        assert_eq!(
            round(&mut control, 7.0, Some(0.55)),
            [(READY.to_owned(), 0.55)]
        );
        let slow = control.state(SLOW, &quiet, at(7.0)).unwrap();
        assert_eq!(slow.write, WriteState::Failed);
        assert_eq!(slow.unverified, Some(Failure::Unverified));
        assert_eq!(slow.desired, Some(0.55));
        assert_eq!(control.next_due(&quiet, at(7.0)), Some(at(35.0)));
        assert_eq!(round(&mut control, 35.0, None), [(SLOW.to_owned(), 0.55)]);
        assert_eq!(round(&mut control, 36.0, None), []);
        let slow = control.state(SLOW, &quiet, at(36.0)).unwrap();
        assert_eq!((slow.applied, slow.write), (Some(0.55), WriteState::Idle));
        assert_eq!(slow.unverified, None);
    }

    #[test]
    fn breaker_backoff_and_gamma_fallback() {
        let quiet = settled(&[SLOW]);
        let mut control = Controller::default();
        control.attach(
            SLOW,
            DDC,
            Saved::default(),
            Appeared::AtStart,
            &Record::default(),
        );
        control
            .set_level(SLOW, 0.3, Phase::Commit, at(5.0))
            .unwrap();
        let fail = |control: &mut Controller, now: f64| {
            let writes = control.next_writes(&quiet, at(now));
            assert_eq!(writes.len(), 1, "at {now}");
            assert_eq!(writes[0].method, Method::Ddc);
            control.finished(
                writes[0].id,
                WriteResult::Failed(Failure::Deadline),
                at(now),
            );
        };
        fail(&mut control, 5.0);
        fail(&mut control, 35.0);
        assert_eq!(control.method(SLOW), Some(Method::Ddc));
        fail(&mut control, 65.0);
        // Three failures in ten minutes: gamma, at once, at the same level.
        assert_eq!(control.method(SLOW), Some(Method::Gamma));
        let state = control.state(SLOW, &quiet, at(65.0)).unwrap();
        assert!(state.software_fallback);
        assert_eq!(state.unverified, Some(Failure::Deadline));
        assert_eq!(state.apply, ApplyMode::Continuous);
        let writes = control.next_writes(&quiet, at(65.0));
        assert_eq!(writes[0].method, Method::Gamma);
        assert_eq!(writes[0].level, 0.3);
        control.finished(writes[0].id, WriteResult::Verified, at(65.0));
        assert!(control.saved(SLOW).unwrap().ddc_tripped);

        // It stays on gamma across a restart and until a reconnect.
        let mut restarted = Controller::default();
        restarted.attach(
            SLOW,
            DDC,
            control.saved(SLOW).unwrap(),
            Appeared::AtStart,
            &Record::default(),
        );
        assert_eq!(restarted.method(SLOW), Some(Method::Gamma));
        let kept = control.detach(SLOW).unwrap();
        control.attach(SLOW, DDC, kept, Appeared::Plugged, &Record::default());
        assert_eq!(control.method(SLOW), Some(Method::Ddc));

        // Failures more than ten minutes apart do not add up.
        let mut spread = Controller::default();
        spread.attach(
            READY,
            DDC,
            Saved::default(),
            Appeared::AtStart,
            &Record::default(),
        );
        for now in [5.0, 400.0, 800.0] {
            spread
                .set_level(READY, 0.5, Phase::Commit, at(now))
                .unwrap();
            let writes = spread.next_writes(&quiet, at(now));
            spread.finished(
                writes[0].id,
                WriteResult::Failed(Failure::Unverified),
                at(now),
            );
            let retry = spread.next_writes(&quiet, at(now + 30.0));
            spread.finished(retry[0].id, WriteResult::Verified, at(now + 30.0));
        }
        assert_eq!(spread.method(READY), Some(Method::Ddc));

        // Turning "Use DDC/CI" off uses gamma; back on retries DDC.
        spread.set_ddc(READY, false, &Record::default());
        assert_eq!(spread.method(READY), Some(Method::Gamma));
        spread.set_ddc(READY, true, &Record::default());
        assert_eq!(spread.method(READY), Some(Method::Ddc));
        assert_eq!(
            levels(&spread.next_writes(&quiet, at(900.0))),
            [(READY, 0.5)]
        );
    }

    #[test]
    fn ddc_is_written_on_release_spaced_and_latest_wins() {
        let mut quiet = settled(&[SLOW, BUILT_IN]);
        let mut control = Controller::default();
        control.attach(
            SLOW,
            DDC,
            Saved::default(),
            Appeared::AtStart,
            &Record::default(),
        );
        control.attach(
            BUILT_IN,
            NATIVE,
            Saved::default(),
            Appeared::AtStart,
            &Record::default(),
        );
        assert_eq!(
            control.set_level(SLOW, 0.2, Phase::Preview, at(5.0)),
            Err(Refused::PreviewNeedsContinuous)
        );
        assert_eq!(
            control.set_level(SLOW, 1.2, Phase::Commit, at(5.0)),
            Err(Refused::InvalidLevel)
        );
        assert_eq!(
            control.set_level("missing", 0.2, Phase::Commit, at(5.0)),
            Err(Refused::UnknownDisplay)
        );
        control
            .set_level(SLOW, 0.2, Phase::Commit, at(5.0))
            .unwrap();
        let first = control.next_writes(&quiet, at(5.0));
        control.finished(first[0].id, WriteResult::Verified, at(5.1));
        // Two key steps 50 ms apart: the second waits for the spacing, and
        // a third replaces it while it waits.
        control
            .set_level(SLOW, 0.25, Phase::Commit, at(5.15))
            .unwrap();
        assert!(control.next_writes(&quiet, at(5.15)).is_empty());
        control
            .set_level(SLOW, 0.3, Phase::Commit, at(5.2))
            .unwrap();
        assert_eq!(control.next_due(&quiet, at(5.2)), Some(at(5.25)));
        let spaced = control.next_writes(&quiet, at(5.25));
        assert_eq!(levels(&spaced), [(SLOW, 0.3)]);
        control.finished(spaced[0].id, WriteResult::Verified, at(5.5));

        // Previews are not recorded and need no verification.
        control
            .set_level(BUILT_IN, 0.6, Phase::Preview, at(6.0))
            .unwrap();
        let preview = control.next_writes(&quiet, at(6.0));
        assert!(!preview[0].verify);
        control.finished(preview[0].id, WriteResult::Verified, at(6.0));
        let state = control.state(BUILT_IN, &quiet, at(6.0)).unwrap();
        assert_eq!((state.desired, state.applied), (None, None));

        // Locked: DDC waits latest-wins; DisplayServices does not.
        quiet.signal(Signal::Locked, at(7.0));
        control
            .set_level(SLOW, 0.4, Phase::Commit, at(7.0))
            .unwrap();
        control
            .set_level(BUILT_IN, 0.8, Phase::Commit, at(7.0))
            .unwrap();
        let writes = control.next_writes(&quiet, at(7.0));
        assert_eq!(levels(&writes), [(BUILT_IN, 0.8)]);
        assert_eq!(
            control.state(SLOW, &quiet, at(7.0)).unwrap().write,
            WriteState::Deferred
        );
        // Under a cover nothing is written.
        quiet.signal(
            crate::quiet::Signal::Cover {
                cover: crate::quiet::Cover::Privacy,
                raised: true,
            },
            at(8.0),
        );
        control.finished(writes[0].id, WriteResult::Verified, at(8.0));
        control
            .set_level(BUILT_IN, 0.9, Phase::Commit, at(8.0))
            .unwrap();
        assert!(control.next_writes(&quiet, at(8.0)).is_empty());
        assert_eq!(
            control.state(BUILT_IN, &quiet, at(8.0)).unwrap().write,
            WriteState::Deferred
        );
    }

    #[test]
    fn gamma_reverts_are_reapplied_when_settled() {
        let mut quiet = settled(&[SLOW, READY]);
        let mut control = Controller::default();
        control.attach(
            SLOW,
            GAMMA,
            Saved::default(),
            Appeared::AtStart,
            &Record::default(),
        );
        control.attach(
            READY,
            DDC,
            Saved::default(),
            Appeared::AtStart,
            &Record::default(),
        );
        control
            .set_level(SLOW, 0.5, Phase::Commit, at(5.0))
            .unwrap();
        control
            .set_level(READY, 0.5, Phase::Commit, at(5.0))
            .unwrap();
        for write in control.next_writes(&quiet, at(5.0)) {
            control.finished(write.id, WriteResult::Verified, at(5.0));
        }
        // The helper dies with a DDC write in flight.
        control
            .set_level(READY, 0.6, Phase::Commit, at(6.0))
            .unwrap();
        assert_eq!(control.next_writes(&quiet, at(6.0)).len(), 1);
        control.helper_lost(&Record::default(), at(6.5));
        quiet.signal(Signal::Reconfigured(screens(&[SLOW, READY])), at(6.5));
        let state = control.state(READY, &quiet, at(6.5)).unwrap();
        assert_eq!(state.unverified, Some(Failure::Deadline));
        assert_eq!(
            state.target, None,
            "the in-flight DDC write is not replayed"
        );
        assert_eq!(control.state(SLOW, &quiet, at(6.5)).unwrap().applied, None);
        assert!(control.next_writes(&quiet, at(9.0)).is_empty());
        assert_eq!(levels(&control.next_writes(&quiet, at(9.5))), [(SLOW, 0.5)]);
    }

    /// At start only software levels go back: DisplayServices and DDC levels
    /// survived the restart, and a level set with the brightness keys after
    /// the last slider commit stays.
    #[test]
    fn start_puts_back_only_software_levels() {
        let quiet = settled(&[SLOW, READY, BUILT_IN]);
        let none = Record::default();
        let mut control = Controller::default();
        control.attach(BUILT_IN, NATIVE, desired(0.5), Appeared::AtStart, &none);
        control.attach(READY, DDC, desired(0.4), Appeared::AtStart, &none);
        control.attach(SLOW, GAMMA, desired(0.6), Appeared::AtStart, &none);
        assert_eq!(control.next_due(&quiet, at(0.0)), Some(at(3.0)));
        let writes = control.next_writes(&quiet, at(3.0));
        assert_eq!(levels(&writes), [(SLOW, 0.6)]);
        assert_eq!(writes[0].method, Method::Gamma);
        control.finished(writes[0].id, WriteResult::Verified, at(3.0));
        assert_eq!(control.next_due(&quiet, at(3.0)), None);

        // The brightness keys moved the built-in display to 0.8; a restart
        // leaves it there.
        control.observed(BUILT_IN, 0.8, at(4.0));
        let mut restarted = Controller::default();
        let saved = control.saved(BUILT_IN).unwrap();
        restarted.attach(BUILT_IN, NATIVE, saved, Appeared::AtStart, &none);
        assert!(restarted.next_writes(&quiet, at(10.0)).is_empty());
    }

    /// While another app changes brightness, stored levels are not put back,
    /// but a person's level still goes and stays the desired level.
    #[test]
    fn dropped_reapplies_keep_a_persons_level() {
        let quiet = settled(&[SLOW, READY]);
        let none = Record::default();
        let mut control = Controller::default();
        control.attach(SLOW, GAMMA, desired(0.6), Appeared::AtStart, &none);
        control.attach(READY, DDC, desired(0.4), Appeared::Plugged, &none);
        control
            .set_level(SLOW, 0.3, Phase::Commit, at(1.0))
            .unwrap();
        // SLOW's stored level was replaced by the person's; only READY's
        // stored level is dropped.
        assert_eq!(control.drop_reapplies(), [READY.to_owned()]);
        assert!(control.drop_reapplies().is_empty());
        assert_eq!(levels(&control.next_writes(&quiet, at(3.0))), [(SLOW, 0.3)]);
        assert_eq!(control.next_due(&quiet, at(3.0)), None);
        assert_eq!(control.saved(READY).unwrap().desired, Some(0.4));
        assert_eq!(control.saved(SLOW).unwrap().desired, Some(0.3));
    }

    /// musterd restarts, or a dimmed display is plugged back in, while a dim
    /// is in effect: no stored level undoes the dim, and the record puts a
    /// software dim back instead.
    #[test]
    fn stored_levels_never_undo_a_dim_in_effect() {
        let quiet = settled(&[SLOW, READY, BUILT_IN]);
        let mut record = Record::default();
        let mut builtin = fake::Fake::new(Some(Hardware::DisplayServices(0.7)));
        builtin.dim(&mut record, BUILT_IN, fake::mac(3), fake::NATIVE);
        let mut external = fake::Fake::new(Some(Hardware::Ddc { raw: 70, max: 100 }));
        external.dim(&mut record, READY, fake::mac(3), fake::DDC_READY);
        let mut software = fake::Fake::new(None);
        software.scale = 0.6;
        software.dim(&mut record, SLOW, fake::mac(3), fake::GAMMA_ONLY);

        let mut control = Controller::default();
        control.attach(BUILT_IN, NATIVE, desired(0.5), Appeared::AtStart, &record);
        control.attach(READY, DDC, desired(0.4), Appeared::Plugged, &record);
        control.attach(SLOW, GAMMA, desired(0.6), Appeared::AtStart, &record);
        assert!(control.next_writes(&quiet, at(10.0)).is_empty());
        assert_eq!(control.next_due(&quiet, at(10.0)), None);
        // Nor does turning "Use DDC/CI" off and on again.
        control.set_ddc(READY, false, &record);
        control.set_ddc(READY, true, &record);
        assert!(control.next_writes(&quiet, at(11.0)).is_empty());
        assert_eq!(record.reverted(), [(SLOW.to_owned(), Reapply::Dim)]);

        // Once a person's level has ended the dim, a reconnect puts it back.
        assert!(record.slider_committed(READY, Method::Ddc, 0.4, 12_000));
        let kept = control.detach(READY).unwrap();
        control.attach(READY, DDC, kept, Appeared::Plugged, &record);
        assert_eq!(
            levels(&control.next_writes(&quiet, at(12.0))),
            [(READY, 0.4)]
        );
    }

    /// After a revert the record and the controller answer for different
    /// displays: a software dim and a waiting restore are the record's, a
    /// person's software level is the controller's.
    #[test]
    fn a_revert_gets_one_answer_per_display() {
        let quiet = settled(&[SLOW, READY, BUILT_IN]);
        let mut record = Record::default();
        let mut control = Controller::default();
        for uuid in [SLOW, READY, BUILT_IN] {
            control.attach(uuid, GAMMA, Saved::default(), Appeared::AtStart, &record);
            control
                .set_level(uuid, 0.5, Phase::Commit, at(5.0))
                .unwrap();
        }
        for write in control.next_writes(&quiet, at(5.0)) {
            control.finished(write.id, WriteResult::Verified, at(5.0));
            record.slider_committed(&write.uuid, write.method, write.level, 5_000);
        }
        // SLOW is dimmed; BUILT_IN is dimmed and its restore waits for a
        // cover to drop.
        for (uuid, covered) in [(SLOW, false), (BUILT_IN, true)] {
            let mut display = fake::Fake::new(None);
            display.scale = 0.5;
            display.dim(&mut record, uuid, fake::mac(3), fake::GAMMA_ONLY);
            if covered {
                display.restore(&mut record, uuid, fake::mac(2), fake::GAMMA_ONLY, true);
            }
        }
        let pending = record.get(BUILT_IN).unwrap().pending_restore.unwrap();

        let needs = record.reverted();
        control.helper_lost(&record, at(6.0));
        assert_eq!(
            needs,
            [
                (SLOW.to_owned(), Reapply::Dim),
                (BUILT_IN.to_owned(), Reapply::Restore(pending)),
                (READY.to_owned(), Reapply::Desired)
            ]
        );
        assert_eq!(
            levels(&control.next_writes(&quiet, at(6.0))),
            [(READY, 0.5)]
        );
    }

    /// The breaker and the spacing cover every DDC request, not only this
    /// controller's writes: reads and runs' steps wait out a backoff, count
    /// as failures, and keep 250 ms between writes.
    #[test]
    fn reads_and_run_steps_share_the_breaker() {
        let quiet = settled(&[SLOW, READY]);
        let none = Record::default();
        let mut control = Controller::default();
        control.attach(SLOW, DDC, Saved::default(), Appeared::AtStart, &none);
        control.attach(READY, DDC, Saved::default(), Appeared::AtStart, &none);
        assert_eq!(control.ddc_reach(SLOW, &quiet, at(2.0)), DdcReach::Quiet);
        assert_eq!(control.ddc_reach(SLOW, &quiet, at(4.0)), DdcReach::Ready);
        assert_eq!(
            control.ddc_reach("missing", &quiet, at(4.0)),
            DdcReach::Unavailable
        );

        // A write fails at 5 s: nothing asks SLOW's DDC until 35 s.
        control
            .set_level(SLOW, 0.3, Phase::Commit, at(5.0))
            .unwrap();
        let write = control.next_writes(&quiet, at(5.0));
        control.finished(write[0].id, WriteResult::Failed(Failure::NoReply), at(5.0));
        assert_eq!(
            control.ddc_read(SLOW, &quiet, at(6.0)),
            Some(ReadDecision::Unknown)
        );
        assert_eq!(
            control.ddc_reach(SLOW, &quiet, at(6.0)),
            DdcReach::Unavailable
        );

        // At 35 s a row's read goes first and the retry waits for it. The
        // read fails too.
        assert_eq!(
            control.ddc_read(SLOW, &quiet, at(35.0)),
            Some(ReadDecision::Read)
        );
        control.ddc_started(SLOW, DdcOp::Read, at(35.0));
        assert!(control.next_writes(&quiet, at(35.0)).is_empty());
        assert_eq!(control.next_due(&quiet, at(35.0)), None);
        control.ddc_finished(SLOW, Err(Failure::NoReply), at(35.5));
        assert_eq!(
            control.ddc_reach(SLOW, &quiet, at(40.0)),
            DdcReach::Unavailable
        );

        // A dim's DDC write fails at 66 s: the third failure in ten minutes
        // switches SLOW to gamma, and the waiting level goes there at once.
        assert_eq!(control.ddc_reach(SLOW, &quiet, at(65.5)), DdcReach::Ready);
        control.ddc_started(SLOW, DdcOp::Write, at(65.5));
        control.ddc_finished(SLOW, Err(Failure::Unverified), at(66.0));
        assert_eq!(control.method(SLOW), Some(Method::Gamma));
        assert_eq!(
            control.ddc_reach(SLOW, &quiet, at(66.0)),
            DdcReach::Unavailable
        );
        let state = control.state(SLOW, &quiet, at(66.0)).unwrap();
        assert!(state.software_fallback);
        assert_eq!(state.unverified, Some(Failure::Unverified));
        let writes = control.next_writes(&quiet, at(66.0));
        assert_eq!((writes[0].method, writes[0].level), (Method::Gamma, 0.3));
        control.finished(writes[0].id, WriteResult::Verified, at(66.0));

        // Spacing: a run's DDC write waits 250 ms after this controller's,
        // and this controller's next write waits for the run's.
        control
            .set_level(READY, 0.5, Phase::Commit, at(70.0))
            .unwrap();
        let first = control.next_writes(&quiet, at(70.0));
        assert_eq!(levels(&first), [(READY, 0.5)]);
        control.finished(first[0].id, WriteResult::Verified, at(70.1));
        assert_eq!(control.ddc_write_at(READY, at(70.1)), at(70.25));
        control.ddc_started(READY, DdcOp::Write, at(70.25));
        control
            .set_level(READY, 0.6, Phase::Commit, at(70.3))
            .unwrap();
        assert!(control.next_writes(&quiet, at(70.3)).is_empty());
        control.ddc_finished(READY, Ok(()), at(70.4));
        assert_eq!(control.next_due(&quiet, at(70.4)), Some(at(70.5)));
        let second = control.next_writes(&quiet, at(70.5));
        assert_eq!(levels(&second), [(READY, 0.6)]);
        control.finished(second[0].id, WriteResult::Verified, at(70.6));

        // A failed read backs off too; a row then gets the cached level,
        // marked stale.
        control.ddc_started(READY, DdcOp::Read, at(71.0));
        control.ddc_finished(READY, Err(Failure::Deadline), at(71.0));
        assert_eq!(
            control.ddc_read(READY, &quiet, at(72.0)),
            Some(ReadDecision::Cached {
                level: 0.6,
                stale: true
            })
        );

        // A request in flight when the helper dies counts once.
        control.ddc_started(READY, DdcOp::Read, at(110.0));
        control.helper_lost(&none, at(110.0));
        control.ddc_finished(READY, Err(Failure::Deadline), at(111.0));
        assert_eq!(control.method(READY), Some(Method::Ddc), "two failures");
        assert_eq!(
            control.ddc_reach(READY, &quiet, at(111.0)),
            DdcReach::Unavailable
        );
    }

    /// When a display's method leaves gamma, its software scale goes back to
    /// 1.0 before the hardware level is written, so the two never multiply.
    #[test]
    fn leaving_gamma_resets_the_software_scale() {
        fn one(uuid: &str, method: Method, level: f32) -> Vec<(String, Method, f32)> {
            vec![(uuid.to_owned(), method, level)]
        }
        let quiet = settled(&[SLOW, READY, BUILT_IN]);
        let none = Record::default();
        let mut control = Controller::default();
        let run = |control: &mut Controller, now: f64| {
            let writes = control.next_writes(&quiet, at(now));
            for write in &writes {
                control.finished(write.id, WriteResult::Verified, at(now));
            }
            writes
                .into_iter()
                .map(|w| (w.uuid, w.method, w.level))
                .collect::<Vec<_>>()
        };

        // "Use DDC/CI" off and the slider at 0.5: a software level.
        control.attach(READY, DDC, Saved::default(), Appeared::AtStart, &none);
        control.set_ddc(READY, false, &none);
        control
            .set_level(READY, 0.5, Phase::Commit, at(5.0))
            .unwrap();
        assert_eq!(run(&mut control, 5.0), one(READY, Method::Gamma, 0.5));
        // Back on: the scale goes to 1.0 first, then DDC gets 0.5.
        control.set_ddc(READY, true, &none);
        let reset = control.next_writes(&quiet, at(6.0));
        assert_eq!(levels(&reset), [(READY, 1.0)]);
        assert_eq!(reset[0].method, Method::Gamma);
        let state = control.state(READY, &quiet, at(6.0)).unwrap();
        assert_eq!(state.target, Some(0.5));
        control.finished(reset[0].id, WriteResult::Verified, at(6.0));
        assert_eq!(run(&mut control, 6.0), one(READY, Method::Ddc, 0.5));
        // Later DDC levels need no reset.
        control
            .set_level(READY, 0.6, Phase::Commit, at(7.0))
            .unwrap();
        assert_eq!(run(&mut control, 7.0), one(READY, Method::Ddc, 0.6));

        // Switched to gamma by the breaker, then reconnected: the same.
        let tripped = Saved {
            desired: Some(0.3),
            ddc_enabled: true,
            ddc_tripped: true,
        };
        control.attach(SLOW, DDC, tripped, Appeared::AtStart, &none);
        assert_eq!(run(&mut control, 8.0), one(SLOW, Method::Gamma, 0.3));
        let kept = control.detach(SLOW).unwrap();
        control.attach(SLOW, DDC, kept, Appeared::Plugged, &none);
        assert_eq!(run(&mut control, 20.0), one(SLOW, Method::Gamma, 1.0));
        assert_eq!(run(&mut control, 20.0), one(SLOW, Method::Ddc, 0.3));

        // A reset that fails does not hold the hardware level back; the
        // person's next level tries it again.
        control.set_ddc(SLOW, false, &none);
        assert_eq!(run(&mut control, 30.0), one(SLOW, Method::Gamma, 0.3));
        control.set_ddc(SLOW, true, &none);
        let reset = control.next_writes(&quiet, at(31.0));
        assert_eq!((reset[0].method, reset[0].level), (Method::Gamma, 1.0));
        control.finished(
            reset[0].id,
            WriteResult::Failed(Failure::Unverified),
            at(31.0),
        );
        assert_eq!(run(&mut control, 31.0), one(SLOW, Method::Ddc, 0.3));
        control
            .set_level(SLOW, 0.35, Phase::Commit, at(32.0))
            .unwrap();
        assert_eq!(run(&mut control, 32.0), one(SLOW, Method::Gamma, 1.0));
        assert_eq!(run(&mut control, 32.0), one(SLOW, Method::Ddc, 0.35));

        // A dim's software black on a display with hardware control goes
        // the same way once the person takes the slider.
        control.attach(BUILT_IN, NATIVE, Saved::default(), Appeared::AtStart, &none);
        control.gamma_written(BUILT_IN, 0.0, true);
        control
            .set_level(BUILT_IN, 0.4, Phase::Preview, at(40.0))
            .unwrap();
        assert_eq!(run(&mut control, 40.0), one(BUILT_IN, Method::Gamma, 1.0));
        assert_eq!(
            run(&mut control, 40.0),
            one(BUILT_IN, Method::DisplayServices, 0.4)
        );
        // A revert takes every software scale with it.
        control.gamma_written(BUILT_IN, 0.0, true);
        control.reverted(&none);
        control
            .set_level(BUILT_IN, 0.5, Phase::Commit, at(41.0))
            .unwrap();
        assert_eq!(
            run(&mut control, 41.0),
            one(BUILT_IN, Method::DisplayServices, 0.5)
        );
    }

    #[test]
    fn verification_tolerances() {
        assert!(display_services_verified(0.5, 0.5009));
        assert!(!display_services_verified(0.5, 0.502));
        assert!(gamma_verified(0.5, 0.514));
        assert!(!gamma_verified(0.5, 0.516));
        assert!(!gamma_verified(0.5, f32::NAN));
        let reading = crate::ddc::Reading {
            current: 40,
            maximum: 100,
        };
        assert!(ddc_verified(40, reading));
        assert!(!ddc_verified(41, reading));
        assert_eq!(Method::DisplayServices.verify().reads, 3);
        assert_eq!(Method::Ddc.verify().interval, Duration::from_millis(250));
    }

    #[test]
    fn saved_levels_round_trip_and_drop_bad_entries() {
        let mut saved = BTreeMap::new();
        saved.insert(SLOW.to_owned(), desired(0.4));
        saved.insert(
            READY.to_owned(),
            Saved {
                desired: None,
                ddc_enabled: false,
                ddc_tripped: true,
            },
        );
        assert_eq!(decode_saved(&encode_saved(&saved)), saved);
        let text = format!(
            r#"{{"{SLOW}":{{"desired":0.4}},"bad":{{"desired":0.1}},"{READY}":{{"desired":7.0}},"{BUILT_IN}":{{"desired":"high"}}}}"#
        );
        // An entry that does not parse is dropped on its own.
        let read = decode_saved(text.as_bytes());
        assert_eq!(read.len(), 1);
        assert!(read[SLOW].ddc_enabled, "missing fields take defaults");
        assert!(decode_saved(b"not json").is_empty());
    }
}
