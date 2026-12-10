// Portions of this file are ported from Flowbar `Sources/Flowbar/Universal/
// DeskStreams.swift`, `DeskTopology.swift` (`DeskSession`, `DeskInput`),
// `DeskInputBridge.swift` (`DeskInputMode`), `UniversalController.swift`
// (`updateFocus`, `route`) and `Tests/FlowbarTests/UniversalControlTests.swift`,
// MIT License, Copyright (c) 2026 Sheng. The full MIT notice is in
// docs/third-party/flowbar-MIT.txt (docs/DESK_INPUT_SPEC.md R4).

//! Routing of desk streams (docs/DESK_INPUT_SPEC.md R8 items 1–3, R106–R117,
//! R145, R149–R151) and the source engine that drives this Mac's shim.
//!
//! - [`Streams`] is the arbitration state of the whole desk, ported from
//!   Flowbar's `DeskStreams` and `DeskSession`: each source Mac's stream
//!   has its own position; a destination is exclusive; a Mac's own input
//!   takes it back; a stream that stays on its own Mac yields after 1.5 s
//!   idle with nothing held; and only some inputs may claim (R8 item 3).
//!   The desk layer seats another Mac's stream that it admitted onto this
//!   Mac, so the same rules apply to it ([`Streams::seat`],
//!   [`Streams::last_input`], R149–R151).
//! - [`Mode`] and [`Focus`] are what each Mac is told to be (R8 item 1).
//! - [`SourceEngine`] consumes this Mac's shim records, routes them through
//!   [`Streams`], issues the shim commands in the orders the specification
//!   requires (crossing R112, return R113, parking R114/R115, native warp
//!   correction R108, sending while receiving R145), and emits the desk
//!   events for each target ([`Outgoing`]).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use muster_core::DeviceId;

use crate::event::{
    Button, Delta, DeskBody, DeskEvent, DeskPoint, Epoch, KeyCode, KeyboardType, LayoutClass,
    LocalPoint, Locks, Modifier, Modifiers, MomentumPhase, ScrollPhase, SourceTime,
};
use crate::geometry::{Position, Rect, Topology};
use crate::held::{Forwarded, HeldInput, HeldSet, PhysicalHeld, ReleaseTrigger};
use crate::keymap::macos::{self, FlagsChange};
use crate::scroll::{ScrollBinder, ScrollRoute};
use crate::shim::{Shim, TapMode};
use crate::validate::{
    Checked, Disposition, MAX_COORDINATE, MAX_DELTA, Notice, RecordValidator, ShimRecord,
};

/// A stream that stays on its own Mac yields that Mac to another stream
/// only after this long without input (Flowbar `DeskStreams`, R8 item 3).
pub const IDLE_YIELD_NS: u64 = 1_500_000_000;
/// Native motion whose routed point differs from macOS's by more than this
/// is corrected with a warp (R108).
pub const WARP_TOLERANCE: f64 = 0.01;
/// The park point is this far inside the crossed edge (R114).
pub const PARK_INSET: f64 = 2.0;
/// The park point is at least this far from a display corner (R114).
pub const PARK_CORNER_CLEARANCE: f64 = 16.0;
/// A parked motion record farther than this from the park point counts
/// against dissociation (R70).
pub const ASSOCIATION_DISTANCE: f64 = 2.0;
/// Consecutive far records that prove dissociation ineffective (R70).
pub const ASSOCIATION_STRIKES: u32 = 3;
/// The parking fallback re-warps at most this often (R115).
pub const REWARP_INTERVAL_NS: u64 = 8_000_000;
/// Interruptions within [`INTERRUPTION_WINDOW_NS`] that stop sharing (R87;
/// Flowbar `interruptionLimit`).
pub const INTERRUPTION_LIMIT: usize = 3;
/// R87; Flowbar `interruptionWindow`, 60 s.
pub const INTERRUPTION_WINDOW_NS: u64 = 60_000_000_000;
/// The generation of an input the engine cannot attribute to a current
/// stream generation; no session ever reaches it, so it never claims.
pub const STALE_GENERATION: u64 = u64::MAX;

// ---------------------------------------------------------------------------
// Modes (R8 item 1)
// ---------------------------------------------------------------------------

/// What a Mac is told to be (R8 item 1; Flowbar `DeskInputMode` plus
/// Disarmed).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    /// The desk is not active on this Mac.
    Disarmed,
    /// This Mac's stream is on its own displays.
    Native,
    /// This Mac's stream is on another Mac.
    Sending,
    /// This Mac's stream is on a locked Mac that accepts cursor placement
    /// only (R92).
    Pointing,
    /// Another Mac's stream is on this Mac and this Mac sends nothing.
    Receiving,
    /// Armed, with no stream on or from this Mac.
    Idle,
}

impl Mode {
    /// The shim mode for this Mac's own hardware input: suppressed while
    /// its stream is elsewhere, passed otherwise.
    pub fn tap_mode(self) -> TapMode {
        if self.sends() {
            TapMode::Suppress
        } else {
            TapMode::Pass
        }
    }

    /// Whether this Mac's stream is on another Mac.
    pub fn sends(self) -> bool {
        matches!(self, Mode::Sending | Mode::Pointing)
    }
}

/// What one Mac is told (Flowbar `focus(show:mode:generation:)`, computed
/// as in `UniversalController.updateFocus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Focus {
    pub mode: Mode,
    /// Another Mac's stream is on this Mac: its cursor must be shown, even
    /// while this Mac sends (R145).
    pub show: bool,
    /// This Mac's stream generation.
    pub generation: u64,
    /// The device this Mac's stream is on.
    pub outgoing: Option<DeviceId>,
    /// Another Mac whose stream is on this Mac.
    pub incoming: Option<DeviceId>,
}

// ---------------------------------------------------------------------------
// Route inputs (Flowbar `DeskInput`, R8 item 3)
// ---------------------------------------------------------------------------

/// The part of an input arbitration looks at (Flowbar `DeskInput`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InputKind {
    /// Pointer motion (CG types 5, 6, 7, 27). `native`: the shim passed it
    /// to macOS directly, so its position already carries macOS
    /// acceleration (Flowbar `localNative`). `plain`: mouse moved (type
    /// 5), not a drag.
    Motion {
        delta: Delta,
        native: bool,
        plain: bool,
    },
    ButtonDown,
    ButtonUp,
    Scroll,
    KeyDown {
        repeat: bool,
    },
    KeyUp,
    /// A modifier or Caps Lock change.
    FlagsChanged,
}

/// One input of a source's stream, as arbitration sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteInput {
    /// Strictly increasing per source.
    pub sequence: u64,
    /// The stream generation the source knew when the input was captured;
    /// a stale one never claims.
    pub generation: u64,
    /// The input's location in the source's local coordinates.
    pub at: LocalPoint,
    pub kind: InputKind,
    /// A key or button going down (`true`) or up, for held tracking
    /// (Flowbar `heldCode`/`heldDown`).
    pub held: Option<(HeldInput, bool)>,
}

impl RouteInput {
    pub fn is_motion(&self) -> bool {
        matches!(self.kind, InputKind::Motion { .. })
    }

    /// Only a motion with a nonzero delta, a button down, a scroll or a
    /// non-repeat key down may claim a Mac or start a stream; ups, repeats,
    /// flags-changed events and zero-delta motion never do (R8 item 3;
    /// Flowbar `DeskInput.canClaim`).
    pub fn can_claim(&self) -> bool {
        match self.kind {
            InputKind::Motion { delta, .. } => !delta.is_zero(),
            InputKind::ButtonDown | InputKind::Scroll => true,
            InputKind::KeyDown { repeat } => !repeat,
            InputKind::ButtonUp | InputKind::KeyUp | InputKind::FlagsChanged => false,
        }
    }

    /// Finite, |x|, |y| ≤ 1,000,000 and |dx|, |dy| ≤ 100,000 (Flowbar
    /// `DeskInput.valid`; R28 item 3).
    pub fn is_valid(&self) -> bool {
        let point = [self.at.x, self.at.y]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE);
        let delta = match self.kind {
            InputKind::Motion { delta, .. } => [delta.dx, delta.dy]
                .iter()
                .all(|v| v.is_finite() && v.abs() <= MAX_DELTA),
            _ => true,
        };
        point && delta
    }
}

// ---------------------------------------------------------------------------
// One stream's session (Flowbar `DeskSession`)
// ---------------------------------------------------------------------------

/// The result of [`Session::route`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SessionRoute {
    pub position: Position,
    /// The device the stream left, whose held input must be released.
    pub reset_device: Option<DeviceId>,
    pub generation: u64,
    /// Where the stream was before a motion (None when the input claimed).
    pub from: Option<Position>,
    /// The movement traversal applied: the event delta, or for native
    /// motion the accelerated position change plus the outward edge delta.
    pub delta: Delta,
}

/// One stream's routing state (Flowbar `DeskSession`). The owner comes from
/// the authenticated connection, never from an input payload; releases
/// from an old owner cannot reclaim the desk.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    owner: Option<DeviceId>,
    position: Option<Position>,
    generation: u64,
    sequences: BTreeMap<DeviceId, u64>,
}

impl Session {
    pub fn new() -> Session {
        Session::default()
    }

    pub fn owner(&self) -> Option<&DeviceId> {
        self.owner.as_ref()
    }

