// Portions of this file are ported from Flowbar
// `Sources/Flowbar/Universal/DeskLock.swift` (`DeskLockPolicy`) and
// `UniversalController.swift` (`Suspension`, `localPointerOnly`, `canStart`,
// `pause`, `interrupted`, `screenDidLock`, `shareLock`, `lockDesk`,
// `lockForDesk`), MIT License, Copyright (c) 2026 Sheng. The full MIT notice
// is in docs/third-party/flowbar-MIT.txt (docs/DESK_INPUT_SPEC.md R4).

//! The desk engine's safety policy (docs/DESK_INPUT_SPEC.md section 5,
//! R133–R135, R143, R144, R146, R147).
//!
//! Everything here is a pure decision over typed state: the caller (the
//! engine thread in `muster-platform`, or `crate::sim` in tests) performs
//! the OS calls through the [`Shim`] trait and the desk messages through the
//! desk layer. The pieces:
//!
//! - [`Cadence`] and [`pump`]: the engine loop's heartbeat (R83) and its
//!   periodic reads of Secure Input (R133), status (R82) and displays (R73);
//!   the residual-risk stall count of R101.
//! - [`Sharing`]: the desk's intent to share, paused preserving intent and
//!   resumed when every Mac is ready, interruption counting (three within
//!   60 s stop sharing, R87) and the emergency chord's stop (R90).
//! - [`TapRetry`], [`Liveness`], [`Readiness`], [`InputCapabilities`]: the
//!   tap re-enable retry rule (R87), adapter failures and the 5 s readiness
//!   deadline (R81, R103, R104, R143).
//! - [`Availability`], [`Member`], [`can_share`], [`apply_members`],
//!   [`DisplayWatch`]: which Macs are destinations, pointer-only sources or
//!   cursor targets (R72, R73, R91–R93), Locked Use (R94) and a bound Muster
//!   Remote session (R146).
//! - [`Inhibit`] and [`LockedUseRequest`]: the Locked Use handshake (R94).
//! - [`UserActivity`]: injected input is user activity (R95, R147).
//! - [`DeskLockPolicy`] and [`LockTogether`]: locking the other Macs when a
//!   person locks one, without echo (ported from Flowbar's MIT `DeskLock`).
//! - [`CrashRecord`], [`CrashJournal`], [`recover`]: the crash-recovery
//!   record of injected modifiers and buttons (R144).
//! - [`replace_desk_visitor`], [`viewer_may_capture`]: coexistence with
//!   Muster Remote (R146, owner decision 10, Appendix B).
//! - [`SecureInputWatch`]: Secure Event Input at the source (R133; owner
//!   decision 9: the edge becomes a solid wall). At a target Secure Input
//!   never closes a gate (R134), so [`Availability::gates`] ignores it.
//!
//! Nothing here is display text: reasons are typed values ([`Report`],
//! [`PauseReason`]) that a shell maps to catalog strings.

use std::collections::{BTreeSet, VecDeque};

use muster_core::DeviceId;

use crate::event::{Button, Epoch, Modifier, Modifiers};
use crate::geometry::Panel;
use crate::held::ReleaseTrigger;
use crate::keymap::macos;
use crate::shim::{
    Access, ConsoleSample, InputPermissions, RepairKind, Shim, ShimDisplay, ShimError, ShimResult,
    ShimStatusReport, usable_panels,
};
use crate::source::{Escape, EscapeKind, Interruptions, Mode, Outgoing, SourceEngine, Streams};
use crate::target::TargetEngine;
use crate::validate::{Gates, ShimRecord};

const MS: u64 = 1_000_000;
const SEC: u64 = 1_000_000_000;

fn bump(counter: &mut u64) {
    *counter = counter.saturating_add(1);
}

// ---------------------------------------------------------------------------
// The engine loop (R83, R73, R82, R101, R133)
// ---------------------------------------------------------------------------

/// The engine heartbeats the shim at least this often, from the loop that
/// drains the queue and after draining, so a heartbeat proves the drain loop
/// is alive (R83; Flowbar's `DeskInputBridge` pinged its helper every 0.2 s).
pub const HEARTBEAT_INTERVAL_NS: u64 = 200 * MS;
/// The shim watchdog expires after this long without a heartbeat: five
/// missed heartbeats (R83).
pub const HEARTBEAT_TIMEOUT_NS: u64 = 1000 * MS;
/// Secure Event Input is polled at least this often, with the heartbeat
/// (R133).
pub const SECURE_INPUT_POLL_NS: u64 = 200 * MS;
/// Shim status is read at least this often while the adapter runs (R82),
/// which also serves the reverse liveness check of R81.
pub const STATUS_INTERVAL_NS: u64 = SEC;
/// Displays are re-read at least this often, because delivery of the
/// reconfiguration callback is not documented (R73).
pub const DISPLAY_POLL_NS: u64 = SEC;
/// Records drained per `drain` call.
pub const DRAIN_BATCH: usize = 64;
/// [`pump`] returns after this many full batches, so the engine thread also
/// serves its target engine and timers while the queue stays saturated.
pub const MAX_BATCHES_PER_PUMP: usize = 8;

/// The engine thread's monotonic clock (`CLOCK_UPTIME_RAW` nanoseconds on a
/// Mac; a controllable clock in `crate::sim`).
pub trait Clock {
    fn now_ns(&mut self) -> u64;
}

/// What periodic work [`Cadence::due`] found due.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Due {
    /// Poll `secure_input` (R133).
    pub secure_input: bool,
    /// Read `status` (R82) and check liveness (R81, R143).
    pub status: bool,
    /// Re-read `displays` (R73).
    pub displays: bool,
}

/// The engine loop's schedule (R83, R73, R82, R133).
///
/// R101, residual risk: when the whole `musterd` process is frozen neither
/// the engine nor the shim's watchdog runs, and a mouse the shim dissociated
/// stays dissociated until the process continues or exits. No separate
/// watchdog process is built (accepted for this version). What the engine
/// can do is notice afterwards: a gap between two heartbeats of at least
/// [`HEARTBEAT_TIMEOUT_NS`] means the drain loop, or the whole process, was
/// stalled long enough for the watchdog to expire. Such gaps are counted in
/// [`Cadence::stalls`] for diagnostics; device acceptance D16 measures the
/// behavior itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cadence {
    last_heartbeat: Option<u64>,
    last_secure_input: Option<u64>,
    last_status: Option<u64>,
    last_displays: Option<u64>,
    longest_gap_ns: u64,
    stalls: u64,
    heartbeat_errors: u64,
}

impl Cadence {
    pub fn new() -> Cadence {
        Cadence::default()
    }

    /// Whether the drain loop should heartbeat now. Half the interval is the
    /// threshold, so the next heartbeat is never later than
    /// [`HEARTBEAT_INTERVAL_NS`] as long as one record takes less than half
    /// of it to handle.
    pub fn heartbeat_due(&self, now_ns: u64) -> bool {
        self.last_heartbeat
            .is_none_or(|t| now_ns.saturating_sub(t) >= HEARTBEAT_INTERVAL_NS / 2)
    }

    /// Heartbeats the shim (R80, R83) and measures the gap since the last
    /// heartbeat (R101).
    pub fn heartbeat<S: Shim + ?Sized>(&mut self, shim: &mut S, now_ns: u64) -> ShimResult<()> {
        if let Some(t) = self.last_heartbeat {
            let gap = now_ns.saturating_sub(t);
            self.longest_gap_ns = self.longest_gap_ns.max(gap);
            if gap >= HEARTBEAT_TIMEOUT_NS {
                bump(&mut self.stalls);
            }
        }
        self.last_heartbeat = Some(now_ns);
        let result = shim.heartbeat();
        if result.is_err() {
            bump(&mut self.heartbeat_errors);
        }
        result
    }

    /// The periodic reads due at `now_ns`; each one returned as due is
    /// scheduled again from `now_ns`. Secure Input and displays are read
    /// only while this Mac serves an active desk (R73, R133); status is read
    /// whenever the adapter runs (R82, R81).
    pub fn due(&mut self, now_ns: u64, active: bool) -> Due {
        let take = |last: &mut Option<u64>, period: u64| {
            let due = last.is_none_or(|t| now_ns.saturating_sub(t) >= period);
            if due {
                *last = Some(now_ns);
            }
            due
        };
        Due {
            secure_input: active && take(&mut self.last_secure_input, SECURE_INPUT_POLL_NS),
            status: take(&mut self.last_status, STATUS_INTERVAL_NS),
            displays: active && take(&mut self.last_displays, DISPLAY_POLL_NS),
        }
    }

