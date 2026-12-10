//! Per-target admission of desk visitors (ADR 0428; desk-and-displays §5.5,
//! with the liveness rules of §4.6 and the pinned layout of §5.10).
//!
//! Each Mac admits visitors to its own seat: there is no coordinator. A
//! source asks with `Enter`; the target's [`Seat`] runs the checks below in
//! order, and the first failure answers `Refuse{reason}`:
//!
//! 1. **Link.** The `Enter` came on the peer's current link and the peer is
//!    a desk candidate with an entry on this Mac; otherwise
//!    [`Reason::NotMember`].
//! 2. **Path.** When the pair is bound to a desk lane (ADR 0452), the
//!    `Enter` came over that lane; otherwise [`Reason::InterfaceDown`]. Off
//!    a lane, the PeerLink path is direct, or this Mac allows relay;
//!    otherwise [`Reason::RelayPath`]. A lane is never relayed.
//! 3. **Stamps.** The epoch is this Mac's run epoch ([`Reason::StaleEpoch`])
//!    and the layout stamp is this Mac's ([`Reason::StaleGeometry`]).
//! 4. **Grant.** `authorize(peer, Desk(Input))`, or `Desk(PointerPlacement)`
//!    while this Mac is locked, on a fresh `TargetState`; otherwise
//!    [`Reason::NotGranted`]. `authorize` also refuses every input right
//!    while this Mac is paused, stopped or covered (ADR 0426): those are
//!    availability, not the grant, so they fall through to check 5 and are
//!    answered with their own reason ([`Conditions::refuses_rights`]).
//! 5. **Availability.** Available; or locked only, with `pointer_only`
//!    asked and placement accepted. Otherwise the first reason of
//!    [`Conditions::reasons`], Remote control aside (check 6).
//! 6. **Occupancy.** The same source's earlier admission ends as if it had
//!    left, and the new `Enter` goes on; another visitor's admission, or
//!    this Mac's own recent or holding input, is [`Reason::Busy`]; a Muster
//!    Remote host session is [`Reason::RemoteControlled`]. A visitor never
//!    replaces Remote.
//! 7. **Point.** The entry point lies on one of this Mac's live panels;
//!    otherwise [`Reason::StaleGeometry`].
//!
//! On success the seat mints a new generation, and the admission keeps this
//! Mac's panels as they were at `Enter` until it ends: a newer layout applies
//! from the next `Enter`, so the pointer never jumps when someone applies an
//! arrangement (§5.10).
//!
//! An admission ends when its source leaves or releases everything, sends
//! a heartbeat under another generation, falls silent for 1 s, loses its
//! link, enters again, or when this Mac revokes it (Take Back, its own
//! input, the chord, a lost grant or availability). Each end mints a new
//! generation, and the caller releases everything injected for the source
//! ([`Ended`]).
//!
//! Pure: no clock, no I/O. Facts come from the caller: the roster and link
//! state, `authorize`, this Mac's signals and the replica's layout.

use muster_core::DeviceId;
use muster_core::policy::DeskRight;

use crate::doc::Stamp;
use crate::event::{DeskBody, DeskPoint, Epoch, LocalPoint};
use crate::geometry::{Panel, Topology};
use crate::policy::{self, ReadinessState, Suspension};
use crate::source::IDLE_YIELD_NS;

/// An admission with no `Heartbeat` or input carrying its generation for
/// this long ends (§4.6, R120).
pub const SILENCE_NS: u64 = 1_000_000_000;