    pub fn position(&self) -> Option<Position> {
        self.position
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Ends the stream: no owner, no position, a new generation (inputs
    /// stamped with the old one can no longer claim).
    pub fn reset(&mut self) {
        self.owner = None;
        self.position = None;
        self.sequences.clear();
        self.generation += 1;
    }

    /// Whether `input` would start a stream for `source`, which has none
    /// (Flowbar `DeskSession.claims`).
    pub fn claims(&self, topology: &Topology, source: &DeviceId, input: &RouteInput) -> bool {
        self.owner.as_ref() != Some(source)
            && input.is_valid()
            && input.can_claim()
            && input.generation == self.generation
            && input.sequence > self.sequences.get(source).copied().unwrap_or(0)
            && topology.panels.iter().any(|p| p.device == *source)
    }

    /// Routes one input (Flowbar `DeskSession.route`). A claim starts the
    /// stream at the input's point on the source's own displays. Motion of
    /// an owned stream traverses the desk (R109); native motion follows the
    /// absolute position macOS already accelerated and adds the outward raw
    /// delta at a display edge, so a cursor macOS clamped at its last
    /// display can still reach an adjacent desk panel (R108). A blocked
    /// outer edge keeps the native position, so it never causes repeated
    /// corrective warps. `blocked` devices are solid; `offline` devices on
    /// the same scan line are skipped.
    pub fn route(
        &mut self,
        topology: &Topology,
        source: &DeviceId,
        input: &RouteInput,
        blocked: &BTreeSet<DeviceId>,
        offline: &BTreeSet<DeviceId>,
    ) -> Option<SessionRoute> {
        if !input.is_valid() || input.sequence <= self.sequences.get(source).copied().unwrap_or(0) {
            return None;
        }
        let home = topology.panels.iter().position(|p| p.device == *source)?;
        self.sequences.insert(*source, input.sequence);
        let mut reset_device = None;
        let mut from = None;
        let mut delta = Delta::ZERO;
        let at = input.at;
        if self.owner.as_ref() != Some(source) {
            if !input.can_claim() || input.generation != self.generation {
                return None;
            }
            reset_device = self
                .position
                .and_then(|p| topology.panels.get(p.panel))
                .map(|p| p.device);
            self.generation += 1;
            self.owner = Some(*source);
            let index = topology
                .panels
                .iter()
                .position(|p| p.device == *source && p.local.contains(at.x, at.y))
                .unwrap_or(home);
            let panel = &topology.panels[index];
            let (x, y) = panel.local.clamp(at.x, at.y);
            self.position = Some(Position {
                panel: index,
                point: panel.desk_point(LocalPoint { x, y }),
            });
        } else if let (
            InputKind::Motion {
                delta: raw, native, ..
            },
            Some(p),
        ) = (input.kind, self.position)
        {
            let panel = topology.panels.get(p.panel)?;
            let native = native && panel.device == *source;
            let (mut dx, mut dy) = (raw.dx, raw.dy);
            if native {
                let previous = panel.local_point(p.point);
                dx = at.x - previous.x;
                dy = at.y - previous.y;
                let r = panel.local;
                if r.contains(at.x, at.y) {
                    // macOS clamps at the desktop edge. An outward raw delta
                    // still needs to cross an adjacent shared-desk panel.
                    if at.x >= r.max_x() - 1.0 && raw.dx > 0.0 {
                        dx += raw.dx.max(1.0);
                    }
                    if at.x <= r.x && raw.dx < 0.0 {
                        dx += raw.dx.min(-1.0);
                    }
                    if at.y >= r.max_y() - 1.0 && raw.dy > 0.0 {
                        dy += raw.dy.max(1.0);
                    }
                    if at.y <= r.y && raw.dy < 0.0 {
                        dy += raw.dy.min(-1.0);
                    }
                }
            }
            delta = Delta { dx, dy };
            let mut next = topology.moved_avoiding(p, delta, offline, blocked);
            if native && next.panel == p.panel && panel.local.contains(at.x, at.y) {
                // A blocked outer edge must not cause a repeated corrective
                // warp.
                next.point = panel.desk_point(at);
            }
            if topology.panels[next.panel].device != panel.device {
                // End held keys and buttons on the previous device.
                reset_device = Some(panel.device);
            }
            from = Some(p);
            self.position = Some(next);
        }
        let position = self.position?;
        Some(SessionRoute {
            position,
            reset_device,
            generation: self.generation,
            from,
            delta,
        })
    }
}

// ---------------------------------------------------------------------------
// Arbitration of every stream (Flowbar `DeskStreams`)
// ---------------------------------------------------------------------------

/// The result of [`Streams::route`].
#[derive(Clone, Debug, PartialEq)]
pub struct Route {
    pub position: Position,
    pub generation: u64,
    /// Devices whose held input of some stream must be released: the
    /// device this stream left, and the devices of streams this input ended.
    pub reset_devices: BTreeSet<DeviceId>,
    /// Other sources whose streams this input ended, with the device each
    /// was on.
    pub ended: Vec<(DeviceId, DeviceId)>,
    /// Where the stream was before a motion.
    pub from: Option<Position>,
    /// The movement traversal applied ([`SessionRoute::delta`]).
    pub delta: Delta,
    /// This input started the stream.
    pub claimed: bool,
}

/// The arbitration state of the desk (R8 item 3; Flowbar `DeskStreams`).
/// Each physical source keeps its own cursor. A Mac has one native cursor
/// and one keyboard focus, so an active destination is exclusive, not
/// last-event-wins: any other Mac's stream reserves its destination until
/// it leaves, and a stream on its own Mac yields only after 1.5 s idle
/// with nothing held.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Streams {
    topology: Topology,
    /// Macs that are not destinations (R91); contiguous ones on a scan line
    /// are skipped.
    pub offline: BTreeSet<DeviceId>,
    /// Locked sources whose plain motion alone may route (R93).
    pub pointer_sources: BTreeSet<DeviceId>,
    /// Locked Macs that accept cursor placement (R92): reachable although
    /// offline, and a stream on them is in [`Mode::Pointing`].
    pub cursor_targets: BTreeSet<DeviceId>,
    sessions: BTreeMap<DeviceId, Session>,
    activity: BTreeMap<DeviceId, u64>,
    held: BTreeMap<DeviceId, HeldSet>,
    owner: Option<DeviceId>,
    /// Sources whose stream [`Streams::seat`] placed, with the device it is
    /// seated on, until their own input is routed here, they are recalled
    /// or their stream ends. This arbitration does not see such a stream
    /// move, so its point stays the seat's and the seat lasts as long as
    /// its device keeps a panel, not as long as that panel (R150 item 5).
    seats: BTreeMap<DeviceId, DeviceId>,
}

impl Streams {
    pub fn new(topology: Topology) -> Streams {
        Streams {
            topology,
            ..Streams::default()
        }
    }

    pub fn topology(&self) -> &Topology {
        &self.topology
    }

    /// Replaces the desk layout. Streams keep their panel by id; a stream
    /// whose panel is gone ends, except a seated stream (R150 item 5): its
    /// point is the seat's, not where its source has since moved it, so
    /// while its device keeps a panel it is placed there as a seat places
    /// it (R149 item 2) and goes on with its generation, held set and
    /// activity; it ends only when no panel of its device remains.
    pub fn set_topology(&mut self, topology: Topology) {
        let old = std::mem::replace(&mut self.topology, topology);
        let sources: Vec<DeviceId> = self.sessions.keys().copied().collect();
        for source in sources {
            let Some(p) = self.sessions[&source].position else {
                continue;
            };
            let was = old.panels.get(p.panel);
            let position = match was.and_then(|panel| self.topology.index_of(&panel.id)) {
                Some(panel) => Some(Position {
                    panel,
                    point: p.point,
                }),
                // R150 item 5: the seated panel is gone, not its device.
                None => was
                    .filter(|panel| self.seats.get(&source) == Some(&panel.device))
                    .and_then(|panel| self.seat_position(&panel.device, p.point)),
            };
            match position {
                Some(position) => {
                    if let Some(session) = self.sessions.get_mut(&source) {
                        session.position = Some(position);
                    }
                }
                None => self.end_session(&source),
            }
        }
    }

    /// Forgets every stream (the desk paused or re-armed).
    pub fn reset(&mut self) {
        self.sessions.clear();
        self.activity.clear();
        self.held.clear();
        self.owner = None;
        self.seats.clear();
    }

    pub fn session(&self, source: &DeviceId) -> Option<&Session> {
        self.sessions.get(source)
    }

    pub fn position(&self, source: &DeviceId) -> Option<Position> {
        self.sessions.get(source).and_then(|s| s.position)
    }

    /// The device a position is on.
    pub fn device_at(&self, position: Position) -> Option<DeviceId> {
        self.topology.panels.get(position.panel).map(|p| p.device)
    }

    /// The device `source`'s stream is on.
    pub fn target(&self, source: &DeviceId) -> Option<DeviceId> {
        self.position(source).and_then(|p| self.device_at(p))
    }

    /// Every stream's device, by source (Flowbar `targets`).
    pub fn targets(&self) -> BTreeMap<DeviceId, DeviceId> {
        self.sessions
            .iter()
            .filter_map(|(source, s)| {
                let device = self.device_at(s.position?)?;
                Some((*source, device))
            })
            .collect()
    }

    pub fn generation(&self, source: &DeviceId) -> u64 {
        self.sessions.get(source).map_or(0, |s| s.generation)
    }

    /// The source of the latest routed input (Flowbar `owner`).
    pub fn owner(&self) -> Option<&DeviceId> {
        self.owner.as_ref()
    }

    /// The keys and buttons `source` holds, as arbitration knows them.
    pub fn held(&self, source: &DeviceId) -> HeldSet {
        self.held.get(source).copied().unwrap_or_default()
    }

    /// Another Mac whose stream is on `device`.
    pub fn incoming(&self, device: &DeviceId) -> Option<DeviceId> {
        self.targets()
            .into_iter()
            .find(|(source, target)| target == device && source != device)
            .map(|(source, _)| source)
    }

    /// The source whose stream is on `device`, this Mac's own included:
    /// destinations are exclusive, so there is at most one.
    pub fn seated(&self, device: &DeviceId) -> Option<DeviceId> {
        self.targets()
            .into_iter()
            .find(|(_, target)| target == device)
            .map(|(source, _)| source)
    }

    /// What `device` is told (R8 item 1; Flowbar `updateFocus`).
    pub fn focus(&self, device: &DeviceId) -> Focus {
        let targets = self.targets();
        let outgoing = targets.get(device).copied();
        let incoming = self.incoming(device);
        let mode = match outgoing {
            Some(t) if t != *device && self.cursor_targets.contains(&t) => Mode::Pointing,
            Some(t) if t != *device => Mode::Sending,
            _ if incoming.is_some() => Mode::Receiving,
            Some(_) => Mode::Native,
            None => Mode::Idle,
        };
        Focus {
            mode,
            show: incoming.is_some(),
            generation: self.generation(device),
            outgoing,
            incoming,
        }
    }