    /// The last heartbeat, for diagnostics.
    pub fn last_heartbeat(&self) -> Option<u64> {
        self.last_heartbeat
    }

    /// The longest gap between two heartbeats so far.
    pub fn longest_gap_ns(&self) -> u64 {
        self.longest_gap_ns
    }

    /// Heartbeat gaps of at least the watchdog timeout (R101).
    pub fn stalls(&self) -> u64 {
        self.stalls
    }

    /// Heartbeat calls the shim refused.
    pub fn heartbeat_errors(&self) -> u64 {
        self.heartbeat_errors
    }

    /// The adapter restarted: a new schedule.
    pub fn reset(&mut self) {
        *self = Cadence::default();
    }
}

/// What one [`pump`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pump {
    pub records: usize,
    pub batches: usize,
    /// Every batch came back full: more records may be waiting.
    pub saturated: bool,
    /// Ring records lost (`seq` gaps) during this pump; [`Liveness`]
    /// decides whether they can be reconciled (R143).
    pub lost: u64,
    /// A shim call of the loop failed; an adapter failure when
    /// [`AdapterFailure::from_error`] says so (R143).
    pub error: Option<ShimError>,
}

/// One turn of the engine loop for this Mac's own input (R83): drains the
/// shim in batches of `buf.len()` records, hands each record to the source
/// engine, and heartbeats after every batch, and within a batch whenever
/// [`Cadence::heartbeat_due`] says so, so the heartbeat keeps its cadence
/// while a saturated queue is drained. Returns once the queue is empty or
/// after [`MAX_BATCHES_PER_PUMP`] full batches. Every call heartbeats at
/// least once unless `drain` fails first.
pub fn pump<S, C>(
    shim: &mut S,
    source: &mut SourceEngine,
    streams: &mut Streams,
    cadence: &mut Cadence,
    clock: &mut C,
    buf: &mut [ShimRecord],
    out: &mut Vec<Outgoing>,
) -> Pump
where
    S: Shim + ?Sized,
    C: Clock + ?Sized,
{
    let mut pump = Pump::default();
    if buf.is_empty() {
        let now = clock.now_ns();
        if let Err(error) = cadence.heartbeat(shim, now) {
            pump.error = Some(error);
        }
        return pump;
    }
    let lost_before = source.counters().lost_records;
    let mut saturated = true;
    for _ in 0..MAX_BATCHES_PER_PUMP {
        let count = match shim.drain(buf) {
            Ok(count) => count.min(buf.len()),
            Err(error) => {
                pump.error = Some(error);
                saturated = false;
                break;
            }
        };
        pump.batches += 1;
        for record in &buf[..count] {
            let now = clock.now_ns();
            source.handle_record(shim, streams, record, now, out);
            pump.records += 1;
            let now = clock.now_ns();
            if cadence.heartbeat_due(now) {
                if let Err(error) = cadence.heartbeat(shim, now) {
                    pump.error.get_or_insert(error);
                }
            }
        }
        let now = clock.now_ns();
        source.end_batch(shim, now);
        if let Err(error) = cadence.heartbeat(shim, now) {
            pump.error.get_or_insert(error);
        }
        if count < buf.len() {
            saturated = false;
            break;
        }
    }
    pump.saturated = saturated && pump.error.is_none();
    pump.lost = source.counters().lost_records.saturating_sub(lost_before);
    pump
}

// ---------------------------------------------------------------------------
// Sharing: intent, pauses, interruptions, the chord (R73, R87, R90, R96)
// ---------------------------------------------------------------------------

/// Input capture that stopped by itself on a Mac (R87; Flowbar
/// `interrupted`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Interruption {
    /// The shim's heartbeat watchdog expired (R83, R84).
    Watchdog,
    /// The shim's ring overflowed while suppressing (R49 F12).
    Overflow,
    /// macOS disabled the tap while the console was unlocked (R86, R135).
    TapDisabled,
}

/// Why the desk paused or stopped. Diagnostic, not display text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PauseReason {
    /// The owner paused or stopped sharing.
    Owner,
    /// The emergency chord was pressed on a Mac (R90).
    Chord,
    /// Input capture stopped by itself on a Mac (R87).
    Interrupted(Interruption),
    /// The third interruption within 60 s (R87).
    RepeatedInterruptions(Interruption),
    /// A Mac's availability changed: lock, sleep, screens, session, no
    /// displays, Locked Use, a bound Remote session, a Mac joining or
    /// leaving (R91, R94, R146).
    Availability,
    /// A Mac's usable display set changed (R73).
    DisplaysChanged,
    /// The PeerLink connection to a Mac dropped (R96).
    PeerLost,
    /// A Mac's input adapter failed (R143).
    AdapterFailed(AdapterFailure),
}

impl PauseReason {
    /// The release trigger every stream is released with (R96).
    pub fn trigger(self) -> ReleaseTrigger {
        match self {
            PauseReason::Owner => ReleaseTrigger::DeskStopped,
            PauseReason::Chord
            | PauseReason::Interrupted(_)
            | PauseReason::RepeatedInterruptions(_) => ReleaseTrigger::Escape,
            PauseReason::Availability => ReleaseTrigger::Suspended,
            PauseReason::DisplaysChanged => ReleaseTrigger::DisplaysChanged,
            PauseReason::PeerLost => ReleaseTrigger::PeerLost,
            PauseReason::AdapterFailed(_) => ReleaseTrigger::AdapterStopped,
        }
    }
}

/// What [`Sharing`] asks the desk layer to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharingCommand {
    /// Arm every ready member at this epoch (R8 item 1): Macs that are
    /// available with a filtering tap, pointer-only Macs with a listen-only
    /// tap (R93).
    Arm { epoch: Epoch },
    /// Disarm every Mac: every stream is released on its target with this
    /// trigger and every sending cursor returns home (R96).
    Disarm { trigger: ReleaseTrigger },
    /// Restore desk-wide dimming (R90; the brightness feature, owner
    /// decision 6, Appendix B).
    RestoreDimming,
}

/// One recorded pause (Flowbar keeps the recent pauses so that a desk that
/// stopped can be traced).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PauseRecord {
    pub reason: PauseReason,
    /// The desk resumes by itself once every Mac is ready.
    pub resumes: bool,
    pub at_ns: u64,
}

/// At most this many pauses are kept (R100).
pub const PAUSE_HISTORY: usize = 16;

/// The desk's intent to share and its activation (R87, R90; Flowbar
/// `UniversalController.pause`, `interrupted`, `resumeIfReady`).
///
/// Muster has no coordinator: the desk layer of every Mac runs the same
/// policy over the same membership, so interruptions are counted for the
/// whole desk, whichever Mac reported them, as Flowbar's coordinator did.
/// The per-Mac [`Escape::resumes`] is that Mac's own view; this count
/// decides.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sharing {
    wanted: bool,
    active: Option<Epoch>,
    interruptions: Interruptions,
    pauses: VecDeque<PauseRecord>,
}

impl Sharing {
    pub fn new() -> Sharing {
        Sharing::default()
    }

    /// The owner wants the desk shared; a paused desk waits to resume.
    pub fn wanted(&self) -> bool {
        self.wanted
    }

    /// The epoch of the current activation, `None` while paused or stopped.
    pub fn active(&self) -> Option<Epoch> {
        self.active
    }

    /// A paused desk that resumes by itself once it can (Flowbar
    /// `resumePending`).
    pub fn resume_pending(&self) -> bool {
        self.wanted && self.active.is_none()
    }

    /// Recent pauses, oldest first.
    pub fn pauses(&self) -> impl Iterator<Item = &PauseRecord> {
        self.pauses.iter()
    }

    pub fn last_pause(&self) -> Option<&PauseRecord> {
        self.pauses.back()
    }

    fn record(&mut self, reason: PauseReason, resumes: bool, now_ns: u64) {
        if self.pauses.len() == PAUSE_HISTORY {
            self.pauses.pop_front();
        }
        self.pauses.push_back(PauseRecord {
            reason,
            resumes,
            at_ns: now_ns,
        });
    }