/// The desk's reason codes, shared by `Status`, `Refuse`, `Leave`,
/// `Revoke`, `ReleaseAll` and the run register; the discriminant is the
/// `muster.desk.v1.Reason` value. Codes, never display text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Reason {
    None = 0,
    Locked = 1,
    Asleep = 2,
    ScreensAsleep = 3,
    NotOnConsole = 4,
    NoDisplays = 5,
    Covered = 6,
    LockedUse = 7,
    Blackout = 8,
    RemoteControlled = 9,
    AdapterDown = 10,
    Preparing = 11,
    Paused = 12,
    Stopped = 13,
    NotGranted = 14,
    RelayPath = 15,
    NotMember = 16,
    Busy = 17,
    StaleGeometry = 18,
    StaleEpoch = 19,
    RateLimited = 20,
    LocalInput = 21,
    Silence = 22,
    Overloaded = 23,
    GrantRevoked = 24,
    Released = 25,
    DisplayChanged = 26,
    Chord = 27,
    SecureInput = 28,
    Interrupted = 29,
    Incompatible = 30,
    /// The pair's desk is bound to an interface whose lane is down (ADR
    /// 0452).
    InterfaceDown = 31,
}

impl Reason {
    /// Every reason, in code order: `ALL[n].code() == n`.
    pub const ALL: [Reason; 32] = [
        Reason::None,
        Reason::Locked,
        Reason::Asleep,
        Reason::ScreensAsleep,
        Reason::NotOnConsole,
        Reason::NoDisplays,
        Reason::Covered,
        Reason::LockedUse,
        Reason::Blackout,
        Reason::RemoteControlled,
        Reason::AdapterDown,
        Reason::Preparing,
        Reason::Paused,
        Reason::Stopped,
        Reason::NotGranted,
        Reason::RelayPath,
        Reason::NotMember,
        Reason::Busy,
        Reason::StaleGeometry,
        Reason::StaleEpoch,
        Reason::RateLimited,
        Reason::LocalInput,
        Reason::Silence,
        Reason::Overloaded,
        Reason::GrantRevoked,
        Reason::Released,
        Reason::DisplayChanged,
        Reason::Chord,
        Reason::SecureInput,
        Reason::Interrupted,
        Reason::Incompatible,
        Reason::InterfaceDown,
    ];

    /// The wire code.
    pub fn code(self) -> u32 {
        self as u32
    }

    /// The reason for a wire code; `None` for a code this version does not
    /// know (a newer peer's), which callers ignore.
    pub fn from_code(code: u32) -> Option<Reason> {
        usize::try_from(code)
            .ok()
            .and_then(|i| Reason::ALL.get(i))
            .copied()
    }
}

/// What this Mac is to a visitor (`Status.availability`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Availability {
    Available,
    /// Locked, and the lock is the only reason: pointer placement only
    /// (R92).
    PointerOnly,
    Unavailable,
}

/// Who holds this Mac's seat (`Status.occupancy`, `Refuse.occupancy`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Occupancy {
    Free,
    /// This Mac's own input, recent or holding something.
    LocalActive,
    /// A visitor's admission.
    Remote,
}

/// The PeerLink path to the peer (`PeerInfo.path`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Path {
    Direct,
    Relay,
}

/// This Mac's state, as the daemon feeds it (§5.8). Every change re-checks
/// the visitor ([`Seat::recheck`]) and publishes a new [`SeatStatus`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Conditions {
    /// The engine's record of lock, sleep, console, screens and displays,
    /// Locked Use, a bound Remote session and adapter failure (R91–R94,
    /// R143, R146).
    pub session: policy::Availability,
    /// The input adapter's readiness (R143). Not ready is
    /// [`Reason::Preparing`] while it starts and [`Reason::AdapterDown`]
    /// otherwise.
    pub adapter: ReadinessState,
    /// The privacy cover is up (`Daemon::covered()`).
    pub covered: bool,
    /// The display blackout is up.
    pub blackout: bool,
    /// A Remote host occupant holds `desktop_occupancy`, from `reserve` on,
    /// before its engine binds.
    pub remote_host: bool,
    /// `DeskPolicy.enabled`: "Share keyboard and mouse on this Mac".
    pub enabled: bool,
    /// The run register's `active`.
    pub run_active: bool,
    /// This Mac accepts cursor placement while locked (R92).
    pub announces_placement: bool,
}