    /// Ends `source`'s stream (its session resets, its held set and
    /// activity are forgotten). Returns the device it was on.
    pub fn end(&mut self, source: &DeviceId) -> Option<DeviceId> {
        let device = self.target(source);
        self.end_session(source);
        device
    }

    fn end_session(&mut self, source: &DeviceId) {
        if let Some(session) = self.sessions.get_mut(source) {
            session.reset();
        }
        self.held.insert(*source, HeldSet::EMPTY);
        self.activity.remove(source);
        self.seats.remove(source);
    }

    /// Whether `other`'s stream, which is on `device`, keeps `device` from
    /// every other stream (R8 item 3; Flowbar `DeskStreams`): any other
    /// Mac's stream reserves its destination until it leaves; a Mac's own
    /// stream yields only after [`IDLE_YIELD_NS`] without input, with
    /// nothing held. [`Streams::route_with`] and [`Streams::seat`] (R149
    /// (d)) apply the same rule.
    fn reserves(&self, other: &DeviceId, device: &DeviceId, now_ns: u64) -> bool {
        let idle_since = self.activity.get(other).copied().unwrap_or(now_ns);
        other != device
            || now_ns.saturating_sub(idle_since) < IDLE_YIELD_NS
            || !self.held(other).is_empty()
    }

    /// The engine-clock time of `source`'s latest input that
    /// [`Streams::route_with`] routed (it returned `Some`) or of its latest
    /// successful [`Streams::seat`]; `None` if neither happened or after
    /// its activity was forgotten ([`Streams::end`], [`Streams::reset`], or
    /// its stream ended by another stream's route or seat). With
    /// [`Streams::held`] and [`Streams::target`] it tells the desk layer
    /// whether this Mac's own input is active on its own displays with the
    /// clock and the 1.5 s threshold arbitration uses (R151, R8 item 1).
    /// Reads no clock and allocates nothing.
    pub fn last_input(&self, source: &DeviceId) -> Option<u64> {
        self.activity.get(source).copied()
    }

    /// Seats `source`'s stream on `device` at desk point `at` (R149): the
    /// desk layer admitted another Mac's stream onto `device` (normally this
    /// Mac), whose own arbitration never routes that stream's input. From
    /// then on R8 items 1 and 3, R96 and R145 treat it as a stream that
    /// [`Streams::route_with`] routed onto `device` (R150).
    ///
    /// Refused, with `None` and no change, when (a) `source == device`, (b)
    /// the topology has no panel of `device`, (c) a third source's stream
    /// (neither `source` nor `device`) is on `device`, or (d) `device`'s own
    /// stream is on `device` and still reserves it under the yield rule of
    /// [`Streams::route_with`]. Otherwise every other stream on `device`
    /// ends as a route onto it would end it, and `source`'s stream is
    /// placed on the panel of `device` whose desk frame contains `at` (else
    /// the first panel of `device`), clamped into that frame. If it was not
    /// on `device`, its session is replaced by one it owns, a generation
    /// above the one it had, holding nothing; if it already was (an earlier
    /// seat, or a route), the seat only moves it and keeps its generation
    /// and held set, so the target releases nothing (R96, R97). Its
    /// activity is `now_ns`. [`Streams::owner`] and every session that did
    /// not end are unchanged. Returns the ended (source, device) pairs in
    /// ascending source order, empty when nothing ended (a second seat of
    /// the same source on the same device moves it). Deterministic:
    /// `now_ns` is the engine clock, never read here.
    pub fn seat(
        &mut self,
        source: &DeviceId,
        device: &DeviceId,
        at: DeskPoint,
        now_ns: u64,
    ) -> Option<Vec<(DeviceId, DeviceId)>> {
        // R149 (a).
        if source == device {
            return None;
        }
        // R149 (b), and the place of R149 item 2.
        let position = self.seat_position(device, at)?;
        // `targets` is ordered by source, so the ended list is too (R149).
        let on_device: Vec<DeviceId> = self
            .targets()
            .into_iter()
            .filter(|(other, target)| target == device && other != source)
            .map(|(other, _)| other)
            .collect();
        for other in &on_device {
            // R149 (c): a third source's stream; (d): `device`'s own stream
            // that is not idle or holds a key or button.
            if other != device || self.reserves(other, device, now_ns) {
                return None;
            }
        }
        let moved = self.target(source) == Some(*device);
        // R149 item 1: as `route_with` ends the streams on its destination.
        let mut ended = Vec::with_capacity(on_device.len());
        for other in on_device {
            self.end_session(&other);
            ended.push((other, *device));
        }
        let session = self.sessions.entry(*source).or_default();
        session.position = Some(position);
        if !moved {
            // R149 item 2: a new stream, as at a claim, so an input stamped
            // with an earlier generation never claims (R8 item 3); R149
            // item 3: it holds nothing. A stream already on `device` keeps
            // its generation and held set: it only moves (R96, R97).
            session.owner = Some(*source);
            session.generation += 1;
            self.held.insert(*source, HeldSet::EMPTY);
        }
        // R149 item 3; `owner` stays as it was (item 4).
        self.activity.insert(*source, now_ns);
        // R150 item 5: the seat follows its device until `source`'s own
        // input is routed here or its stream ends.
        self.seats.insert(*source, *device);
        Some(ended)
    }

    /// Where a seat on `device` at desk point `at` is placed (R149 item 2):
    /// the panel of `device` whose desk frame contains `at`, else the first
    /// panel of `device` in topology order, with the point clamped into that
    /// panel's desk frame. `None` when the topology has no panel of
    /// `device` (R149 (b)).
    fn seat_position(&self, device: &DeviceId, at: DeskPoint) -> Option<Position> {
        let panels = &self.topology.panels;
        let first = panels.iter().position(|p| p.device == *device)?;
        let index = panels
            .iter()
            .position(|p| p.device == *device && p.frame.contains(at.x, at.y))
            .unwrap_or(first);
        // `Rect::clamp` also brings a coordinate that is not finite into
        // the frame (R149 item 2, R11).
        let (x, y) = panels[index].frame.clamp(at.x, at.y);
        Some(Position {
            panel: index,
            point: DeskPoint { x, y },
        })
    }

    /// Routes one input of `source` at `now_ns` (Flowbar `DeskStreams.route`).
    pub fn route(&mut self, source: &DeviceId, input: &RouteInput, now_ns: u64) -> Option<Route> {
        self.route_with(source, input, now_ns, false)
    }

    /// [`Streams::route`] with a solid edge: when `solid`, the stream may not
    /// leave the device it is on (a button is held, R111; Secure Input is
    /// on at the source, R133; the Remote viewer captures, R146).
    pub fn route_with(
        &mut self,
        source: &DeviceId,
        input: &RouteInput,
        now_ns: u64,
        solid: bool,
    ) -> Option<Route> {
        let pointer_only = self.pointer_sources.contains(source);
        let allowed = if pointer_only {
            matches!(input.kind, InputKind::Motion { plain: true, .. })
        } else {
            !self.offline.contains(source)
        };
        if !allowed {
            return None;
        }
        let mut engine = self.sessions.get(source).cloned().unwrap_or_default();
        let claimed = engine.owner.as_ref() != Some(source);
        let mut reset_devices = BTreeSet::new();
        let mut ended = Vec::new();
        // A Mac's own keyboard and mouse always take that Mac back. A stream
        // from another Mac that is controlling it ends there, as if its
        // cursor had left, and the keys and buttons it holds are released.
        if engine.claims(&self.topology, source, input) {
            for (other, device) in self.targets() {
                if other != *source && device == *source {
                    self.end_session(&other);
                    reset_devices.insert(device);
                    ended.push((other, device));
                }
            }
        }
        let others: Vec<(DeviceId, DeviceId)> = self
            .targets()
            .into_iter()
            .filter(|(other, _)| other != source)
            .collect();
        // Any other remote stream reserves its destination until it leaves.
        // A local stream yields only after being idle, with nothing held.
        let mut blocked: BTreeSet<DeviceId> = others
            .iter()
            .filter(|(other, device)| self.reserves(other, device, now_ns))
            .map(|(_, device)| *device)
            .collect();
        if solid {
            if let Some(current) = engine.position.and_then(|p| self.device_at(p)) {
                blocked.extend(
                    self.topology
                        .panels
                        .iter()
                        .map(|p| p.device)
                        .filter(|d| *d != current),
                );
            }
        }
        let mut skipped: BTreeSet<DeviceId> = self
            .offline
            .difference(&self.cursor_targets)
            .copied()
            .collect();
        if pointer_only {
            skipped.remove(source);
        }
        let routed = engine.route(&self.topology, source, input, &blocked, &skipped)?;
        if let Some(device) = routed.reset_device {
            reset_devices.insert(device);
        }
        let target = self.device_at(routed.position)?;
        for (other, device) in &others {
            if *device == target {
                self.end_session(other);
                reset_devices.insert(*device);
                ended.push((*other, *device));
            }
        }
        if let Some((code, down)) = input.held {
            self.held.entry(*source).or_default().set(code, down);
        }
        if routed.reset_device.is_some() {
            self.held.insert(*source, HeldSet::EMPTY);
        }
        self.sessions.insert(*source, engine);
        self.activity.insert(*source, now_ns);
        self.owner = Some(*source);
        // This arbitration now tracks `source`'s stream itself: from here on
        // it ends with its panel as any routed stream (R150 item 5).
        self.seats.remove(source);
        Some(Route {
            position: routed.position,
            generation: routed.generation,
            reset_devices,
            ended,
            from: routed.from,
            delta: routed.delta,
            claimed,
        })
    }