    /// The owner starts sharing: interruptions count afresh (R87) and the
    /// desk is armed with a new epoch if it can be shared now; otherwise it
    /// is armed by [`Sharing::resume_if_ready`] once it can.
    pub fn start(
        &mut self,
        members: &[Member],
        epoch: impl FnOnce() -> Epoch,
    ) -> Vec<SharingCommand> {
        self.wanted = true;
        self.interruptions.clear();
        self.resume_if_ready(members, epoch)
    }

    /// Pauses the desk. Unless `preserving_intent`, the desk is forgotten:
    /// it stays off until the owner starts it again, as the owner's own
    /// pause and the chord do (R90). A pause that preserves intent resumes
    /// by itself ([`Sharing::resume_if_ready`]).
    pub fn pause(
        &mut self,
        reason: PauseReason,
        preserving_intent: bool,
        now_ns: u64,
    ) -> Vec<SharingCommand> {
        if !preserving_intent {
            self.wanted = false;
        }
        let was_active = self.active.take();
        if was_active.is_some() || !preserving_intent {
            self.record(reason, preserving_intent, now_ns);
        }
        let mut commands = Vec::new();
        if was_active.is_some() {
            commands.push(SharingCommand::Disarm {
                trigger: reason.trigger(),
            });
        }
        if reason == PauseReason::Chord {
            commands.push(SharingCommand::RestoreDimming);
        }
        commands
    }

    /// Input capture stopped by itself on a Mac (R87; Flowbar
    /// `interrupted`): the desk pauses preserving intent and resumes when
    /// every Mac is ready; the third interruption within 60 s stops sharing
    /// until the owner starts it again. While the desk is not active an
    /// interruption changes nothing: macOS can disable a tap while nothing
    /// is shared, and that must not forget a desk waiting to resume.
    pub fn interrupted(&mut self, kind: Interruption, now_ns: u64) -> Vec<SharingCommand> {
        if self.active.is_none() {
            return Vec::new();
        }
        if self.interruptions.record(now_ns) {
            self.interruptions.clear();
            self.pause(PauseReason::RepeatedInterruptions(kind), false, now_ns)
        } else {
            self.pause(PauseReason::Interrupted(kind), true, now_ns)
        }
    }

    /// The desk's reaction to a Mac's escape (R87, R90, R135). That Mac's
    /// source engine has already released its stream, returned its cursor
    /// home and disarmed itself.
    ///
    /// - The chord stops sharing without resume and restores dimming (R90).
    /// - Watchdog, overflow and tap-disabled escapes are interruptions.
    /// - A tap disabled by the lock screen is a lock, not an interruption
    ///   (R135): the lock suspension handles it ([`Availability`]).
    /// - `TAP_REENABLE_FAILED` and `TAP_THREAD_EXITED` are handled by
    ///   [`TapRetry`] and as adapter failures (R87, R143).
    pub fn on_escape(&mut self, escape: &Escape, now_ns: u64) -> Vec<SharingCommand> {
        match escape.kind {
            EscapeKind::Chord(_) => self.pause(PauseReason::Chord, false, now_ns),
            EscapeKind::Watchdog => self.interrupted(Interruption::Watchdog, now_ns),
            EscapeKind::Overflow => self.interrupted(Interruption::Overflow, now_ns),
            EscapeKind::TapDisabled { .. } => self.interrupted(Interruption::TapDisabled, now_ns),
            EscapeKind::Locked | EscapeKind::TapReenableFailed | EscapeKind::TapThreadExited => {
                Vec::new()
            }
        }
    }

    /// A Mac's availability changed (R91, R94, R146; Flowbar
    /// `setSessionSuspended`): an active desk pauses preserving intent and
    /// resumes with the new set of destinations.
    pub fn availability_changed(&mut self, now_ns: u64) -> Vec<SharingCommand> {
        self.pause_if_active(PauseReason::Availability, now_ns)
    }

    /// A Mac's usable display set changed (R73): the desk pauses
    /// preserving intent, which releases every stream and returns sending
    /// cursors home before any geometry is used again.
    pub fn displays_changed(&mut self, now_ns: u64) -> Vec<SharingCommand> {
        self.pause_if_active(PauseReason::DisplaysChanged, now_ns)
    }

    /// The PeerLink connection to a Mac dropped (R96).
    pub fn peer_lost(&mut self, now_ns: u64) -> Vec<SharingCommand> {
        self.pause_if_active(PauseReason::PeerLost, now_ns)
    }

    /// A Mac's adapter failed (R143): the desk pauses preserving intent
    /// and resumes with that Mac unavailable.
    pub fn adapter_failed(&mut self, failure: AdapterFailure, now_ns: u64) -> Vec<SharingCommand> {
        self.pause_if_active(PauseReason::AdapterFailed(failure), now_ns)
    }

    fn pause_if_active(&mut self, reason: PauseReason, now_ns: u64) -> Vec<SharingCommand> {
        if self.active.is_none() {
            return Vec::new();
        }
        self.pause(reason, true, now_ns)
    }

    /// Re-arms a desk that was paused preserving intent, under a new epoch,
    /// once it can be shared again (Flowbar `resumeIfReady`). A resumed
    /// desk keeps its layout; only the epoch is new.
    pub fn resume_if_ready(
        &mut self,
        members: &[Member],
        epoch: impl FnOnce() -> Epoch,
    ) -> Vec<SharingCommand> {
        if !self.wanted || self.active.is_some() || !can_share(members) {
            return Vec::new();
        }
        let epoch = epoch();
        self.active = Some(epoch);
        vec![SharingCommand::Arm { epoch }]
    }
}

/// What the menu bar panel reports (typed; the shell maps each to a
/// catalog string).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Report {
    /// The adapter started and is not ready yet (R143 "preparing input").
    PreparingInput,
    /// No readiness within 5 s: input could not start; the panel points to
    /// the permission panes (R143).
    InputCouldNotStart,
    /// An adapter failure; local control was restored (R143).
    LocalControlRestored(AdapterFailure),
    /// The tap could not be re-enabled; a retry is scheduled (R87).
    TapRetrying,
    /// Sharing stopped and does not resume by itself (R87, R90).
    SharingStopped(PauseReason),
    /// Secure Input on this Mac blocks sharing (R133).
    SecureInputOn,
    /// Locked Use did not unlock because the engine did not acknowledge
    /// inhibit within 2 s (R94).
    LockedUseFailedClosed,
}

// ---------------------------------------------------------------------------
// Adapter failures, liveness, retries and readiness (R81, R87, R103, R104,
// R143)
// ---------------------------------------------------------------------------

/// An adapter failure (R143). Diagnostic, not display text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AdapterFailure {
    /// A shim call returned `MI_E_INTERNAL` (or a status the engine does not
    /// know).
    Internal,
    /// A shim call returned `MI_E_THREAD`.
    Thread,
    /// The tap thread stopped (`TAP_THREAD_EXITED`, or `t1_tick` stopped
    /// advancing for 1 s, R81).
    TapThreadExited,
    /// The tap stayed disabled after the retries of R87.
    TapReenableFailed,
    /// A ring `seq` gap the engine cannot reconcile.
    RecordGap,
}

impl AdapterFailure {
    /// The failure a shim error is, if it is one (R143).
    pub fn from_error(error: ShimError) -> Option<AdapterFailure> {
        match error {
            ShimError::Thread => Some(AdapterFailure::Thread),
            ShimError::Internal | ShimError::Unknown(_) => Some(AdapterFailure::Internal),
            _ => None,
        }
    }

    /// The failure an escape is, if it is one (R143). `TAP_REENABLE_FAILED`
    /// becomes one only after the retries ([`TapRetry`]).
    pub fn from_escape(kind: EscapeKind) -> Option<AdapterFailure> {
        match kind {
            EscapeKind::TapThreadExited => Some(AdapterFailure::TapThreadExited),
            _ => None,
        }
    }
}

/// `t1_tick` that does not advance for this long means the tap thread is
/// gone (R81).
pub const T1_STALL_NS: u64 = SEC;

/// Reverse liveness and record-gap reconciliation (R81, R143), from the
/// status reports the engine reads at least once per second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Liveness {
    /// The last `t1_tick` value and when it was first seen.
    tick: Option<(u64, u64)>,
    lost: u64,
}