impl Conditions {
    /// Why this Mac is not fully available, in a fixed order: the owner's
    /// and the desk's switches, the covers, Remote control, the adapter,
    /// power and console, and the lock last, so that a list of just
    /// [`Reason::Locked`] means pointer placement only.
    pub fn reasons(&self) -> Vec<Reason> {
        let s = &self.session;
        let adapter_down = s.failed()
            || matches!(
                self.adapter,
                ReadinessState::Stopped | ReadinessState::TimedOut | ReadinessState::Failed(_)
            );
        let preparing = matches!(self.adapter, ReadinessState::Preparing { .. });
        [
            (!self.enabled, Reason::Paused),
            (!self.run_active, Reason::Stopped),
            (self.covered, Reason::Covered),
            (s.locked_use(), Reason::LockedUse),
            (self.blackout, Reason::Blackout),
            (self.remote_controlled(), Reason::RemoteControlled),
            (adapter_down, Reason::AdapterDown),
            (preparing && !adapter_down, Reason::Preparing),
            (s.suspended(Suspension::Sleep), Reason::Asleep),
            (s.suspended(Suspension::Screens), Reason::ScreensAsleep),
            (s.suspended(Suspension::Session), Reason::NotOnConsole),
            (s.suspended(Suspension::Displays), Reason::NoDisplays),
            (s.suspended(Suspension::Lock), Reason::Locked),
        ]
        .into_iter()
        .filter_map(|(on, reason)| on.then_some(reason))
        .collect()
    }

    pub fn availability(&self) -> Availability {
        availability_of(&self.reasons())
    }

    /// Whether a pointer-only visitor may place the cursor here now.
    pub fn accepts_placement(&self) -> bool {
        self.availability() == Availability::PointerOnly && self.announces_placement
    }

    /// The console is locked: a visitor needs `PointerPlacement`, not
    /// `Input`.
    pub fn locked(&self) -> bool {
        self.session.suspended(Suspension::Lock)
    }

    /// A Muster Remote host session holds this Mac (§5.5 check 6).
    pub fn remote_controlled(&self) -> bool {
        self.remote_host || self.session.remote_bound()
    }

    /// The states in which `authorize` refuses every desk input right
    /// whatever the grant (ADR 0426): sharing off, the desk stopped, or a
    /// cover (the privacy cover, Locked Use or the blackout). Each is a
    /// reason of its own in [`Conditions::reasons`].
    pub fn refuses_rights(&self) -> bool {
        !self.enabled
            || !self.run_active
            || self.covered
            || self.session.locked_use()
            || self.blackout
    }

    /// The reasons check 5 answers with: Remote control is check 6's.
    fn admission_reasons(&self) -> Vec<Reason> {
        let mut reasons = self.reasons();
        reasons.retain(|r| *r != Reason::RemoteControlled);
        reasons
    }
}

fn availability_of(reasons: &[Reason]) -> Availability {
    match reasons {
        [] => Availability::Available,
        [Reason::Locked] => Availability::PointerOnly,
        _ => Availability::Unavailable,
    }
}

/// `authorize(peer, Desk(right), fresh TargetState)` for the two rights an
/// `Enter` can need (check 4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Granted {
    pub input: bool,
    pub pointer_placement: bool,
}

impl Granted {
    /// Asks `authorize` for both rights.
    pub fn from_authorize(mut authorize: impl FnMut(DeskRight) -> bool) -> Granted {
        Granted {
            input: authorize(DeskRight::Input),
            pointer_placement: authorize(DeskRight::PointerPlacement),
        }
    }

    fn for_locked(self, locked: bool) -> bool {
        if locked {
            self.pointer_placement
        } else {
            self.input
        }
    }
}

/// This Mac's own stream while it is on this Mac (Home): the seat is busy
/// while it holds anything or was used within the last 1.5 s (§5.6 rule 5).
/// While this Mac sends to another Mac its input does not occupy the seat
/// (R145), and the caller passes `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalUse {
    pub last_input_ns: u64,
    pub holds: bool,
}

impl LocalUse {
    pub fn busy(&self, now_ns: u64) -> bool {
        self.holds || now_ns.saturating_sub(self.last_input_ns) < IDLE_YIELD_NS
    }
}