    /// Brings `source`'s stream back to its own Mac at local point `at`
    /// (Muster, not Flowbar: R32 "peer cannot keep up", R133 Secure Input,
    /// a lost peer). If another Mac's stream is on the source's displays,
    /// the source's stream ends instead (R145: it cannot enter its own
    /// screens while they are reserved). Returns the device the stream
    /// left, if any.
    pub fn recall(&mut self, source: &DeviceId, at: LocalPoint) -> Option<DeviceId> {
        let old = self.target(source)?;
        if old == *source {
            return None;
        }
        if self.incoming(source).is_some() {
            self.end_session(source);
            return Some(old);
        }
        let home = self
            .topology
            .panels
            .iter()
            .position(|p| p.device == *source)?;
        let index = self
            .topology
            .panels
            .iter()
            .position(|p| p.device == *source && p.local.contains(at.x, at.y))
            .unwrap_or(home);
        let panel = &self.topology.panels[index];
        let (x, y) = panel.local.clamp(at.x, at.y);
        let position = Position {
            panel: index,
            point: panel.desk_point(LocalPoint { x, y }),
        };
        let session = self.sessions.get_mut(source)?;
        session.position = Some(position);
        self.held.insert(*source, HeldSet::EMPTY);
        // Home, the stream is no longer where a seat put it (R150 item 5).
        self.seats.remove(source);
        Some(old)
    }
}

// ---------------------------------------------------------------------------
// Park point (R114)
// ---------------------------------------------------------------------------

/// A display edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// The edge of `frame` a movement from `from` by `delta` leaves through
/// first, and the exit point on it (the same intersection traversal uses,
/// R109). `None` without a movement.
pub fn exit_edge(frame: &Rect, from: DeskPoint, delta: Delta) -> Option<(Edge, DeskPoint)> {
    let tx = if delta.dx > 0.0 {
        (frame.max_x() - from.x) / delta.dx
    } else if delta.dx < 0.0 {
        (frame.x - from.x) / delta.dx
    } else {
        f64::INFINITY
    };
    let ty = if delta.dy > 0.0 {
        (frame.max_y() - from.y) / delta.dy
    } else if delta.dy < 0.0 {
        (frame.y - from.y) / delta.dy
    } else {
        f64::INFINITY
    };
    let t = tx.min(ty);
    if !t.is_finite() {
        return None;
    }
    let t = t.clamp(0.0, 1.0);
    let edge = if tx < ty {
        if delta.dx > 0.0 {
            Edge::Right
        } else {
            Edge::Left
        }
    } else if delta.dy > 0.0 {
        Edge::Bottom
    } else {
        Edge::Top
    };
    Some((
        edge,
        DeskPoint {
            x: from.x + delta.dx * t,
            y: from.y + delta.dy * t,
        },
    ))
}

/// The edge of `display` nearest to `p`.
pub fn nearest_edge(display: &Rect, p: LocalPoint) -> Edge {
    let distances = [
        (Edge::Left, (p.x - display.x).abs()),
        (Edge::Right, (display.max_x() - p.x).abs()),
        (Edge::Top, (p.y - display.y).abs()),
        (Edge::Bottom, (display.max_y() - p.y).abs()),
    ];
    distances
        .iter()
        .copied()
        .fold((Edge::Left, f64::INFINITY), |best, (edge, d)| {
            if d < best.1 { (edge, d) } else { best }
        })
        .0
}

/// The park point (R114): the exit point moved 2 points inward,
/// perpendicular to the crossed edge, and at least 16 points from either
/// corner of that edge, so a parked (possibly visible, R69) cursor does not
/// sit on a hot corner or on an edge that reveals the Dock or the menu bar.
/// `display` and `exit` are in the source Mac's local coordinates. A
/// display too small for the clearance gets the middle of the edge.
pub fn park_point(display: &Rect, exit: LocalPoint, edge: Edge) -> LocalPoint {
    let along = |v: f64, lo: f64, hi: f64| {
        let (min, max) = (lo + PARK_CORNER_CLEARANCE, hi - PARK_CORNER_CLEARANCE);
        if min > max {
            (lo + hi) / 2.0
        } else {
            v.clamp(min, max)
        }
    };
    let inset = |lo: f64, hi: f64, from_low: bool| {
        if hi - lo < 2.0 * PARK_INSET {
            (lo + hi) / 2.0
        } else if from_low {
            lo + PARK_INSET
        } else {
            hi - PARK_INSET
        }
    };
    let (x0, x1, y0, y1) = (display.x, display.max_x(), display.y, display.max_y());
    match edge {
        Edge::Left => LocalPoint {
            x: inset(x0, x1, true),
            y: along(exit.y, y0, y1),
        },
        Edge::Right => LocalPoint {
            x: inset(x0, x1, false),
            y: along(exit.y, y0, y1),
        },
        Edge::Top => LocalPoint {
            x: along(exit.x, x0, x1),
            y: inset(y0, y1, true),
        },
        Edge::Bottom => LocalPoint {
            x: along(exit.x, x0, x1),
            y: inset(y0, y1, false),
        },
    }
}

// ---------------------------------------------------------------------------
// Escapes and interruptions (R86–R90, R135)
// ---------------------------------------------------------------------------

/// Why local control was restored (R54 notices). Diagnostic, not display
/// text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EscapeKind {
    /// The emergency chord with this index (R88–R90).
    Chord(u32),
    /// The heartbeat watchdog expired (R83, R84).
    Watchdog,
    /// The shim's ring overflowed while suppressing (R49 F12).
    Overflow,
    /// macOS disabled the tap (R86).
    TapDisabled { by_user: bool },
    /// The tap was disabled because the console locked (R135): a
    /// suspension, not an interruption.
    Locked,
    /// The tap stayed disabled after re-enabling (R86, R87).
    TapReenableFailed,
    /// The tap thread stopped (R81, R143).
    TapThreadExited,
}

/// What the desk must do after an escape (R87, R90): the engine has already
/// released this Mac's stream on its target, returned the cursor home and
/// disarmed itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Escape {
    pub kind: EscapeKind,
    /// The desk pauses preserving intent and resumes when every Mac is
    /// ready; false: sharing stops until the owner starts it again (the
    /// chord, three interruptions within 60 s, adapter failures).
    pub resumes: bool,
}

/// Interruption counting (R87; Flowbar `interrupted`): three within 60 s
/// stop sharing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Interruptions {
    times: VecDeque<u64>,
}

impl Interruptions {
    /// Records an interruption at `now_ns`; true if sharing must stop.
    pub fn record(&mut self, now_ns: u64) -> bool {
        while self
            .times
            .front()
            .is_some_and(|t| now_ns.saturating_sub(*t) >= INTERRUPTION_WINDOW_NS)
        {
            self.times.pop_front();
        }
        self.times.push_back(now_ns);
        while self.times.len() > INTERRUPTION_LIMIT {
            self.times.pop_front();
        }
        self.times.len() >= INTERRUPTION_LIMIT
    }

    /// The owner started sharing again.
    pub fn clear(&mut self) {
        self.times.clear();
    }
}

// ---------------------------------------------------------------------------
// The source engine
// ---------------------------------------------------------------------------

/// What the source engine asks the desk layer to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Outgoing {
    /// A stream event for `target` on the input path. `target` may be this
    /// Mac: suppressed events that route home are re-injected through the
    /// normal injection path (R107).
    Input { target: DeviceId, event: DeskEvent },
    /// `ReleaseAll` on the control path (R32, R96), which the input bound
    /// does not apply to.
    Release { target: DeviceId, event: DeskEvent },
    /// Place the cursor of a locked target that accepts placement (R92).
    Place { target: DeviceId, at: DeskPoint },
    /// This input ended `source`'s stream on `device` (a Mac's own input
    /// took it back, or an idle stream yielded): release that stream there
    /// and tell its source (R96).
    Ended { source: DeviceId, device: DeviceId },
    /// Local control was restored (R87, R90).
    Escape(Escape),
    /// `DISPLAYS_CHANGED` (R73): re-read the displays; a change in the
    /// usable set pauses the desk preserving intent.
    DisplaysChanged,
}

/// Whether the cursor was asked to hide (R69: never "hidden", because a
/// hide from a background process may have no visible effect).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CursorVisibility {
    Shown,
    HideRequested,
}

/// Source engine counters (R82: counters only; key codes appear only as
/// indexes of bounded arrays, never in logs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceCounters {
    /// Shim records refused by validation (R11).
    pub invalid_records: u64,
    /// Ring records lost (`seq` gaps).
    pub lost_records: u64,
    /// Suppressed events that routed nowhere and were dropped.
    pub unrouted: u64,
    /// Keys, buttons and scroll passed locally while the stream was already
    /// elsewhere (R106).
    pub transition_leaks: u64,
    /// Suppressed events re-injected at home (R107).
    pub reinjected: u64,
    /// Corrective warps of native motion (R108).
    pub warp_corrections: u64,
    /// Gestures, tablet and mouse-cancelled events, never forwarded (R131).
    pub gestures: u64,
    /// Input other than plain motion on a locked target, dropped (R92).
    pub pointing_drops: u64,
    /// Repeats of keys not held on the target (R119).
    pub repeats_dropped: u64,
    /// Unmapped virtual keys, per code below 128 (R25 item 3).
    pub unmapped_keys: [u64; 128],
    /// Unmapped codes of 128 and above.
    pub unmapped_other: u64,
    /// Captured intrinsic flags that differ from Appendix A, per key (R23).
    pub intrinsic_mismatches: [u64; 128],
    /// Activations in which dissociation proved ineffective (R70).
    pub association_ineffective: u64,
    /// Parking fallback re-warps (R115).
    pub park_rewarps: u64,
    /// Crossings refused because the shim would not suppress.
    pub crossings_refused: u64,
    /// Shim calls that failed.
    pub shim_errors: u64,
    /// `ReleaseAll`s sent, per trigger (R96).
    pub releases: [u64; ReleaseTrigger::COUNT],
    /// `Held` keepalives sent (R120).
    pub keepalives: u64,
}