impl Liveness {
    /// Records lost in drained batches ([`Pump::lost`]).
    pub fn lost(&mut self, records: u64) {
        self.lost = self.lost.saturating_add(records);
    }

    /// Checks one status report:
    ///
    /// - While a tap runs, `t1_tick` advances every 200 ms; one that stays
    ///   the same for 1 s is `TAP_THREAD_EXITED` (R81).
    /// - A record can be missing from the ring only because the shim
    ///   dropped it in mode Pass, where nothing was suppressed and so
    ///   nothing was lost locally (R53), and counted it in `dropped_pass`.
    ///   More lost records than that is a gap the engine cannot reconcile
    ///   (R143).
    pub fn observe(
        &mut self,
        status: &ShimStatusReport,
        tap_running: bool,
        now_ns: u64,
    ) -> Option<AdapterFailure> {
        if tap_running {
            match self.tick {
                Some((tick, since)) if tick == status.t1_tick => {
                    if now_ns.saturating_sub(since) >= T1_STALL_NS {
                        return Some(AdapterFailure::TapThreadExited);
                    }
                }
                _ => self.tick = Some((status.t1_tick, now_ns)),
            }
        } else {
            self.tick = None;
        }
        if self.lost > status.dropped_pass {
            return Some(AdapterFailure::RecordGap);
        }
        None
    }

    /// The adapter restarted with a new handle: counters start at zero.
    pub fn reset(&mut self) {
        *self = Liveness::default();
    }
}

/// After `TAP_REENABLE_FAILED` the tap is retried after this delay (R87).
pub const TAP_RETRY_DELAY_NS: u64 = 3 * SEC;
/// At most this many tap retries per minute (R87).
pub const TAP_RETRIES_PER_MINUTE: usize = 3;
const TAP_RETRY_WINDOW_NS: u64 = 60 * SEC;

/// What to do after the tap could not be re-enabled (R87).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapRetryPlan {
    /// `tap_stop` now and `tap_start` again at this time.
    RetryAt(u64),
    /// Three retries within a minute did not help: an adapter failure
    /// (R143), reported in the menu bar panel.
    GiveUp,
}

/// The tap re-enable retry rule (R87): on `TAP_REENABLE_FAILED` the engine
/// stops the tap, retries `tap_start` after 3 s at most three times per
/// minute, and otherwise reports the failure. Never a tight loop (R143).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TapRetry {
    attempts: VecDeque<u64>,
    next: Option<u64>,
}

impl TapRetry {
    /// The tap could not be re-enabled, or a retry's `tap_start` failed, at
    /// `now_ns`.
    pub fn failed(&mut self, now_ns: u64) -> TapRetryPlan {
        while self
            .attempts
            .front()
            .is_some_and(|t| now_ns.saturating_sub(*t) >= TAP_RETRY_WINDOW_NS)
        {
            self.attempts.pop_front();
        }
        if self.attempts.len() >= TAP_RETRIES_PER_MINUTE {
            self.next = None;
            return TapRetryPlan::GiveUp;
        }
        let at = now_ns.saturating_add(TAP_RETRY_DELAY_NS);
        self.next = Some(at);
        TapRetryPlan::RetryAt(at)
    }

    /// Whether a retry is due at `now_ns`; if so it counts as an attempt.
    pub fn take_due(&mut self, now_ns: u64) -> bool {
        if self.next.is_some_and(|t| now_ns >= t) {
            self.next = None;
            self.attempts.push_back(now_ns);
            true
        } else {
            false
        }
    }

    /// The pending retry time.
    pub fn pending(&self) -> Option<u64> {
        self.next
    }
}

/// What this Mac's adapter can do (R103, R104), confirmed by measurement:
/// capabilities come from the tap's measured event mask, not from preflight
/// answers alone (R44).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct InputCapabilities {
    /// A filtering tap whose effective mask kept key down, key up and flags
    /// changed (bits 10, 11, 12).
    pub capture_keyboard: bool,
    /// The effective mask kept mouse moved and the left and right drags
    /// (bits 5, 6, 7).
    pub capture_pointer: bool,
    /// A filtering (not listen-only) tap is running.
    pub suppress: bool,
    /// Post Event is granted (`CGPreflightPostEventAccess`; D3 confirms).
    pub inject: bool,
    /// A preflight reports a grant but tap creation failed or the key bits
    /// were cleared: grants are cached per process, so the daemon must
    /// restart (R104).
    pub restart_required: bool,
}

const KEY_BITS: u64 = 1 << 10 | 1 << 11 | 1 << 12;
const POINTER_BITS: u64 = 1 << 5 | 1 << 6 | 1 << 7;

impl InputCapabilities {
    /// Measures the capabilities (R103, R104) from the permissions `musterd`
    /// read for itself (R102) and the result of `tap_start` with a
    /// filtering tap; `filter_tap` is `None` when this Mac does not capture
    /// (it only receives).
    pub fn measure(
        permissions: &InputPermissions,
        filter_tap: Option<&ShimResult<u64>>,
    ) -> InputCapabilities {
        let mask = match filter_tap {
            Some(Ok(mask)) => Some(*mask),
            _ => None,
        };
        let capture_keyboard = mask.is_some_and(|m| m & KEY_BITS == KEY_BITS);
        let capture_pointer = mask.is_some_and(|m| m & POINTER_BITS == POINTER_BITS);
        let tap_failed = matches!(filter_tap, Some(Err(_)));
        // Which grant gates key events is OPEN-7; either one counts here.
        let key_grant = permissions.listen_event == Access::Granted
            || permissions.input_monitoring == Access::Granted;
        let restart_required = (tap_failed && permissions.accessibility == Access::Granted)
            || (mask.is_some() && !capture_keyboard && key_grant);
        InputCapabilities {
            capture_keyboard,
            capture_pointer,
            suppress: mask.is_some(),
            inject: permissions.post_event == Access::Granted,
            restart_required,
        }
    }

    /// This Mac can send its pointer to other Macs; without keyboard
    /// capture it shares its pointer only, and the panel says so (R105).
    pub fn can_send(&self) -> bool {
        self.capture_pointer && self.suppress
    }
}

/// A Mac reports its capabilities within this long of starting its adapter,
/// or the panel reports that input could not start (R143; Flowbar's 5 s
/// readiness deadline).
pub const READINESS_DEADLINE_NS: u64 = 5 * SEC;

/// Where this Mac's adapter is (R143).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReadinessState {
    /// Not started, or stopped in order.
    #[default]
    Stopped,
    /// Started at this time ("preparing input"): neither armed nor a
    /// destination.
    Preparing { since_ns: u64 },
    /// Ready with these capabilities; the Mac may join an active desk.
    Ready(InputCapabilities),
    /// Not ready within 5 s ([`Report::InputCouldNotStart`]). Still not a
    /// destination; a late readiness is still accepted.
    TimedOut,
    /// Failed after readiness; local control was restored. Restarted only by
    /// the owner (R143).
    Failed(AdapterFailure),
}

/// The adapter's readiness and failure (R143; Flowbar
/// `DeskInputDriving.ready`, `onReady`, `onFailure`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Readiness {
    state: ReadinessState,
}

/// What the caller does after [`Readiness::fail`] (R143), in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FailureActions {
    /// `muster_input_destroy`: a local restore that releases everything
    /// injected and associates and shows the cursor.
    pub destroy: bool,
    /// [`Availability::set_failed`]: this Mac is unavailable to the desk.
    pub mark_unavailable: bool,
    /// [`Sharing::adapter_failed`]: the desk pauses preserving intent.
    pub pause_preserving_intent: bool,
    pub report: Report,
}

impl Readiness {
    pub fn state(&self) -> ReadinessState {
        self.state
    }

    /// Only a ready Mac joins an active desk.
    pub fn is_ready(&self) -> bool {
        matches!(self.state, ReadinessState::Ready(_))
    }

    pub fn capabilities(&self) -> Option<InputCapabilities> {
        match self.state {
            ReadinessState::Ready(capabilities) => Some(capabilities),
            _ => None,
        }
    }

    /// The adapter starts at `now_ns`. False after a failure: only the
    /// owner restarts a failed adapter ([`Readiness::restart_by_owner`]),
    /// never a loop (R143).
    pub fn start(&mut self, now_ns: u64) -> bool {
        if matches!(self.state, ReadinessState::Failed(_)) {
            return false;
        }
        self.state = ReadinessState::Preparing { since_ns: now_ns };
        true
    }