/// A source's request to enter this Mac (`Enter`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Enter {
    pub request: u64,
    pub epoch: Epoch,
    pub layout: Stamp,
    /// Desk coordinates (R12).
    pub at: DeskPoint,
    pub pointer_only: bool,
}

/// What this Mac knows when an `Enter` arrives.
#[derive(Clone, Copy, Debug)]
pub struct Facts<'a> {
    /// The authenticated connection peer.
    pub peer: DeviceId,
    /// The `link_nonce` of the control stream the `Enter` came on.
    pub link: u64,
    /// That link is the peer's current one (§4.6).
    pub link_current: bool,
    /// The peer is a desk candidate in the signed roster (§5.1).
    pub candidate: bool,
    /// This Mac holds an entry for the peer.
    pub entry: bool,
    /// The PeerLink path to the peer; ignored on a lane.
    pub path: Path,
    /// `DeskPolicy.allow_relay`.
    pub allow_relay: bool,
    /// The pair is bound to a desk lane (ADR 0452): an explicit binding at
    /// either end, or one learned over Thunderbolt.
    pub lane_required: bool,
    /// The link the `Enter` came on runs over a desk lane.
    pub on_lane: bool,
    /// The run register's epoch.
    pub run_epoch: Epoch,
    /// The replica's layout stamp.
    pub layout: Stamp,
    /// The replica's effective topology; this Mac's panels in it are live.
    pub topology: &'a Topology,
    pub granted: Granted,
    pub conditions: &'a Conditions,
    pub local: Option<LocalUse>,
    pub now_ns: u64,
}

/// The answer to an `Enter`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Admit {
        request: u64,
        generation: u64,
        pointer_only: bool,
    },
    Refuse {
        request: u64,
        reason: Reason,
        occupancy: Occupancy,
    },
}

/// What [`Seat::enter`] decided.
#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    /// The same source's earlier admission, ended by this `Enter` (check 6)
    /// whatever the answer.
    pub replaced: Option<Ended>,
    pub answer: Answer,
}

/// Why an admission ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EndCause {
    /// The source's `Leave`.
    Left(Reason),
    /// The source's `ReleaseAll`: every exit of a source sends one (§5.4).
    ReleasedAll(Reason),
    /// A heartbeat under another generation (§4.6).
    StaleHeartbeat,
    /// The control stream ended or its slot was replaced (§4.6).
    LinkEnded,
    /// The same source entered again (§5.5 check 6).
    Replaced,
    /// This Mac ended it; the source is told with `Revoke`.
    Revoked(Reason),
}

/// An admission that ended. The caller releases everything injected for
/// `source` (`release_all`), clears the desk occupant, publishes `Status`,
/// and sends `Revoke{generation, reason}` when [`Ended::revoke`] says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ended {
    pub source: DeviceId,
    /// The generation the admission had.
    pub generation: u64,
    pub link: u64,
    pub pointer_only: bool,
    pub cause: EndCause,
}

impl Ended {
    /// The `Revoke` reason, when this Mac ended the admission.
    pub fn revoke(&self) -> Option<Reason> {
        match self.cause {
            EndCause::Revoked(reason) => Some(reason),
            _ => None,
        }
    }
}

/// What a visitor's input may do here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// A full admission: the target engine validates and injects it.
    Inject,
    /// Motion of a pointer-only admission: placement only (R92).
    Pointer,
    /// Nothing to inject (a keepalive or a release under a pointer-only
    /// admission, which holds nothing).
    Ignore,
    /// A key, button, scroll or lock change under a pointer-only admission:
    /// a protocol violation, and the caller revokes the visitor
    /// ([`Reason::Locked`]).
    Violation,
}

/// The current admission.
#[derive(Clone, Debug, PartialEq)]
pub struct Visitor {
    source: DeviceId,
    generation: u64,
    link: u64,
    pointer_only: bool,
    layout: Stamp,
    panels: Vec<Panel>,
    heard_ns: u64,
    confirmed: bool,
}