impl Default for SourceCounters {
    fn default() -> SourceCounters {
        SourceCounters {
            invalid_records: 0,
            lost_records: 0,
            unrouted: 0,
            transition_leaks: 0,
            reinjected: 0,
            warp_corrections: 0,
            gestures: 0,
            pointing_drops: 0,
            repeats_dropped: 0,
            unmapped_keys: [0; 128],
            unmapped_other: 0,
            intrinsic_mismatches: [0; 128],
            association_ineffective: 0,
            park_rewarps: 0,
            crossings_refused: 0,
            shim_errors: 0,
            releases: [0; ReleaseTrigger::COUNT],
            keepalives: 0,
        }
    }
}

fn bump(counter: &mut u64) {
    *counter = counter.saturating_add(1);
}

/// One hardware record, decoded.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Captured {
    Motion {
        delta: Delta,
        plain: bool,
    },
    Button {
        button: Button,
        down: bool,
    },
    Scroll {
        continuous: bool,
        lines: Delta,
        pixels: Delta,
        phase: ScrollPhase,
        momentum: MomentumPhase,
    },
    Key {
        vk: u16,
        code: Option<KeyCode>,
        down: bool,
        repeat: bool,
    },
    Modifier {
        vk: u16,
        code: KeyCode,
        modifier: Modifier,
        down: bool,
        mods: Modifiers,
    },
    Caps(Locks),
    /// Gestures, tablet and mouse-cancelled events (R131).
    Gesture,
}

impl Captured {
    fn kind(&self, native: bool) -> Option<InputKind> {
        Some(match *self {
            Captured::Motion { delta, plain } => InputKind::Motion {
                delta,
                native,
                plain,
            },
            Captured::Button { down: true, .. } => InputKind::ButtonDown,
            Captured::Button { down: false, .. } => InputKind::ButtonUp,
            Captured::Scroll { .. } => InputKind::Scroll,
            Captured::Key {
                down: true, repeat, ..
            } => InputKind::KeyDown { repeat },
            Captured::Key { down: false, .. } => InputKind::KeyUp,
            Captured::Modifier { .. } | Captured::Caps(_) => InputKind::FlagsChanged,
            Captured::Gesture => return None,
        })
    }

    fn held(&self) -> Option<(HeldInput, bool)> {
        match *self {
            Captured::Button { button, down } => Some((HeldInput::Button(button.number()), down)),
            Captured::Key {
                vk,
                down,
                repeat: false,
                ..
            }
            | Captured::Modifier { vk, down, .. } => Some((HeldInput::Key(vk), down)),
            _ => None,
        }
    }

    fn is_motion(&self) -> bool {
        matches!(self, Captured::Motion { .. })
    }
}

/// The R70 association check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Association {
    active: bool,
    strikes: u32,
    /// Concluded once per activation.
    ineffective: bool,
}

/// How many (tap generation, stream generation) pairs are remembered for
/// stamping records (R8 item 3).
const GENERATION_HISTORY: usize = 16;

/// This Mac's source engine: its own hardware input, from shim records to
/// desk events (R8, R106–R117, R145). One per Mac; it shares the shim with
/// the target engine, so every method takes the shim as an argument.
///
/// The engine routes synchronously through the desk's [`Streams`]; the
/// transition window of R106 and R107 is only the shim applying a newly
/// published mode to the next event.
#[derive(Clone, Debug)]
pub struct SourceEngine {
    me: DeviceId,
    mode: Mode,
    epoch: Option<Epoch>,
    validator: RecordValidator,
    tap_generation: u64,
    /// (tap generation, stream generation) at each `set_mode`, oldest
    /// first; records published before the first entry are stale.
    generations: VecDeque<(u64, u64)>,
    stream_generation: u64,
    route_sequence: u64,
    event_sequence: u64,
    /// The device this Mac's stream is on, as this engine last acted on.
    target: Option<DeviceId>,
    park: Option<LocalPoint>,
    dissociated: bool,
    cursor: CursorVisibility,
    incoming: bool,
    association: Association,
    last_rewarp_ns: Option<u64>,
    batch_motion: bool,
    lock_due: bool,
    /// The latest capture time, for events the engine makes itself.
    last_t: SourceTime,
    physical: PhysicalHeld,
    forwarded: Forwarded,
    scroll: ScrollBinder,
    caps: bool,
    layouts: Vec<Option<LayoutClass>>,
    secure_input: bool,
    viewer_capture: bool,
    pending_ack: Option<u64>,
    interruptions: Interruptions,
    counters: SourceCounters,
}

impl SourceEngine {
    pub fn new(me: DeviceId) -> SourceEngine {
        SourceEngine {
            me,
            mode: Mode::Disarmed,
            epoch: None,
            validator: RecordValidator::new(),
            tap_generation: 0,
            generations: VecDeque::with_capacity(GENERATION_HISTORY),
            stream_generation: 0,
            route_sequence: 0,
            event_sequence: 0,
            target: None,
            park: None,
            dissociated: false,
            cursor: CursorVisibility::Shown,
            incoming: false,
            association: Association::default(),
            last_rewarp_ns: None,
            batch_motion: false,
            lock_due: false,
            last_t: SourceTime(0),
            physical: PhysicalHeld::default(),
            forwarded: Forwarded::default(),
            scroll: ScrollBinder::default(),
            caps: false,
            layouts: vec![None; 256],
            secure_input: false,
            viewer_capture: false,
            pending_ack: None,
            interruptions: Interruptions::default(),
            counters: SourceCounters::default(),
        }
    }

    pub fn device(&self) -> &DeviceId {
        &self.me
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The device this Mac's stream is on.
    pub fn target(&self) -> Option<DeviceId> {
        self.target
    }

    /// Where the cursor is parked while sending (R114).
    pub fn park(&self) -> Option<LocalPoint> {
        self.park
    }

    pub fn cursor(&self) -> CursorVisibility {
        self.cursor
    }

    /// The local mouse is dissociated from the cursor: the target engine
    /// follows injected motion with a warp then (R145, OPEN-11).
    pub fn dissociated(&self) -> bool {
        self.dissociated
    }

    /// Dissociation proved ineffective in this activation (R70).
    pub fn dissociation_ineffective(&self) -> bool {
        self.association.ineffective
    }

    /// Another Mac's stream is on this Mac (R145).
    pub fn incoming(&self) -> bool {
        self.incoming
    }

    pub fn counters(&self) -> &SourceCounters {
        &self.counters
    }

    /// The owner started sharing again after it stopped (R87): earlier
    /// interruptions no longer count.
    pub fn clear_interruptions(&mut self) {
        self.interruptions.clear();
    }

    pub fn physical(&self) -> &PhysicalHeld {
        &self.physical
    }

    pub fn forwarded(&self) -> &Forwarded {
        &self.forwarded
    }

    /// Starts a desk activation: the shim passes input, nothing is routed
    /// until this Mac's input claims (R8 item 1). Records published before
    /// this point never claim.
    pub fn arm<S: Shim + ?Sized>(&mut self, shim: &mut S, epoch: Epoch, streams: &Streams) {
        self.epoch = Some(epoch);
        self.event_sequence = 0;
        self.target = None;
        self.park = None;
        self.incoming = false;
        self.association = Association::default();
        self.last_rewarp_ns = None;
        self.lock_due = false;
        self.forwarded.retarget(None);
        self.scroll.reset();
        self.pending_ack = None;
        self.caps = shim.caps_lock().unwrap_or(false);
        self.stream_generation = streams.generation(&self.me);
        self.generations.clear();
        self.publish(shim, TapMode::Pass);
        self.mode = Mode::Idle;
    }

    /// Ends the activation (R96 triggers that stop or pause the desk): the
    /// stream is released on its target and ended in arbitration, the
    /// cursor returns home, and the shim passes input.
    pub fn disarm<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        streams: &mut Streams,
        trigger: ReleaseTrigger,
        now_ns: u64,
        out: &mut Vec<Outgoing>,
    ) {
        if self.mode == Mode::Disarmed {
            return;
        }
        self.scroll.reset();
        let target = self.target.take();
        if let Some(target) = target {
            // With the generation the target knows.
            self.release_target(target, trigger, now_ns, out);
        }
        streams.end(&self.me);
        self.stream_generation = streams.generation(&self.me);
        match target {
            Some(target) if target != self.me => {
                let home = self.park_or_cursor(shim);
                self.return_home(shim, home);
            }
            _ => {
                self.publish(shim, TapMode::Pass);
            }
        }
        self.forwarded.retarget(None);
        self.mode = Mode::Disarmed;
    }