    /// An explicit owner action restarts the adapter, also after a failure.
    pub fn restart_by_owner(&mut self, now_ns: u64) {
        self.state = ReadinessState::Preparing { since_ns: now_ns };
    }

    /// The adapter reports its measured capabilities (R143): ABI checked,
    /// handle created, permissions read and, if this Mac may send,
    /// `tap_start` returned. Accepted while preparing, also after the
    /// deadline passed.
    pub fn ready(&mut self, capabilities: InputCapabilities) -> bool {
        match self.state {
            ReadinessState::Preparing { .. } | ReadinessState::TimedOut => {
                self.state = ReadinessState::Ready(capabilities);
                true
            }
            _ => false,
        }
    }

    /// [`Report::InputCouldNotStart`], once, when 5 s passed without
    /// readiness.
    pub fn poll(&mut self, now_ns: u64) -> Option<Report> {
        match self.state {
            ReadinessState::Preparing { since_ns }
                if now_ns.saturating_sub(since_ns) >= READINESS_DEADLINE_NS =>
            {
                self.state = ReadinessState::TimedOut;
                Some(Report::InputCouldNotStart)
            }
            _ => None,
        }
    }

    /// An adapter failure (R143). The first failure of a running adapter
    /// returns what the caller must do; a stopped or already failed
    /// adapter returns `None`.
    pub fn fail(&mut self, failure: AdapterFailure) -> Option<FailureActions> {
        match self.state {
            ReadinessState::Stopped | ReadinessState::Failed(_) => None,
            _ => {
                self.state = ReadinessState::Failed(failure);
                Some(FailureActions {
                    destroy: true,
                    mark_unavailable: true,
                    pause_preserving_intent: true,
                    report: Report::LocalControlRestored(failure),
                })
            }
        }
    }

    /// An orderly stop (R144: `destroy` before the process exits).
    pub fn stop(&mut self) {
        self.state = ReadinessState::Stopped;
    }
}

// ---------------------------------------------------------------------------
// Availability, destinations and membership (R72, R73, R91–R94, R146)
// ---------------------------------------------------------------------------

/// A reason a Mac is not fully available (Flowbar
/// `UniversalController.Suspension`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Suspension {
    /// The console is locked (or not on console, or login not done).
    Lock,
    /// The Mac is going to sleep.
    Sleep,
    /// The session resigned the console.
    Session,
    /// The displays are asleep.
    Screens,
    /// No usable display (R72), for example a closed lid without an
    /// external display.
    Displays,
}

impl Suspension {
    pub const ALL: [Suspension; 5] = [
        Suspension::Lock,
        Suspension::Sleep,
        Suspension::Session,
        Suspension::Screens,
        Suspension::Displays,
    ];

    fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

/// What a Mac is to the desk (R91–R93).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MacState {
    /// A destination and a full source.
    Available,
    /// Locked, and the lock (or Locked Use) is its only suspension: its own
    /// pointer may cross the desk as plain motion (R93); it accepts cursor
    /// placement unless Locked Use is in progress (R92, R94).
    PointerOnly,
    /// Asleep, displays asleep, session resigned, no displays, a bound
    /// Remote session or a failed adapter: not a destination and not a
    /// source; nothing is injected and no cursor is placed (R91, R143,
    /// R146).
    Unavailable,
}

/// One Mac's availability (R91–R94, R143, R146).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Availability {
    suspensions: u8,
    locked_use: bool,
    remote_bound: bool,
    failed: bool,
}

impl Availability {
    pub fn suspended(&self, suspension: Suspension) -> bool {
        self.suspensions & suspension.bit() != 0
    }

    /// Sets or clears one suspension. True if the Mac's [`MacState`]
    /// changed: a duplicate notification changes nothing, so it neither
    /// pauses the desk nor loses intent (Flowbar `setSessionSuspended`).
    pub fn set(&mut self, suspension: Suspension, on: bool) -> bool {
        let before = self.state();
        if on {
            self.suspensions |= suspension.bit();
        } else {
            self.suspensions &= !suspension.bit();
        }
        before != self.state()
    }

    /// A Locked Use transaction runs (R94): the Mac is treated as locked
    /// for every purpose although the console reads unlocked.
    pub fn set_locked_use(&mut self, on: bool) -> bool {
        let before = self.state();
        self.locked_use = on;
        before != self.state()
    }

    pub fn locked_use(&self) -> bool {
        self.locked_use
    }

    /// A Muster Remote session is bound on this Mac as a host (R146): it is
    /// not a destination for desk streams.
    pub fn set_remote_bound(&mut self, on: bool) -> bool {
        let before = self.state();
        self.remote_bound = on;
        before != self.state()
    }

    pub fn remote_bound(&self) -> bool {
        self.remote_bound
    }

    /// The adapter failed (R143); cleared when the owner restarts it.
    pub fn set_failed(&mut self, on: bool) -> bool {
        let before = self.state();
        self.failed = on;
        before != self.state()
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    /// R91–R93 (Flowbar `localPointerOnly`: suspensions exactly
    /// `[.lock]`).
    pub fn state(&self) -> MacState {
        if self.failed || self.remote_bound {
            return MacState::Unavailable;
        }
        let lock = Suspension::Lock.bit();
        let effective = self.suspensions | if self.locked_use { lock } else { 0 };
        match effective {
            0 => MacState::Available,
            e if e == lock => MacState::PointerOnly,
            _ => MacState::Unavailable,
        }
    }

    /// Whether this Mac accepts cursor placement (R92): only while the lock
    /// is its only reason to be unavailable, and not during Locked Use,
    /// which refuses warps (R94). The Mac must also have announced that it
    /// accepts placement ([`Member::placement`]).
    pub fn accepts_placement(&self) -> bool {
        self.state() == MacState::PointerOnly && !self.locked_use
    }

    /// The policy gates of R28 item 10 for inbound events on this Mac, from
    /// its availability and its latest console sample; the desk layer fills
    /// in the per-source gates (authentication, membership, the receiver's
    /// desk grant). Secure Event Input is deliberately absent: it never
    /// blocks injection on a target (R134).
    pub fn gates(&self, console: &ConsoleSample) -> Gates {
        Gates {
            console_unlocked: console.usable()
                && !self.suspended(Suspension::Lock)
                && !self.suspended(Suspension::Session)
                && !self.locked_use,
            displays_awake: !self.suspended(Suspension::Sleep)
                && !self.suspended(Suspension::Screens)
                && !self.suspended(Suspension::Displays),
            no_locked_use: !self.locked_use,
            ..Gates::OPEN
        }
    }
}

/// One Mac of the desk as the sharing policy sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Member {
    pub device: DeviceId,
    pub state: MacState,
    /// Its adapter is ready (R143).
    pub ready: bool,
    /// Its PeerLink connection is up.
    pub connected: bool,
    /// It announces that it accepts cursor placement while locked (R92). A
    /// Mac withdraws the announcement while Locked Use runs (R94): it stays
    /// a pointer-only source but is never a cursor target, so no stream
    /// points on it. Build members with [`Member::new`], which applies
    /// that rule.
    pub placement: bool,
}

impl Member {
    /// A Mac as the desk layer sees it: its state from its
    /// [`Availability`], and placement only while it has announced it
    /// (`announces_placement`, the Mac's own setting) and no Locked Use runs
    /// (R92, R94). A change of either changes the member, so an active desk
    /// pauses preserving intent ([`Sharing::availability_changed`]), which
    /// releases a stream already pointing on the Mac when Locked Use starts
    /// (R96) and resumes without it as a cursor target.
    pub fn new(
        device: DeviceId,
        availability: &Availability,
        ready: bool,
        connected: bool,
        announces_placement: bool,
    ) -> Member {
        Member {
            device,
            state: availability.state(),
            ready,
            connected,
            placement: announces_placement && !availability.locked_use(),
        }
    }

    fn usable(&self) -> bool {
        self.ready && self.connected
    }

    /// A destination and a full source.
    pub fn available(&self) -> bool {
        self.usable() && self.state == MacState::Available
    }