impl Visitor {
    pub fn source(&self) -> DeviceId {
        self.source
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn link(&self) -> u64 {
        self.link
    }

    pub fn pointer_only(&self) -> bool {
        self.pointer_only
    }

    /// The layout revision the admission was made under.
    pub fn layout(&self) -> Stamp {
        self.layout
    }

    /// This Mac's panels as they were at `Enter`: the target converts the
    /// visitor's points with these (§5.10), at most a document's worth.
    pub fn panels(&self) -> &[Panel] {
        &self.panels
    }

    /// The local point for a desk point, on the pinned panels.
    pub fn local_point(&self, at: DeskPoint) -> Option<LocalPoint> {
        local_on(&self.panels, at)
    }

    /// Whether a source frame carrying this generation has arrived since
    /// the admission (the source has seen the `Admit`).
    pub fn confirmed(&self) -> bool {
        self.confirmed
    }

    /// What one of the visitor's events may do (§6.4: a locked target
    /// admits placement only, and anything else revokes the visitor).
    pub fn screen(&self, body: &DeskBody) -> Screen {
        if !self.pointer_only {
            return Screen::Inject;
        }
        match body {
            DeskBody::Motion { .. } => Screen::Pointer,
            DeskBody::Held | DeskBody::ReleaseAll => Screen::Ignore,
            DeskBody::Button { .. }
            | DeskBody::Scroll { .. }
            | DeskBody::Key { .. }
            | DeskBody::Lock { .. } => Screen::Violation,
        }
    }

    fn matches(&self, peer: &DeviceId, link: u64) -> bool {
        self.source == *peer && self.link == link
    }
}

/// What this Mac publishes in `Status` (with the per-peer rights).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeatStatus {
    pub availability: Availability,
    pub reasons: Vec<Reason>,
    pub occupancy: Occupancy,
    pub accepts_placement: bool,
}

/// This Mac's seat: who is admitted, under which generation.
#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    me: DeviceId,
    /// The last generation minted; monotonic per daemon run.
    generation: u64,
    visitor: Option<Visitor>,
}

impl Seat {
    pub fn new(me: DeviceId) -> Seat {
        Seat {
            me,
            generation: 0,
            visitor: None,
        }
    }

    pub fn me(&self) -> DeviceId {
        self.me
    }