    /// Handles one record drained from the shim (R11, R50, R54).
    pub fn handle_record<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        streams: &mut Streams,
        record: &ShimRecord,
        now_ns: u64,
        out: &mut Vec<Outgoing>,
    ) {
        let check = match self.validator.check(record) {
            Ok(check) => check,
            Err(_) => {
                bump(&mut self.counters.invalid_records);
                return;
            }
        };
        self.counters.lost_records = self.counters.lost_records.saturating_add(check.lost);
        match check.record {
            Checked::Notice { notice, arg } => {
                self.handle_notice(shim, streams, notice, arg, now_ns, out);
            }
            Checked::Event {
                disposition,
                scroll_phase,
                momentum_phase,
            } => {
                self.handle_event(
                    shim,
                    streams,
                    record,
                    disposition,
                    scroll_phase,
                    momentum_phase,
                    now_ns,
                    out,
                );
            }
        }
    }

    /// After each drained batch: the parking fallback (R115) and the
    /// acknowledgement of a processed restore (R85).
    pub fn end_batch<S: Shim + ?Sized>(&mut self, shim: &mut S, now_ns: u64) {
        let motion = std::mem::take(&mut self.batch_motion);
        if motion
            && self.sending()
            && self.association.ineffective
            && !self.incoming
            && self
                .last_rewarp_ns
                .is_none_or(|t| now_ns.saturating_sub(t) >= REWARP_INTERVAL_NS)
        {
            if let Some(park) = self.park {
                match shim.warp(park, false) {
                    Ok(()) => bump(&mut self.counters.park_rewarps),
                    Err(_) => bump(&mut self.counters.shim_errors),
                }
                self.last_rewarp_ns = Some(now_ns);
            }
        }
        if let Some(id) = self.pending_ack.take() {
            if shim.ack_restore(id).is_err() {
                bump(&mut self.counters.shim_errors);
            }
        }
    }

    /// Periodic work: the `Held` keepalive while anything is held on the
    /// target (R120).
    pub fn tick(&mut self, now_ns: u64, out: &mut Vec<Outgoing>) {
        if self.mode == Mode::Disarmed || !self.forwarded.keepalive_due(now_ns) {
            return;
        }
        if let Some(target) = self.forwarded.target().copied() {
            bump(&mut self.counters.keepalives);
            self.emit(target, DeskBody::Held, self.last_t, now_ns, out);
        }
    }

    /// Reconciles this engine with the desk's arbitration after another
    /// stream's route, a `Streams` change by the desk layer, or an
    /// incoming stream arriving or leaving (R8 item 1, R96, R145).
    pub fn sync<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        streams: &mut Streams,
        now_ns: u64,
        out: &mut Vec<Outgoing>,
    ) {
        if self.mode == Mode::Disarmed {
            return;
        }
        let me = self.me;
        let actual = streams.target(&me);
        if actual != self.target {
            let old = self.target;
            let was_sending = self.sending();
            self.scroll.reset();
            if let Some(old) = old {
                let trigger = match actual {
                    None => ReleaseTrigger::TakenBack,
                    Some(new) if new == me => ReleaseTrigger::Returned,
                    Some(_) => ReleaseTrigger::Moved,
                };
                // With the generation the target knows.
                self.release_target(old, trigger, now_ns, out);
            }
            self.stream_generation = streams.generation(&me);
            match actual {
                Some(new) if new != me => {
                    if !was_sending && !self.cross_out(shim, streams, None) {
                        bump(&mut self.counters.crossings_refused);
                        let home = shim.cursor_location().unwrap_or_default();
                        streams.recall(&me, home);
                        self.target = streams.target(&me);
                        self.forwarded.retarget(self.target);
                    } else {
                        self.enter(new, streams);
                        // R116: the first event on a new target is a motion
                        // to the entry point.
                        if let Some(position) = streams.position(&me) {
                            let body = DeskBody::Motion {
                                at: position.point,
                                delta: Delta::ZERO,
                            };
                            self.emit(new, body, self.last_t, now_ns, out);
                            self.send_lock_if_due(new, now_ns, out);
                        }
                    }
                }
                _ => {
                    if was_sending {
                        let entry = self
                            .entry(streams)
                            .unwrap_or_else(|| self.park_or_cursor(shim));
                        self.return_home(shim, entry);
                    } else {
                        // Records decided before this point never claim.
                        self.publish(shim, TapMode::Pass);
                    }
                    self.target = actual;
                    self.forwarded.retarget(actual);
                }
            }
        }
        let incoming = streams.incoming(&me).is_some();
        self.set_incoming(shim, incoming);
        self.refresh_mode(streams);
    }

    /// Whether this engine was last told that Secure Event Input is on
    /// (R133). A new engine starts with it off.
    pub fn secure_input(&self) -> bool {
        self.secure_input
    }

    /// Secure Event Input at the source (R133): while it is on, this Mac's
    /// edges are solid for crossing out, and turning it on while sending
    /// returns the cursor home and releases the stream on its target.
    pub fn set_secure_input<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        streams: &mut Streams,
        on: bool,
        now_ns: u64,
        out: &mut Vec<Outgoing>,
    ) {
        self.secure_input = on;
        if on {
            self.recall(shim, streams, ReleaseTrigger::SecureInput, now_ns, out);
        }
    }

    /// Muster Remote viewer capture on this Mac (R146): while the viewer
    /// holds keyboard capture this Mac does not start sending or pointing
    /// (its edges are solid); the viewer does not capture while this Mac
    /// sends, so turning it on while sending only brings the stream home.
    pub fn set_remote_viewer_capture<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        streams: &mut Streams,
        on: bool,
        now_ns: u64,
        out: &mut Vec<Outgoing>,
    ) {
        self.viewer_capture = on;
        if on {
            self.recall(shim, streams, ReleaseTrigger::DeskStopped, now_ns, out);
        }
    }

    /// Brings this Mac's stream home from another Mac (R96: the stream
    /// returns to its source; R32 "peer cannot keep up"; a lost peer):
    /// `ReleaseAll` on the old target, then the return order of R113 to the
    /// park point.
    pub fn recall<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        streams: &mut Streams,
        trigger: ReleaseTrigger,
        now_ns: u64,
        out: &mut Vec<Outgoing>,
    ) {
        let me = self.me;
        let Some(old) = self.target.filter(|t| *t != me) else {
            return;
        };
        let home = self.park_or_cursor(shim);
        streams.recall(&me, home);
        self.scroll.reset();
        // With the generation the target knows.
        self.release_target(old, trigger, now_ns, out);
        self.stream_generation = streams.generation(&me);
        let entry = self.entry(streams).unwrap_or(home);
        self.return_home(shim, entry);
        self.target = streams.target(&me);
        self.forwarded.retarget(self.target);
        let incoming = streams.incoming(&me).is_some();
        self.set_incoming(shim, incoming);
        self.refresh_mode(streams);
    }

    /// This Mac's stream position as a local point, when it is home.
    fn entry(&self, streams: &Streams) -> Option<LocalPoint> {
        let p = streams.position(&self.me)?;
        let panel = streams.topology().panels.get(p.panel)?;
        (panel.device == self.me).then(|| panel.local_point(p.point))
    }

    fn edges_solid(&self) -> bool {
        self.secure_input || self.viewer_capture || self.physical.any_button()
    }

    fn sending(&self) -> bool {
        self.target.is_some_and(|t| t != self.me)
    }

    fn refresh_mode(&mut self, streams: &Streams) {
        if self.mode != Mode::Disarmed {
            let focus = streams.focus(&self.me);
            self.mode = focus.mode;
            self.stream_generation = focus.generation;
        }
    }

    /// Publishes a shim mode with a new generation and remembers which
    /// stream generation it belongs to (R46, R8 item 3).
    fn publish<S: Shim + ?Sized>(&mut self, shim: &mut S, mode: TapMode) -> bool {
        self.tap_generation += 1;
        let generation = self.tap_generation;
        match shim.set_mode(mode, generation) {
            Ok(()) => {
                if self.generations.len() == GENERATION_HISTORY {
                    self.generations.pop_front();
                }
                self.generations
                    .push_back((generation, self.stream_generation));
                self.validator.set_published_generation(generation);
                true
            }
            Err(_) => {
                bump(&mut self.counters.shim_errors);
                false
            }
        }
    }

    /// The stream generation a record decided under `mode_gen` belongs to,
    /// or [`STALE_GENERATION`] for records the engine cannot attribute.
    fn stamp(&self, mode_gen: u64) -> u64 {
        self.generations
            .iter()
            .rev()
            .find(|(tap, _)| *tap <= mode_gen)
            .map_or(STALE_GENERATION, |(_, stream)| *stream)
    }

    fn layout_class<S: Shim + ?Sized>(&mut self, shim: &mut S, raw: u8) -> LayoutClass {
        if let Some(class) = self.layouts[usize::from(raw)] {
            return class;
        }
        let class = shim
            .keyboard_layout_class(raw)
            .map_or(LayoutClass::Unknown, macos::layout_class);
        self.layouts[usize::from(raw)] = Some(class);
        class
    }

    fn decode(
        &mut self,
        r: &ShimRecord,
        phase: ScrollPhase,
        momentum: MomentumPhase,
    ) -> Option<Captured> {
        let down_up = |down| -> Option<Captured> {
            Button::from_number(r.button).map(|button| Captured::Button { button, down })
        };
        Some(match r.cg_type {
            5 => Captured::Motion {
                delta: Delta { dx: r.dx, dy: r.dy },
                plain: true,
            },
            6 | 7 | 27 => Captured::Motion {
                delta: Delta { dx: r.dx, dy: r.dy },
                plain: false,
            },
            1 | 2 => Captured::Button {
                button: Button::Left,
                down: r.cg_type == 1,
            },
            3 | 4 => Captured::Button {
                button: Button::Right,
                down: r.cg_type == 3,
            },
            25 => down_up(true)?,
            26 => down_up(false)?,
            10 | 11 => {
                let code = macos::forward(r.keycode);
                if code.is_none() {
                    match self.counters.unmapped_keys.get_mut(usize::from(r.keycode)) {
                        Some(slot) => bump(slot),
                        None => bump(&mut self.counters.unmapped_other),
                    }
                }
                Captured::Key {
                    vk: r.keycode,
                    code,
                    down: r.cg_type == 10,
                    repeat: r.cg_type == 10 && r.autorepeat == 1,
                }
            }
            12 => match macos::decode_flags_changed(r.keycode, r.flags, self.physical.mods()) {
                Some(FlagsChange::Modifier {
                    modifier,
                    code,
                    down,
                    mods,
                }) => Captured::Modifier {
                    vk: r.keycode,
                    code,
                    modifier,
                    down,
                    mods,
                },
                Some(FlagsChange::Lock(locks)) => Captured::Caps(locks),
                None => {
                    match self.counters.unmapped_keys.get_mut(usize::from(r.keycode)) {
                        Some(slot) => bump(slot),
                        None => bump(&mut self.counters.unmapped_other),
                    }
                    return None;
                }
            },
            22 => {
                let continuous = r.continuous == 1;
                Captured::Scroll {
                    continuous,
                    lines: Delta {
                        dx: r.line_dx,
                        dy: r.line_dy,
                    },
                    pixels: if continuous {
                        Delta {
                            dx: r.px_dx,
                            dy: r.px_dy,
                        }
                    } else {
                        Delta::ZERO
                    },
                    phase,
                    momentum,
                }
            }
            _ => Captured::Gesture,
        })
    }

    /// Hardware state follows every record, whatever the shim did with it.
    fn track_physical(&mut self, captured: &Captured, record: &ShimRecord) {
        match *captured {
            Captured::Button { button, down } => self.physical.button(button, down),
            Captured::Key {
                vk,
                down,
                repeat: false,
                ..
            } => {
                if down {
                    if let Some(true) =
                        macos::intrinsic_mismatch(vk, record.flags, self.physical.mods().function())
                    {
                        if let Some(slot) =
                            self.counters.intrinsic_mismatches.get_mut(usize::from(vk))
                        {
                            bump(slot);
                        }
                    }
                }
                self.physical.key(vk, down);
            }
            Captured::Modifier {
                vk, modifier, down, ..
            } => self.physical.modifier(vk, modifier, down),
            Captured::Caps(locks) => self.caps = locks.caps,
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_event<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        streams: &mut Streams,
        record: &ShimRecord,
        disposition: Disposition,
        phase: ScrollPhase,
        momentum: MomentumPhase,
        now_ns: u64,
        out: &mut Vec<Outgoing>,
    ) {
        let Some(captured) = self.decode(record, phase, momentum) else {
            return;
        };
        self.track_physical(&captured, record);
        if self.mode == Mode::Disarmed {
            return;
        }
        // R131: never forwarded and never claims; the shim suppresses them
        // while sending.
        let Some(kind) = captured.kind(disposition == Disposition::Passed) else {
            bump(&mut self.counters.gestures);
            return;
        };
        let at = LocalPoint {
            x: record.x,
            y: record.y,
        };
        self.route_sequence += 1;
        let input = RouteInput {
            sequence: self.route_sequence,
            generation: self.stamp(record.mode_gen),
            at,
            kind,
            held: captured.held(),
        };
        let me = self.me;
        let previous = self.target;
        let Some(route) = streams.route_with(&me, &input, now_ns, self.edges_solid()) else {
            if disposition == Disposition::Suppressed {
                bump(&mut self.counters.unrouted);
            }
            return;
        };
        for (source, device) in &route.ended {
            out.push(Outgoing::Ended {
                source: *source,
                device: *device,
            });
        }
        let Some(target) = streams.device_at(route.position) else {
            return;
        };
        let t_source = SourceTime(record.t_capture_ns);
        self.last_t = self.last_t.max(t_source);
        self.stream_generation = route.generation;
        if target == me {
            if let Some(old) = previous.filter(|p| *p != me) {
                // R113: releases on the remote target first, then the
                // return order.
                if let Some(close) = self.scroll.leave(&me) {
                    self.emit(close.target, close.body, self.last_t, now_ns, out);
                }
                self.release_target(old, ReleaseTrigger::Returned, now_ns, out);
                let entry = streams.topology().panels[route.position.panel]
                    .local_point(route.position.point);
                self.return_home(shim, entry);
            }
            if previous != Some(me) {
                self.forwarded.retarget(Some(me));
            }
            self.target = Some(me);
        } else if previous != Some(target) {
            if let Some(close) = self.scroll.leave(&target) {
                self.emit(close.target, close.body, self.last_t, now_ns, out);
            }
            match previous {
                Some(old) if old != me => {
                    self.release_target(old, ReleaseTrigger::Moved, now_ns, out);
                }
                _ => {
                    if previous == Some(me) && self.forwarded.holds_anything() {
                        self.release_target(me, ReleaseTrigger::Moved, now_ns, out);
                    }
                    if !self.cross_out(shim, streams, Some(&route)) {
                        bump(&mut self.counters.crossings_refused);
                        streams.recall(&me, at);
                        self.target = streams.target(&me);
                        self.refresh_mode(streams);
                        return;
                    }
                }
            }
            self.enter(target, streams);
        }
        let incoming = streams.incoming(&me).is_some();
        self.set_incoming(shim, incoming);
        self.refresh_mode(streams);
        self.dispatch(
            shim,
            streams,
            &route,
            target,
            previous,
            &captured,
            record,
            disposition,
            now_ns,
            out,
        );
    }

    /// What happens to one routed event (R106–R108, R121).
    #[allow(clippy::too_many_arguments)]
    fn dispatch<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        streams: &Streams,
        route: &Route,
        target: DeviceId,
        previous: Option<DeviceId>,
        captured: &Captured,
        record: &ShimRecord,
        disposition: Disposition,
        now_ns: u64,
        out: &mut Vec<Outgoing>,
    ) {
        let me = self.me;
        let t_source = SourceTime(record.t_capture_ns);
        if captured.is_motion() {
            self.batch_motion = true;
        }
        match disposition {
            // R121: a key or button that was down when suppression began
            // was released locally; it only updates held tracking.
            Disposition::PassedPreheld => {}
            Disposition::Passed if target == me => match *captured {
                // Native: the event already acted locally. Correct macOS's
                // cursor when the desk places this Mac's displays
                // differently (R108); a blocked edge needs no correction.
                Captured::Motion { .. } if previous == Some(me) => {
                    let panel = &streams.topology().panels[route.position.panel];
                    let routed = panel.local_point(route.position.point);
                    if (routed.x - record.x).abs() > WARP_TOLERANCE
                        || (routed.y - record.y).abs() > WARP_TOLERANCE
                    {
                        match shim.warp(routed, true) {
                            Ok(()) => bump(&mut self.counters.warp_corrections),
                            Err(_) => bump(&mut self.counters.shim_errors),
                        }
                    }
                }
                // R127: a gesture that began natively is bound to this Mac.
                Captured::Scroll {
                    continuous,
                    phase,
                    momentum,
                    ..
                } => {
                    let at = route.position.point;
                    self.scroll
                        .route(&me, at, continuous, phase, momentum, false);
                }
                // A down that was re-injected at home (R107) gets its up
                // there too, so the pair stays matched on this Mac.
                _ if self.reinjected_down(captured) => {
                    let at = route.position.point;
                    self.forward(shim, me, at, captured, record, t_source, now_ns, out);
                }
                _ => {}
            },
            Disposition::Passed if !captured.is_motion() => {
                // R106: it already acted locally; forwarding it would act
                // twice.
                bump(&mut self.counters.transition_leaks);
            }
            Disposition::Passed | Disposition::Suppressed => {
                if disposition == Disposition::Suppressed {
                    self.observe_parked(record);
                    if target == me {
                        bump(&mut self.counters.reinjected);
                    }
                }
                self.forward(
                    shim,
                    target,
                    route.position.point,
                    captured,
                    record,
                    t_source,
                    now_ns,
                    out,
                );
            }
        }
    }

    /// Whether `captured` is the up of a key or button whose down was
    /// re-injected at home.
    fn reinjected_down(&self, captured: &Captured) -> bool {
        if self.forwarded.target() != Some(&self.me) {
            return false;
        }
        match *captured {
            Captured::Button {
                button,
                down: false,
            } => self.forwarded.buttons() & (1u32 << button.number()) != 0,
            Captured::Key {
                code: Some(code),
                down: false,
                ..
            }
            | Captured::Modifier {
                code, down: false, ..
            } => self.forwarded.holds_key(code),
            _ => false,
        }
    }

    /// R70: while sending with the mouse dissociated and parked, three
    /// consecutive motion records more than 2 points from the park point
    /// prove dissociation ineffective, once per activation.
    fn observe_parked(&mut self, record: &ShimRecord) {
        if !matches!(record.cg_type, 5 | 6 | 7 | 27)
            || !self.sending()
            || !self.association.active
            || self.association.ineffective
            || self.incoming
        {
            return;
        }
        let Some(park) = self.park else {
            return;
        };
        if (record.x - park.x).hypot(record.y - park.y) > ASSOCIATION_DISTANCE {
            self.association.strikes += 1;
            if self.association.strikes >= ASSOCIATION_STRIKES {
                self.association.ineffective = true;
                bump(&mut self.counters.association_ineffective);
            }
        } else {
            self.association.strikes = 0;
        }
    }

    /// Builds and sends the desk event for one captured event on `target`
    /// (R14, R15, R25, R27, R92, R119, R127, R137). Only key codes travel:
    /// dead keys and input methods compose on the target with its own
    /// layout (R123–R125).
    #[allow(clippy::too_many_arguments)]
    fn forward<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        target: DeviceId,
        at: DeskPoint,
        captured: &Captured,
        record: &ShimRecord,
        t_source: SourceTime,
        now_ns: u64,
        out: &mut Vec<Outgoing>,
    ) {
        let me = self.me;
        if self.mode == Mode::Pointing && target != me {
            // R92: a locked target accepts pointer entry only.
            match captured {
                Captured::Motion { plain: true, .. } => {
                    out.push(Outgoing::Place { target, at });
                }
                _ => bump(&mut self.counters.pointing_drops),
            }
            return;
        }
        let kbd = |engine: &mut SourceEngine, shim: &mut S| {
            let raw = u8::try_from(record.keyboard_type).unwrap_or(u8::MAX);
            KeyboardType {
                raw,
                class: engine.layout_class(shim, raw),
            }
        };
        let body = match *captured {
            Captured::Motion { delta, .. } => DeskBody::Motion { at, delta },
            Captured::Button { button, down } => {
                let send = if down {
                    self.forwarded.button_down(button)
                } else {
                    self.forwarded.button_up(button)
                };
                if !send {
                    return;
                }
                DeskBody::Button { button, down, at }
            }
            Captured::Scroll {
                continuous,
                lines,
                pixels,
                phase,
                momentum,
            } => {
                let route = self
                    .scroll
                    .route(&target, at, continuous, phase, momentum, true);
                if route == ScrollRoute::Drop {
                    return;
                }
                DeskBody::Scroll {
                    at,
                    continuous,
                    lines,
                    pixels,
                    phase,
                    momentum,
                }
            }
            Captured::Key {
                code, down, repeat, ..
            } => {
                // R25 item 3: an unmapped key is suppressed, never forwarded
                // (counted in decode).
                let Some(code) = code else {
                    return;
                };
                let send = match (down, repeat) {
                    (true, false) => self.forwarded.key_down(code),
                    (true, true) => {
                        // R119: repeats only for a key held on this target.
                        let held = self.forwarded.holds_key(code);
                        if !held {
                            bump(&mut self.counters.repeats_dropped);
                        }
                        held
                    }
                    (false, _) => self.forwarded.key_up(code),
                };
                if !send {
                    return;
                }
                DeskBody::Key {
                    code,
                    down,
                    repeat,
                    mods: self.physical.mods(),
                    locks: Locks { caps: self.caps },
                    kbd: kbd(self, shim),
                }
            }
            Captured::Modifier {
                code, down, mods, ..
            } => {
                let send = if down {
                    self.forwarded.key_down(code)
                } else {
                    self.forwarded.key_up(code)
                };
                if !send {
                    return;
                }
                DeskBody::Key {
                    code,
                    down,
                    repeat: false,
                    mods,
                    locks: Locks { caps: self.caps },
                    kbd: kbd(self, shim),
                }
            }
            Captured::Caps(locks) => {
                // R137: a state; this Mac's own HID already toggled it.
                if target == me {
                    return;
                }
                self.lock_due = false;
                DeskBody::Lock { locks }
            }
            Captured::Gesture => return,
        };
        self.emit(target, body, t_source, now_ns, out);
        self.send_lock_if_due(target, now_ns, out);
    }

    /// R137: the Caps Lock state goes with the first event on a new target.
    fn send_lock_if_due(&mut self, target: DeviceId, now_ns: u64, out: &mut Vec<Outgoing>) {
        if self.lock_due && target != self.me {
            self.lock_due = false;
            let locks = Locks { caps: self.caps };
            self.emit(target, DeskBody::Lock { locks }, self.last_t, now_ns, out);
        }
    }

    fn emit(
        &mut self,
        target: DeviceId,
        body: DeskBody,
        t_source: SourceTime,
        now_ns: u64,
        out: &mut Vec<Outgoing>,
    ) {
        let Some(epoch) = self.epoch else {
            return;
        };
        self.event_sequence += 1;
        let event = DeskEvent {
            epoch,
            generation: self.stream_generation,
            sequence: self.event_sequence,
            t_source,
            body,
        };
        if self.forwarded.target() == Some(&target) {
            self.forwarded.sent(now_ns);
        }
        if body == DeskBody::ReleaseAll {
            out.push(Outgoing::Release { target, event });
        } else {
            out.push(Outgoing::Input { target, event });
        }
    }

    /// `ReleaseAll` for the stream on `target`, on the control path, with
    /// the stream's shared sequence so it fences downs still in flight
    /// (R28 item 2, R96, R97).
    fn release_target(
        &mut self,
        target: DeviceId,
        trigger: ReleaseTrigger,
        now_ns: u64,
        out: &mut Vec<Outgoing>,
    ) {
        if let Some(slot) = self.counters.releases.get_mut(trigger.index()) {
            bump(slot);
        }
        self.emit(target, DeskBody::ReleaseAll, self.last_t, now_ns, out);
        if self.forwarded.target() == Some(&target) {
            self.forwarded.retarget(None);
        }
    }

    fn enter(&mut self, target: DeviceId, streams: &Streams) {
        self.forwarded.retarget(Some(target));
        self.target = Some(target);
        self.lock_due = !streams.cursor_targets.contains(&target);
    }

    fn park_or_cursor<S: Shim + ?Sized>(&mut self, shim: &mut S) -> LocalPoint {
        match self.park {
            Some(park) => park,
            None => shim.cursor_location().unwrap_or_default(),
        }
    }

    /// The park point for a crossing (R114), from the route's previous
    /// position on one of this Mac's displays and the movement that left
    /// it; the nearest edge of the cursor's display when unknown.
    fn park_for<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        streams: &Streams,
        route: Option<&Route>,
    ) -> LocalPoint {
        let topology = streams.topology();
        if let Some((from, delta)) = route.and_then(|r| Some((r.from?, r.delta))) {
            if let Some(panel) = topology
                .panels
                .get(from.panel)
                .filter(|p| p.device == self.me)
            {
                if let Some((edge, exit)) = exit_edge(&panel.frame, from.point, delta) {
                    return park_point(&panel.local, panel.local_point(exit), edge);
                }
                let local = panel.local_point(from.point);
                return park_point(&panel.local, local, nearest_edge(&panel.local, local));
            }
        }
        let cursor = shim.cursor_location().unwrap_or_default();
        let display = topology
            .panels
            .iter()
            .find(|p| p.device == self.me && p.local.contains(cursor.x, cursor.y))
            .or_else(|| topology.panels.iter().find(|p| p.device == self.me));
        match display {
            Some(panel) => park_point(&panel.local, cursor, nearest_edge(&panel.local, cursor)),
            None => cursor,
        }
    }

    /// Leaving this Mac (R112), in order: `set_mode(SUPPRESS)`,
    /// `associate(false)`, `warp(park, reassociate=false)`, start the
    /// association check (R70), `cursor_hide` (skipped while another stream
    /// is on this Mac, R145); the caller then forwards. False if the shim
    /// refused to suppress (the restore latch is set): the stream stays
    /// home.
    fn cross_out<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        streams: &Streams,
        route: Option<&Route>,
    ) -> bool {
        let park = self.park_for(shim, streams, route);
        if !self.publish(shim, TapMode::Suppress) {
            return false;
        }
        match shim.associate(false) {
            Ok(()) => self.dissociated = true,
            Err(_) => {
                // Direct evidence that dissociation is not in effect: park
                // by re-warping instead (R115).
                bump(&mut self.counters.shim_errors);
                self.dissociated = false;
                if !self.association.ineffective {
                    self.association.ineffective = true;
                    bump(&mut self.counters.association_ineffective);
                }
            }
        }
        if shim.warp(park, false).is_err() {
            bump(&mut self.counters.shim_errors);
        }
        self.park = Some(park);
        self.association.active = true;
        self.association.strikes = 0;
        if !self.incoming {
            self.hide(shim);
        }
        true
    }

    /// Returning to this Mac (R113), in order (releases on the remote
    /// target were already sent): stop the association check,
    /// `warp(entry, reassociate=false)` (skipped while another stream owns
    /// this Mac's cursor, R145), `associate(true)`, `cursor_show`,
    /// `set_mode(PASS)`.
    fn return_home<S: Shim + ?Sized>(&mut self, shim: &mut S, entry: LocalPoint) {
        self.association.active = false;
        self.association.strikes = 0;
        if !self.incoming && shim.warp(entry, false).is_err() {
            bump(&mut self.counters.shim_errors);
        }
        if shim.associate(true).is_err() {
            bump(&mut self.counters.shim_errors);
        }
        self.dissociated = false;
        if shim.cursor_show().is_err() {
            bump(&mut self.counters.shim_errors);
        }
        self.cursor = CursorVisibility::Shown;
        self.publish(shim, TapMode::Pass);
        self.park = None;
        self.lock_due = false;
    }

    fn hide<S: Shim + ?Sized>(&mut self, shim: &mut S) {
        match shim.cursor_hide() {
            Ok(()) => self.cursor = CursorVisibility::HideRequested,
            Err(crate::shim::ShimError::Cg(_)) => {
                // R69: the request was made; whether it shows is unknown.
                bump(&mut self.counters.shim_errors);
                self.cursor = CursorVisibility::HideRequested;
            }
            Err(_) => bump(&mut self.counters.shim_errors),
        }
    }

    /// R145: while another Mac's stream is on this Mac and this Mac sends,
    /// the cursor belongs to the incoming stream: shown, no association
    /// check, no parking fallback. When it leaves, the cursor is parked and
    /// hidden again and the check resumes.
    fn set_incoming<S: Shim + ?Sized>(&mut self, shim: &mut S, incoming: bool) {
        if incoming == self.incoming {
            return;
        }
        self.incoming = incoming;
        if !self.sending() {
            return;
        }
        if incoming {
            if shim.cursor_show().is_err() {
                bump(&mut self.counters.shim_errors);
            }
            self.cursor = CursorVisibility::Shown;
            self.association.active = false;
            self.association.strikes = 0;
        } else {
            if let Some(park) = self.park {
                if shim.warp(park, false).is_err() {
                    bump(&mut self.counters.shim_errors);
                }
            }
            self.hide(shim);
            self.association.active = true;
            self.association.strikes = 0;
        }
    }

    /// Notices (R54): every escape releases the stream on its target,
    /// returns the cursor home and disarms (R87, R90); `RESTORED` is
    /// acknowledged at the end of the batch, after that processing (R85).
    fn handle_notice<S: Shim + ?Sized>(
        &mut self,
        shim: &mut S,
        streams: &mut Streams,
        notice: Notice,
        arg: u32,
        now_ns: u64,
        out: &mut Vec<Outgoing>,
    ) {
        let kind = match notice {
            Notice::Chord => EscapeKind::Chord(arg),
            Notice::WatchdogExpired => EscapeKind::Watchdog,
            Notice::Overflow => EscapeKind::Overflow,
            Notice::TapDisabledTimeout | Notice::TapDisabledUser => {
                // R135: the lock screen can disable the tap before the lock
                // notification arrives.
                let locked = shim.console().map_or(true, |c| !c.usable());
                if locked {
                    EscapeKind::Locked
                } else {
                    EscapeKind::TapDisabled {
                        by_user: notice == Notice::TapDisabledUser,
                    }
                }
            }
            Notice::TapReenableFailed => EscapeKind::TapReenableFailed,
            Notice::TapThreadExited => EscapeKind::TapThreadExited,
            Notice::Restored => {
                self.disarm(shim, streams, ReleaseTrigger::Escape, now_ns, out);
                self.pending_ack = Some(u64::from(arg));
                return;
            }
            Notice::DisplaysChanged => {
                out.push(Outgoing::DisplaysChanged);
                return;
            }
        };
        let trigger = if kind == EscapeKind::Locked {
            ReleaseTrigger::Suspended
        } else {
            ReleaseTrigger::Escape
        };
        self.disarm(shim, streams, trigger, now_ns, out);
        let resumes = match kind {
            EscapeKind::Chord(_) | EscapeKind::TapReenableFailed | EscapeKind::TapThreadExited => {
                false
            }
            EscapeKind::Locked => true,
            EscapeKind::Watchdog | EscapeKind::Overflow | EscapeKind::TapDisabled { .. } => {
                !self.interruptions.record(now_ns)
            }
        };
        out.push(Outgoing::Escape(Escape { kind, resumes }));
    }
}

#[cfg(test)]
mod tests;