    /// A locked source whose plain motion may route (R93).
    pub fn pointer_only(&self) -> bool {
        self.usable() && self.state == MacState::PointerOnly
    }
}

/// Whether the desk can be shared (Flowbar `canStart`): at least one Mac is
/// available, and with the pointer-only Macs there are at least two
/// participants. Two locked Macs therefore have no destination for each
/// other (owner decision 12, Appendix B).
pub fn can_share(members: &[Member]) -> bool {
    let available = members.iter().filter(|m| m.available()).count();
    let pointer = members.iter().filter(|m| m.pointer_only()).count();
    available >= 1 && available + pointer >= 2
}

/// Sets the destinations of `streams` from the members (R91–R93): every
/// device of the topology that is not available is offline (skipped, never
/// injected into); pointer-only Macs route plain motion only; pointer-only
/// Macs that accept placement are cursor targets. A Mac that is not ready
/// or not connected is offline and not a source.
pub fn apply_members(streams: &mut Streams, members: &[Member]) {
    let devices: BTreeSet<DeviceId> = streams.topology().panels.iter().map(|p| p.device).collect();
    let available: BTreeSet<DeviceId> = members
        .iter()
        .filter(|m| m.available())
        .map(|m| m.device)
        .collect();
    streams.offline = devices.difference(&available).copied().collect();
    streams.pointer_sources = members
        .iter()
        .filter(|m| m.pointer_only())
        .map(|m| m.device)
        .collect();
    streams.cursor_targets = members
        .iter()
        .filter(|m| m.pointer_only() && m.placement)
        .map(|m| m.device)
        .collect();
}

/// This Mac's usable display set, re-read every second while the desk is
/// active and on every `DISPLAYS_CHANGED` (R72, R73).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayWatch {
    panels: Option<Vec<Panel>>,
}

impl DisplayWatch {
    /// One display read. Returns the new usable panels when the set changed
    /// (ids or local bounds), the first read included; the caller then sets
    /// [`Suspension::Displays`] when it is empty and pauses an active desk
    /// preserving intent ([`Sharing::displays_changed`]) before any geometry
    /// is used again.
    pub fn observe(&mut self, device: &DeviceId, displays: &[ShimDisplay]) -> Option<&[Panel]> {
        let panels = usable_panels(device, displays);
        let same = self.panels.as_ref().is_some_and(|old| {
            old.len() == panels.len()
                && old
                    .iter()
                    .zip(&panels)
                    .all(|(a, b)| a.id == b.id && a.local == b.local)
        });
        if same {
            return None;
        }
        self.panels = Some(panels);
        self.panels.as_deref()
    }

    /// The panels of the last read; empty before the first.
    pub fn panels(&self) -> &[Panel] {
        self.panels.as_deref().unwrap_or(&[])
    }
}

// ---------------------------------------------------------------------------
// Locked Use (R94)
// ---------------------------------------------------------------------------

/// Locked Use waits at most this long for the engine's acknowledgement of
/// inhibit, then fails closed (R94).
pub const INHIBIT_ACK_TIMEOUT_NS: u64 = 2 * SEC;

/// The engine's answer to an inhibit request (R94).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InhibitAck {
    /// Everything injected was released and `set_inhibit(true)` returned:
    /// Locked Use may proceed.
    Acknowledged,
    /// The adapter is not running: the request is recorded and applied when
    /// it starts. Nothing can be injected meanwhile, so this acknowledges
    /// too.
    Recorded,
    /// The shim refused; no acknowledgement, so Locked Use fails closed.
    Refused(ShimError),
}

impl InhibitAck {
    pub fn acknowledges(self) -> bool {
        !matches!(self, InhibitAck::Refused(_))
    }
}

/// The engine's side of the Locked Use handshake (R94, R64).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Inhibit {
    requested: bool,
    applied: bool,
}

impl Inhibit {
    /// Inhibit is requested, whether applied yet or not.
    pub fn is_set(&self) -> bool {
        self.requested
    }

    /// Requested but not yet applied to a running adapter.
    pub fn pending(&self) -> bool {
        self.requested && !self.applied
    }

    /// Locked Use asks while the adapter is not running (R94): recorded.
    pub fn record(&mut self) -> InhibitAck {
        self.requested = true;
        self.applied = false;
        InhibitAck::Recorded
    }

    /// Locked Use asks while the adapter runs, or the adapter starts with a
    /// recorded request (R94): every stream on this Mac is released in the
    /// target engine (R96 "Locked Use starts", R97), then
    /// `set_inhibit(true)`, which releases whatever the shim still holds and
    /// refuses every post and warp from then on (R64); then the
    /// acknowledgement.
    pub fn apply<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        target: &mut TargetEngine,
    ) -> InhibitAck {
        self.requested = true;
        if self.applied {
            return InhibitAck::Acknowledged;
        }
        target.release_all_streams(shim, ReleaseTrigger::Suspended);
        match shim.set_inhibit(true) {
            Ok(()) => {
                self.applied = true;
                InhibitAck::Acknowledged
            }
            Err(error) => InhibitAck::Refused(error),
        }
    }

    /// The adapter stopped: its handle, and the inhibit set on it, are gone;
    /// a request stays recorded for the next start.
    pub fn adapter_stopped(&mut self) {
        self.applied = false;
    }

    /// Clears inhibit, only after Locked Use reports the console relocked
    /// and the cover released (R94). `shim` is `None` while the adapter is
    /// not running. True when cleared (or nothing was set).
    pub fn clear<S: Shim + ?Sized>(
        &mut self,
        shim: Option<&mut S>,
        relocked: bool,
        cover_released: bool,
    ) -> bool {
        if !self.requested {
            return true;
        }
        if !(relocked && cover_released) {
            return false;
        }
        if self.applied {
            if let Some(shim) = shim {
                if shim.set_inhibit(false).is_err() {
                    return false;
                }
            }
        }
        *self = Inhibit::default();
        true
    }
}

/// What a Locked Use transaction may do while it waits for inhibit (R94).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockedUseWait {
    Waiting,
    /// The engine acknowledged in time: Locked Use may request console
    /// actions.
    Proceed,
    /// No acknowledgement within 2 s (for example the engine thread is
    /// stalled): Locked Use does not unlock and reports why
    /// ([`Report::LockedUseFailedClosed`]).
    FailClosed,
}

/// Locked Use's side of the handshake (R94).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockedUseRequest {
    asked_ns: u64,
    acknowledged: bool,
}

impl LockedUseRequest {
    pub fn new(now_ns: u64) -> LockedUseRequest {
        LockedUseRequest {
            asked_ns: now_ns,
            acknowledged: false,
        }
    }

    /// The engine acknowledged at `now_ns`; an acknowledgement after the
    /// deadline does not count. True if it counted.
    pub fn acknowledge(&mut self, now_ns: u64) -> bool {
        if now_ns.saturating_sub(self.asked_ns) < INHIBIT_ACK_TIMEOUT_NS {
            self.acknowledged = true;
        }
        self.acknowledged
    }

    pub fn poll(&self, now_ns: u64) -> LockedUseWait {
        if self.acknowledged {
            LockedUseWait::Proceed
        } else if now_ns.saturating_sub(self.asked_ns) >= INHIBIT_ACK_TIMEOUT_NS {
            LockedUseWait::FailClosed
        } else {
            LockedUseWait::Waiting
        }
    }
}

// ---------------------------------------------------------------------------
// User activity (R95, R147)
// ---------------------------------------------------------------------------

/// User activity is declared at most this often while injecting (R147).
pub const USER_ACTIVITY_INTERVAL_NS: u64 = SEC;

/// Injected input is user activity on the target (R95, R147): while a
/// stream types or points on a Mac, that Mac must not start its screen
/// saver, sleep its displays or auto-lock. When D25 shows that injected
/// input does not reset the HID idle time (for example with a private
/// source state, OPEN-2), the engine declares user activity
/// (`IOPMAssertionDeclareUserActivity` with `kIOPMUserActiveLocal`) at most
/// once per second while it injects. Nothing here hides injected input from
/// the local-input guards (R95).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UserActivity {
    declare: bool,
    last_declared: Option<u64>,
    last_injected: Option<u64>,
    declarations: u64,
}

impl UserActivity {
    /// `declare`: the injection source state does not reset idle time by
    /// itself (D25).
    pub fn new(declare: bool) -> UserActivity {
        UserActivity {
            declare,
            ..UserActivity::default()
        }
    }