    /// The last generation minted: every admission and every end mints one.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn visitor(&self) -> Option<&Visitor> {
        self.visitor.as_ref()
    }

    pub fn occupancy(&self, local: Option<LocalUse>, now_ns: u64) -> Occupancy {
        if self.visitor.is_some() {
            Occupancy::Remote
        } else if local.is_some_and(|l| l.busy(now_ns)) {
            Occupancy::LocalActive
        } else {
            Occupancy::Free
        }
    }

    pub fn status(
        &self,
        conditions: &Conditions,
        local: Option<LocalUse>,
        now_ns: u64,
    ) -> SeatStatus {
        let reasons = conditions.reasons();
        SeatStatus {
            availability: availability_of(&reasons),
            accepts_placement: conditions.accepts_placement(),
            reasons,
            occupancy: self.occupancy(local, now_ns),
        }
    }

    /// Answers an `Enter` with the checks in the module's order. A refusal
    /// changes nothing, except that an earlier admission of the same source
    /// has already ended at check 6.
    pub fn enter(&mut self, facts: &Facts<'_>, enter: &Enter) -> Decision {
        let mut replaced = None;
        let answer = match self.check(facts, enter, &mut replaced) {
            Ok(pointer_only) => {
                let generation = self.mint();
                let panels: Vec<Panel> = own_panels(facts.topology, &self.me);
                self.visitor = Some(Visitor {
                    source: facts.peer,
                    generation,
                    link: facts.link,
                    pointer_only,
                    layout: enter.layout,
                    panels,
                    heard_ns: facts.now_ns,
                    confirmed: false,
                });
                Answer::Admit {
                    request: enter.request,
                    generation,
                    pointer_only,
                }
            }
            Err(reason) => Answer::Refuse {
                request: enter.request,
                reason,
                occupancy: self.occupancy(facts.local, facts.now_ns),
            },
        };
        Decision { replaced, answer }
    }

    /// Checks 1–7; `Ok(pointer_only)` admits.
    fn check(
        &mut self,
        facts: &Facts<'_>,
        enter: &Enter,
        replaced: &mut Option<Ended>,
    ) -> Result<bool, Reason> {
        let conditions = facts.conditions;
        // 1. Link.
        if !facts.link_current || !facts.candidate || !facts.entry || facts.peer == self.me {
            return Err(Reason::NotMember);
        }
        // 2. Path.
        if facts.lane_required && !facts.on_lane {
            return Err(Reason::InterfaceDown);
        }
        if !facts.on_lane && facts.path == Path::Relay && !facts.allow_relay {
            return Err(Reason::RelayPath);
        }
        // 3. Stamps.
        if enter.epoch != facts.run_epoch {
            return Err(Reason::StaleEpoch);
        }
        if enter.layout != facts.layout {
            return Err(Reason::StaleGeometry);
        }
        // 4. Grant. A refusal the state explains is check 5's.
        if !facts.granted.for_locked(conditions.locked()) && !conditions.refuses_rights() {
            return Err(Reason::NotGranted);
        }
        // 5. Availability.
        let pointer_only = match conditions.admission_reasons().as_slice() {
            [] => enter.pointer_only,
            [Reason::Locked] if enter.pointer_only && conditions.announces_placement => true,
            [first, ..] => return Err(*first),
        };
        // 6. Occupancy.
        if let Some(visitor) = &self.visitor {
            if visitor.source != facts.peer {
                return Err(Reason::Busy);
            }
            *replaced = self.end(EndCause::Replaced);
        }
        if facts.local.is_some_and(|l| l.busy(facts.now_ns)) {
            return Err(Reason::Busy);
        }
        if conditions.remote_controlled() {
            return Err(Reason::RemoteControlled);
        }
        // 7. Point.
        if local_on(&own_panels(facts.topology, &self.me), enter.at).is_none() {
            return Err(Reason::StaleGeometry);
        }
        Ok(pointer_only)
    }

    /// A `Heartbeat` from `peer` on `link` under `generation`. The admitted
    /// generation keeps the admission alive; another one ends it as a
    /// `Leave` (§4.6). Generation 0 before the source has confirmed the
    /// admission is a heartbeat sent while it was still entering, before the
    /// `Admit` reached it: it is ignored, and keeps nothing alive.
    pub fn heartbeat(
        &mut self,
        peer: &DeviceId,
        link: u64,
        generation: u64,
        now_ns: u64,
    ) -> Option<Ended> {
        let visitor = self.visitor.as_mut()?;
        if !visitor.matches(peer, link) {
            return None;
        }
        if generation == visitor.generation {
            visitor.heard_ns = now_ns;
            visitor.confirmed = true;
            return None;
        }
        if generation == 0 && !visitor.confirmed {
            return None;
        }
        self.end(EndCause::StaleHeartbeat)
    }

    /// An `InputBatch` from `peer` on `link` under `generation`: true if it
    /// belongs to the admission, which it keeps alive. Input under another
    /// generation keeps nothing alive; the target engine drops it.
    pub fn input(&mut self, peer: &DeviceId, link: u64, generation: u64, now_ns: u64) -> bool {
        match self.visitor.as_mut() {
            Some(v) if v.matches(peer, link) && v.generation == generation => {
                v.heard_ns = now_ns;
                v.confirmed = true;
                true
            }
            _ => false,
        }
    }

    /// The source's `Leave` for `generation`.
    pub fn leave(
        &mut self,
        peer: &DeviceId,
        link: u64,
        generation: u64,
        reason: Reason,
    ) -> Option<Ended> {
        self.end_matching(peer, link, generation, EndCause::Left(reason))
    }

    /// The source's `ReleaseAll` for `generation`. It ends the admission
    /// like a `Leave` (§5.3): every exit of a source sends one first.
    pub fn release_all(
        &mut self,
        peer: &DeviceId,
        link: u64,
        generation: u64,
        reason: Reason,
    ) -> Option<Ended> {
        self.end_matching(peer, link, generation, EndCause::ReleasedAll(reason))
    }

    /// The peer's control stream `link` ended, or a new `Hello{CONTROL}`
    /// replaced its slot (§4.6): no admission survives its link.
    pub fn link_ended(&mut self, peer: &DeviceId, link: u64) -> Option<Ended> {
        if self.visitor.as_ref()?.matches(peer, link) {
            self.end(EndCause::LinkEnded)
        } else {
            None
        }
    }

    /// The silence rule: no `Heartbeat` or input under the admitted
    /// generation for 1 s ends the admission whether or not anything is
    /// held (§4.6, §5.7).
    pub fn tick(&mut self, now_ns: u64) -> Option<Ended> {
        let visitor = self.visitor.as_ref()?;
        if now_ns.saturating_sub(visitor.heard_ns) >= SILENCE_NS {
            self.end(EndCause::Revoked(Reason::Silence))
        } else {
            None
        }
    }

    /// This Mac ends the admission and tells the source: its own input while
    /// Home ([`Reason::LocalInput`]), the chord, Pause, a Remote takeover,
    /// a display change, a pointer-only violation ([`Reason::Locked`]).
    pub fn revoke(&mut self, reason: Reason) -> Option<Ended> {
        self.visitor.as_ref()?;
        self.end(EndCause::Revoked(reason))
    }

    /// Take Back (`DeskRequest.release`, §5.6 rule 7): the visitor's input
    /// is released and it is told [`Reason::Released`]. Sharing stays on.
    pub fn take_back(&mut self) -> Option<Ended> {
        self.revoke(Reason::Released)
    }

    /// Re-checks the admission after this Mac's state or the visitor's
    /// grant changed (§5.8, §6.7). A full admission needs this Mac
    /// available and `Input`; a pointer-only one needs it available, or
    /// locked and accepting placement, and the right for the lock state.
    /// Otherwise it is revoked with the first reason, or
    /// [`Reason::GrantRevoked`].
    pub fn recheck(&mut self, conditions: &Conditions, granted: Granted) -> Option<Ended> {
        let visitor = self.visitor.as_ref()?;
        let reasons = conditions.reasons();
        let fits = match reasons.as_slice() {
            [] => true,
            [Reason::Locked] => visitor.pointer_only && conditions.announces_placement,
            _ => false,
        };
        if !fits {
            return self.end(EndCause::Revoked(
                reasons.first().copied().unwrap_or(Reason::None),
            ));
        }
        if !granted.for_locked(conditions.locked()) {
            return self.end(EndCause::Revoked(Reason::GrantRevoked));
        }
        None
    }

    fn end_matching(
        &mut self,
        peer: &DeviceId,
        link: u64,
        generation: u64,
        cause: EndCause,
    ) -> Option<Ended> {
        let visitor = self.visitor.as_ref()?;
        if visitor.matches(peer, link) && visitor.generation == generation {
            self.end(cause)
        } else {
            None
        }
    }

    fn end(&mut self, cause: EndCause) -> Option<Ended> {
        let visitor = self.visitor.take()?;
        self.mint();
        Some(Ended {
            source: visitor.source,
            generation: visitor.generation,
            link: visitor.link,
            pointer_only: visitor.pointer_only,
            cause,
        })
    }

    fn mint(&mut self) -> u64 {
        self.generation = self.generation.saturating_add(1);
        self.generation
    }
}

fn own_panels(topology: &Topology, me: &DeviceId) -> Vec<Panel> {
    topology
        .panels
        .iter()
        .filter(|p| p.device == *me)
        .cloned()
        .collect()
}

/// The local point of desk point `at` on the panel whose frame contains it,
/// if that point lies in the panel's local bounds.
fn local_on(panels: &[Panel], at: DeskPoint) -> Option<LocalPoint> {
    panels.iter().find_map(|panel| {
        if !panel.frame.contains(at.x, at.y) {
            return None;
        }
        let local = panel.local_point(at);
        panel.local.contains(local.x, local.y).then_some(local)
    })
}

#[cfg(test)]
mod tests;