    /// Something was injected at `now_ns`. True when the caller must declare
    /// user activity now.
    pub fn injected(&mut self, now_ns: u64) -> bool {
        self.last_injected = Some(now_ns);
        if !self.declare
            || self
                .last_declared
                .is_some_and(|t| now_ns.saturating_sub(t) < USER_ACTIVITY_INTERVAL_NS)
        {
            return false;
        }
        self.last_declared = Some(now_ns);
        bump(&mut self.declarations);
        true
    }

    pub fn declarations(&self) -> u64 {
        self.declarations
    }

    /// How long nobody has used this Mac: the minimum of its own idle time
    /// (`muster_input_idle_seconds`, which counts its own input even while
    /// it is sent elsewhere, and input posted to it) and the time since the
    /// last injected desk event (R147; Flowbar `min(idleSeconds, time -
    /// lastDeskInput)`). Any policy that asks whether a person is at a Mac
    /// uses this, such as [`LockTogether`].
    pub fn person_idle_ns(&self, idle_seconds: f64, now_ns: u64) -> u64 {
        let own = if idle_seconds.is_finite() && idle_seconds > 0.0 {
            // `as` saturates for values beyond u64.
            (idle_seconds * SEC as f64) as u64
        } else {
            0
        };
        match self.last_injected {
            Some(t) => own.min(now_ns.saturating_sub(t)),
            None => own,
        }
    }
}

// ---------------------------------------------------------------------------
// Locking together (ported from Flowbar's MIT `DeskLockPolicy`)
// ---------------------------------------------------------------------------

/// Below the shortest screen saver and display sleep delays macOS offers,
/// which are one minute (Flowbar `DeskLockPolicy.idleLimit`).
pub const LOCK_IDLE_LIMIT_NS: u64 = 30 * SEC;
/// How close to sleep or wake a lock is taken to be part of it
/// (`powerWindow`).
pub const LOCK_POWER_WINDOW_NS: u64 = 5 * SEC;
/// How long a lock the desk asked for may take to be reported
/// (`requestWindow`).
pub const LOCK_REQUEST_WINDOW_NS: u64 = 10 * SEC;
/// How long a lock waits before it locks the other Macs, so that a sleep
/// that follows it can still keep it on this Mac (Flowbar
/// `lockShareDelay`).
pub const LOCK_SHARE_DELAY_NS: u64 = SEC;

/// Which locks of this Mac lock the other Macs on the desk (Flowbar
/// `DeskLockPolicy`, ported): only a lock the person at the desk asked for,
/// from the Apple menu, Control–Command–Q, a hot corner or the lock key.
/// macOS also locks a Mac by itself, after it has had no input for a while,
/// when its display sleeps, or when it sleeps. Such a lock says nothing
/// about the Macs still in use, so it stays on that Mac. So does a lock the
/// desk asked for, which would otherwise echo back. Times are nanoseconds
/// of one Mac's monotonic clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeskLockPolicy {
    requested: Option<u64>,
    power: Option<u64>,
}

impl DeskLockPolicy {
    /// The desk asked this Mac to lock.
    pub fn desk_requested(&mut self, now_ns: u64) {
        self.requested = Some(now_ns);
    }

    /// This Mac is about to sleep, or has woken.
    pub fn power_changed(&mut self, now_ns: u64) {
        self.power = Some(now_ns);
    }

    pub fn unlocked(&mut self) {
        self.requested = None;
    }

    /// Whether a lock at `lock_at_ns`, `idle_ns` after the last input,
    /// locks the other Macs. It answers once for each lock the desk asked
    /// for.
    pub fn shares(&mut self, lock_at_ns: u64, idle_ns: u64, sleeping: bool) -> bool {
        let requested = self.requested.take();
        if requested.is_some_and(|r| lock_at_ns.saturating_sub(r) < LOCK_REQUEST_WINDOW_NS) {
            return false;
        }
        if sleeping {
            return false;
        }
        if self
            .power
            .is_some_and(|p| lock_at_ns.abs_diff(p) < LOCK_POWER_WINDOW_NS)
        {
            return false;
        }
        idle_ns < LOCK_IDLE_LIMIT_NS
    }
}

/// One entry of the lock history (Flowbar's `locks` diagnostics).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockEvent {
    /// This Mac locked; `shared`: it locked the other Macs.
    Locked { shared: bool },
    /// Another Mac's lock asked this Mac to lock, and it did.
    LockedBy(DeviceId),
    /// Another Mac's lock asked, and this Mac was already locked.
    AlreadyLocked(DeviceId),
    /// Another Mac's lock asked, and locking failed.
    Failed(DeviceId),
}

/// At most this many lock events are kept (R100: 16, as in Flowbar).
pub const LOCK_HISTORY: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PendingLock {
    at_ns: u64,
    idle_ns: u64,
}

/// Locking the desk together (Flowbar `screenDidLock`, `shareLock`,
/// `lockDesk`, `lockForDesk`) without a coordinator: a person's lock on
/// one Mac asks every other connected Mac directly, and each receiver
/// decides with its own [`DeskLockPolicy`]. A Mac already locked stays as
/// it is; otherwise it records the desk's request and locks, so its own
/// lock does not echo back. The setting is desk-wide and off by default;
/// every Mac checks its own copy, so a receiver never locks while the
/// setting is off.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LockTogether {
    policy: DeskLockPolicy,
    pending: Option<PendingLock>,
    history: VecDeque<LockEvent>,
}

impl LockTogether {
    pub fn policy(&self) -> &DeskLockPolicy {
        &self.policy
    }

    pub fn history(&self) -> impl Iterator<Item = &LockEvent> {
        self.history.iter()
    }

    fn remember(&mut self, event: LockEvent) {
        if self.history.len() == LOCK_HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(event);
    }

    /// This Mac's screen locked at `now_ns`, `idle_ns` after a person last
    /// used it ([`UserActivity::person_idle_ns`]). The decision waits
    /// [`LOCK_SHARE_DELAY_NS`], so a sleep that follows can keep it here.
    pub fn screen_did_lock(&mut self, now_ns: u64, idle_ns: u64) {
        self.pending = Some(PendingLock {
            at_ns: now_ns,
            idle_ns,
        });
    }

    pub fn screen_did_unlock(&mut self) {
        self.policy.unlocked();
    }

    /// This Mac is about to sleep, or has woken.
    pub fn power_changed(&mut self, now_ns: u64) {
        self.policy.power_changed(now_ns);
    }

    /// After the delay: `Some(true)` when this lock must lock every other
    /// connected Mac (the policy shares it, locking together is on, and
    /// this Mac is connected), `Some(false)` when it stays here, `None`
    /// while nothing is decided.
    pub fn poll(
        &mut self,
        now_ns: u64,
        sleeping: bool,
        locks_together: bool,
        connected: bool,
    ) -> Option<bool> {
        let pending = self.pending?;
        if now_ns.saturating_sub(pending.at_ns) < LOCK_SHARE_DELAY_NS {
            return None;
        }
        self.pending = None;
        let shares = self.policy.shares(pending.at_ns, pending.idle_ns, sleeping);
        let spread = shares && locks_together && connected;
        self.remember(LockEvent::Locked { shared: spread });
        Some(spread)
    }

    /// Another Mac's lock asks this Mac to lock. True when the caller must
    /// lock this Mac now; a failure to lock is then reported with
    /// [`LockTogether::lock_failed`].
    pub fn lock_requested(
        &mut self,
        now_ns: u64,
        by: DeviceId,
        already_locked: bool,
        locks_together: bool,
    ) -> bool {
        if !locks_together {
            return false;
        }
        if already_locked {
            self.remember(LockEvent::AlreadyLocked(by));
            return false;
        }
        self.policy.desk_requested(now_ns);
        self.remember(LockEvent::LockedBy(by));
        true
    }

    pub fn lock_failed(&mut self, by: DeviceId) {
        self.policy.unlocked();
        self.remember(LockEvent::Failed(by));
    }
}

// ---------------------------------------------------------------------------
// Crash recovery (R144)
// ---------------------------------------------------------------------------

/// The modifiers and buttons the target engine injected down and has not
/// released (R144). Non-modifier keys are not recorded: injected key downs
/// do not repeat (R119), so a lost letter up has no lasting effect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CrashRecord {
    pub modifiers: Modifiers,
    pub buttons: u32,
}

const CRASH_MAGIC: &[u8; 4] = b"MDR1";
const CRASH_LEN: usize = 10;

impl CrashRecord {
    pub const EMPTY: CrashRecord = CrashRecord {
        modifiers: Modifiers::EMPTY,
        buttons: 0,
    };

    /// What the target engine holds now.
    pub fn of(target: &TargetEngine) -> CrashRecord {
        let (modifiers, buttons) = target.injected_modifiers_and_buttons();
        CrashRecord { modifiers, buttons }
    }

    /// Every modifier side and button: what an unreadable record must be
    /// assumed to hold. Recovery only repairs what the system still
    /// reports down and not physically down, so checking everything is
    /// safe.
    pub fn all() -> CrashRecord {
        CrashRecord {
            modifiers: Modifier::ALL
                .iter()
                .fold(Modifiers::EMPTY, |mods, m| mods.with(*m)),
            buttons: u32::MAX,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.modifiers.is_empty() && self.buttons == 0
    }

    /// The file's content: empty for an empty record, otherwise `MDR1`,
    /// the modifier bits (u16, little endian) and the button bits (u32,
    /// little endian).
    pub fn encode(&self) -> Vec<u8> {
        if self.is_empty() {
            return Vec::new();
        }
        let mut bytes = Vec::with_capacity(CRASH_LEN);
        bytes.extend_from_slice(CRASH_MAGIC);
        bytes.extend_from_slice(&self.modifiers.bits().to_le_bytes());
        bytes.extend_from_slice(&self.buttons.to_le_bytes());
        bytes
    }

    /// Decodes a file's content; `None` when it is not a record (then
    /// [`recover`] checks every modifier and button).
    pub fn decode(bytes: &[u8]) -> Option<CrashRecord> {
        if bytes.is_empty() {
            return Some(CrashRecord::EMPTY);
        }
        if bytes.len() != CRASH_LEN || &bytes[..4] != CRASH_MAGIC {
            return None;
        }
        let modifiers = Modifiers::from_bits(u16::from_le_bytes([bytes[4], bytes[5]]))?;
        let buttons = u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]);
        Some(CrashRecord { modifiers, buttons })
    }
}

/// Keeps the crash-recovery file in step with the target engine (R144): the
/// file is rewritten (no fsync) only when the set of injected modifiers and
/// buttons changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrashJournal {
    written: CrashRecord,
}

impl CrashJournal {
    /// The target engine's current set ([`CrashRecord::of`]). Returns the
    /// file's new content when it changed.
    pub fn observe(&mut self, current: CrashRecord) -> Option<Vec<u8>> {
        if current == self.written {
            return None;
        }
        self.written = current;
        Some(current.encode())
    }

    /// The file was emptied after recovery.
    pub fn reset(&mut self) {
        self.written = CrashRecord::EMPTY;
    }
}

/// What [`recover`] repaired.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Recovery {
    pub keys: u32,
    pub buttons: u32,
    pub errors: u32,
}

/// Crash recovery on the next adapter start, before arming (R144): every
/// recorded modifier and button that `key_state` / `button_state` still
/// reports down and not physically down gets one `post_repair_up` (R65). A
/// key the person was already holding may get one extra up; that is
/// harmless. `record` is the decoded file, `None` when it was unreadable.
/// The caller empties the file afterwards.
pub fn recover<S: Shim + ?Sized>(shim: &mut S, record: Option<CrashRecord>) -> Recovery {
    let record = record.unwrap_or_else(CrashRecord::all);
    let mut recovery = Recovery::default();
    if record.is_empty() {
        return recovery;
    }
    let caps = shim.caps_lock().unwrap_or(false);
    let flags = macos::injected_flags(Modifiers::EMPTY, caps, None);
    for modifier in record.modifiers.iter() {
        let Some(vk) = macos::reverse(modifier.key_code()) else {
            continue;
        };
        if let Ok(state) = shim.key_state(vk) {
            if state.down && !state.physically_down {
                match shim.post_repair_up(RepairKind::Key, vk, None, flags) {
                    Ok(_) => recovery.keys += 1,
                    Err(_) => recovery.errors += 1,
                }
            }
        }
    }
    for number in 0..=Button::MAX_NUMBER {
        if record.buttons & 1u32 << number == 0 {
            continue;
        }
        let Some(button) = Button::from_number(number) else {
            continue;
        };
        if let Ok(state) = shim.button_state(button) {
            if state.down && !state.physically_down {
                match shim.post_repair_up(RepairKind::Button, u16::from(number), None, flags) {
                    Ok(_) => recovery.buttons += 1,
                    Err(_) => recovery.errors += 1,
                }
            }
        }
    }
    recovery
}

// ---------------------------------------------------------------------------
// Muster Remote (R146, owner decision 10)
// ---------------------------------------------------------------------------

/// Why the desk layer revokes a stream on a Mac. The Revoke message itself
/// is specified outside the input specification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RevokeReason {
    /// A Muster Remote session replaced the desk visitor (R146, owner
    /// decision 10).
    RemoteControlled,
}

/// A Muster Remote host offer with REPLACE arrives on this Mac (R146, owner
/// decision 10): Remote may replace a desk visitor. The visitor's stream is
/// released first (`release_all` for that stream, R96, R97) and ended in
/// arbitration; the caller then sends the desk layer's Revoke with
/// [`RevokeReason::RemoteControlled`] to the returned visitor, marks this
/// Mac Remote-bound ([`Availability::set_remote_bound`]), and only then lets
/// the Remote engine bind. While bound, this Mac is not a destination: a
/// desk visitor never replaces Remote, and a stream that reaches its edge
/// does not enter.
pub fn replace_desk_visitor<S: Shim + ?Sized>(
    shim: &mut S,
    target: &mut TargetEngine,
    streams: &mut Streams,
    me: &DeviceId,
) -> Option<DeviceId> {
    let visitor = streams.incoming(me)?;
    target.release_stream(shim, &visitor, ReleaseTrigger::RemoteControlled);
    streams.end(&visitor);
    Some(visitor)
}

/// Whether Muster.app's Remote viewer on this Mac may start keyboard
/// capture (R146): never while this Mac sends or points. While the viewer
/// captures, this Mac's edges are solid
/// ([`SourceEngine::set_remote_viewer_capture`]).
pub fn viewer_may_capture(mode: Mode) -> bool {
    !mode.sends()
}

// ---------------------------------------------------------------------------
// Secure Event Input (R133, R134)
// ---------------------------------------------------------------------------

/// Secure Event Input at the source (R133): polled at least every 200 ms
/// with the heartbeat ([`Due::secure_input`]). While it is on, this Mac's
/// edges are a solid wall and the pointer stays home (owner decision 9,
/// Appendix B); turning it on while sending returns the cursor home and
/// releases the stream on its target. The menu bar panel shows
/// [`Report::SecureInputOn`] while [`SecureInputWatch::is_on`]. At a target,
/// Secure Input does not block injection (R134).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SecureInputWatch {
    on: bool,
    read_errors: u64,
}

impl SecureInputWatch {
    pub fn is_on(&self) -> bool {
        self.on
    }

    pub fn read_errors(&self) -> u64 {
        self.read_errors
    }

    /// Reads `secure_input` and hands the state to the source engine
    /// whenever it differs from what that engine was last told
    /// ([`SourceEngine::secure_input`]), not only when the reading changes:
    /// a re-created engine (an adapter restart or relaunch) starts with
    /// Secure Input off and must learn that it is still on (R133). Every
    /// owner that creates a [`SourceEngine`] therefore polls once before it
    /// arms that engine, as `SimDesk` does when its adapter starts. Returns
    /// the current state; a failed read keeps the previous one.
    pub fn poll<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        source: &mut SourceEngine,
        streams: &mut Streams,
        now_ns: u64,
        out: &mut Vec<Outgoing>,
    ) -> bool {
        match shim.secure_input() {
            Ok(on) => self.on = on,
            Err(_) => bump(&mut self.read_errors),
        }
        if self.on != source.secure_input() {
            source.set_secure_input(shim, streams, self.on, now_ns, out);
        }
        self.on
    }
}

#[cfg(test)]
mod tests;
