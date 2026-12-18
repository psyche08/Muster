//! The pure half of this Mac's capture bridge (ADR 0017, S9 part 3): which
//! Macs this Mac's own keyboard and pointer may cross into, the holds that
//! keep it from one, and the events held at the edge while an `Enter`
//! waits for its answer. No I/O: the desk engine ([`super::engine`]) feeds
//! it facts and gives what it returns to the input adapter.
//!
//! **View.** The source engine on the engine thread routes this Mac's
//! input over a desk topology (muster-desk `Streams`). The desk engine
//! decides what that topology is ([`classify`]): the layout the crossing
//! entered under (§5.10), without the panels of the Macs a crossing cannot
//! enter ("walls", where a moving pointer stops), with the sharing members
//! that make the rest destinations, offline Macs to skip, pointer sources
//! and cursor targets (R91-R93).
//!
//! **Holds.** A refused or unanswered `Enter` walls its target for
//! [`REFUSAL_HOLD`], and a link lost under a crossing walls its target for
//! [`RESUME_WALL`] (§4.6 step 5): the push stops at its edge instead of
//! skipping past it to the next Mac. A new `Status` from the target lifts
//! either; a new layout or run lifts a refusal hold.
//!
//! **Pending.** Between this Mac's crossing and the target's `Admit`, the
//! events wait in a bounded queue (R32) and are stamped only once the
//! target has minted the generation (§5.4).

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use muster_core::DeviceId;
use muster_desk::admission::{Availability, Conditions, Occupancy, Reason};
use muster_desk::event::{Delta, DeskBody, DeskEvent, DeskPoint, Epoch, SourceTime};
use muster_desk::policy::{InputCapabilities, MacState, Member, ReadinessState};
use muster_desk::rate::{Enqueued, OutboundQueue};
use muster_desk::wire::{self, PeerStatus};
use muster_desk::{Stamp, Topology};
use muster_proto::Message;

/// How long a refused or unanswered `Enter` keeps its target a wall,
/// unless the target's next `Status`, a new layout or a new run lifts it
/// first.
pub(crate) const REFUSAL_HOLD: Duration = Duration::from_secs(2);
/// How long a link lost under a crossing keeps its target a wall, unless
/// the target links again and sends its `Status` first (§4.6 step 5). It
/// replaces archived ADR 0428's ten-second resume window.
pub(crate) const RESUME_WALL: Duration = Duration::from_secs(10);

/// What the desk engine gives the source engine to route over.
#[derive(Clone, Debug, PartialEq)]
pub struct CaptureView {
    /// The layout the view is pinned to (§5.10).
    pub stamp: Stamp,
    /// That layout without the walls' panels.
    pub topology: Topology,
    /// This Mac and every Mac on the layout that is not a wall, as the
    /// sharing policy sees it: `apply_members` makes the destinations,
    /// the offline Macs, the pointer sources and the cursor targets.
    pub members: Vec<Member>,
    /// The Macs whose panels were removed.
    pub walls: BTreeSet<DeviceId>,
}

impl CaptureView {
    pub fn member(&self, device: &DeviceId) -> Option<&Member> {
        self.members.iter().find(|m| m.device == *device)
    }

    /// `device` is a locked Mac that accepts cursor placement (R92).
    pub fn cursor_target(&self, device: &DeviceId) -> bool {
        self.member(device)
            .is_some_and(|m| m.pointer_only() && m.placement)
    }

    /// `device` routes its plain motion only (R93).
    pub fn pointer_source(&self, device: &DeviceId) -> bool {
        self.member(device).is_some_and(Member::pointer_only)
    }
}

/// What the desk engine knows of one Mac on the layout.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PeerFacts {
    pub device: DeviceId,
    /// This Mac's owner holds an entry for it.
    pub entry: bool,
    /// It is a desk candidate in the roster.
    pub candidate: bool,
    /// It took `desk.v1` and dropped it (§4.1).
    pub incompatible: bool,
    /// This Mac's link to it is up.
    pub linked_out: bool,
    /// Its last `Status` on that link.
    pub status: Option<PeerStatus>,
    /// The path to it is direct, or it allows a relayed one.
    pub relay_ok: bool,
    /// This Mac is the source its seat admitted: a `REMOTE` occupancy is
    /// this Mac's own.
    pub admitted_here: bool,
    /// It admitted this Mac pointer-only although its `Status` did not
    /// offer placement: a cursor target until its next `Status`, so that
    /// the source engine places rather than moves (§5.4).
    pub pointing_here: bool,
}

/// This Mac as a sharing member, from its own conditions whatever its
/// sharing switch and the run register say: those arm and disarm the desk
/// themselves ([`muster_desk::policy::Sharing`]).
pub(crate) fn own_member(me: DeviceId, own: &Conditions) -> Member {
    let switched_on = Conditions {
        enabled: true,
        run_active: true,
        ..*own
    };
    Member {
        device: me,
        state: mac_state(switched_on.availability()),
        ready: matches!(own.adapter, ReadinessState::Ready(_)),
        connected: true,
        // Placement and Locked Use are S10's (R92, R94).
        placement: false,
    }
}

fn mac_state(availability: Availability) -> MacState {
    match availability {
        Availability::Available => MacState::Available,
        Availability::PointerOnly => MacState::PointerOnly,
        Availability::Unavailable => MacState::Unavailable,
    }
}

/// Whether `peer` is a wall by what it is (walls a-g); holds are the
/// caller's.
fn wall(peer: &PeerFacts) -> bool {
    // (a) and (b).
    if !peer.entry || !peer.candidate || peer.incompatible {
        return true;
    }
    // (g): a relayed path the target does not allow.
    if !peer.relay_ok {
        return true;
    }
    let Some(status) = &peer.status else {
        // (c): linked, and its seat has not said what it is yet. An
        // unlinked Mac is offline, not a wall.
        return peer.linked_out;
    };
    // (d): its seat is known to be busy (§5.2).
    let busy = match status.occupancy {
        Occupancy::Free => false,
        Occupancy::LocalActive => true,
        Occupancy::Remote => !peer.admitted_here,
    };
    // (e): it would admit this Mac but for the grant. A seat whose state
    // refuses every right (sharing off, the desk stopped, a cover, the
    // lock) reports no input right either; that Mac is offline (§5.8), not
    // a wall.
    let ungranted = status.availability == Availability::Available && !status.rights.input;
    // (f): a Remote viewer controls it: pointers stop at its edges
    // (menu-bar-ui §4.2), although it is unavailable.
    let remote = status.reasons.contains(&Reason::RemoteControlled);
    busy || ungranted || remote
}

/// The view of the desk for this Mac's source engine: `pinned` is the
/// layout at `stamp` (the one the current crossing entered under or, at
/// Home, the latest), `current` the Mac a crossing is entering or on.
/// Walls lose their panels. This Mac's own panels and `current`'s are
/// never removed: the source engine would end a stream whose panel
/// disappeared.
#[allow(clippy::too_many_arguments)]
pub(crate) fn classify(
    me: DeviceId,
    pinned: &Topology,
    stamp: Stamp,
    own: &Conditions,
    peers: &[PeerFacts],
    holds: &Holds,
    current: Option<DeviceId>,
    now: Instant,
) -> CaptureView {
    let held = holds.walls(now);
    let mut walls = BTreeSet::new();
    let mut members = vec![own_member(me, own)];
    for peer in peers {
        if peer.device == me {
            continue;
        }
        let walled = wall(peer) || held.contains(&peer.device);
        if walled && current != Some(peer.device) {
            walls.insert(peer.device);
            continue;
        }
        let (state, placement) = match &peer.status {
            _ if peer.pointing_here => (MacState::PointerOnly, true),
            Some(status) => (mac_state(status.availability), status.accepts_placement),
            None => (MacState::Unavailable, false),
        };
        members.push(Member {
            device: peer.device,
            state,
            ready: true,
            connected: peer.linked_out,
            placement,
        });
    }
    let topology = Topology::new(
        pinned
            .panels
            .iter()
            .filter(|p| !walls.contains(&p.device))
            .cloned()
            .collect(),
    );
    CaptureView {
        stamp,
        topology,
        members,
        walls,
    }
}

// ---------------------------------------------------------------------------
// Holds
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoldKind {
    /// A refused or unanswered `Enter`.
    Refusal,
    /// A link lost under a crossing.
    ResumeWall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Hold {
    kind: HoldKind,
    until: Instant,
}

/// The Macs a crossing may not enter for a while.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Holds {
    held: BTreeMap<DeviceId, Hold>,
    /// The layout and run the refusal holds were taken under.
    basis: Option<(Stamp, Epoch)>,
}

impl Holds {
    /// `target` refused this Mac's `Enter`.
    pub(crate) fn refused(&mut self, target: DeviceId, now: Instant) {
        self.hold(target, HoldKind::Refusal, now + REFUSAL_HOLD);
    }

    /// `target` did not answer this Mac's `Enter` in time, which counts as
    /// a refusal (§4.6).
    pub(crate) fn timed_out(&mut self, target: DeviceId, now: Instant) {
        self.hold(target, HoldKind::Refusal, now + REFUSAL_HOLD);
    }

    /// This Mac's link to `target` ended while a crossing entered it or was
    /// on it (§4.6 step 5).
    pub(crate) fn link_lost(&mut self, target: DeviceId, now: Instant) {
        self.hold(target, HoldKind::ResumeWall, now + RESUME_WALL);
    }

    /// The longer hold wins.
    fn hold(&mut self, target: DeviceId, kind: HoldKind, until: Instant) {
        let next = Hold { kind, until };
        let kept = self.held.entry(target).or_insert(next);
        if kept.until < until {
            *kept = next;
        }
    }

    /// A `Status` from `peer`. It arrives only over a link that is up, so
    /// it lifts a resume wall (the Mac linked again) as it lifts a refusal
    /// hold (its seat said what it is now).
    pub(crate) fn status(&mut self, peer: &DeviceId) {
        self.held.remove(peer);
    }

    /// The layout and run now: a new one lifts every refusal hold, which
    /// may have answered the old one.
    pub(crate) fn basis(&mut self, stamp: Stamp, epoch: Epoch) {
        if self.basis == Some((stamp, epoch)) {
            return;
        }
        if self.basis.is_some() {
            self.held.retain(|_, h| h.kind != HoldKind::Refusal);
        }
        self.basis = Some((stamp, epoch));
    }

    /// Forgets the holds that ran out.
    pub(crate) fn expire(&mut self, now: Instant) {
        self.held.retain(|_, h| h.until > now);
    }

    /// The Macs held at `now`.
    pub(crate) fn walls(&self, now: Instant) -> BTreeSet<DeviceId> {
        self.held
            .iter()
            .filter(|(_, h)| h.until > now)
            .map(|(device, _)| *device)
            .collect()
    }

    /// The Macs held at `now` because their link was lost under a crossing:
    /// walls until they link again and send their `Status`.
    pub(crate) fn resume_walls(&self, now: Instant) -> BTreeSet<DeviceId> {
        self.held
            .iter()
            .filter(|(_, h)| h.until > now && h.kind == HoldKind::ResumeWall)
            .map(|(device, _)| *device)
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Pending
// ---------------------------------------------------------------------------

/// The sequence that marks a placement whose source time is not known yet;
/// captured input is stored with [`STAMPED`]. The real sequence is given
/// when the target admits (§5.4).
const UNSTAMPED: u64 = 0;
const STAMPED: u64 = 1;

/// The events of a crossing waiting for the target's answer: at most 256
/// events or 256 KiB, motion coalesced first; a discrete event that does
/// not fit resets the queue (R32).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pending {
    queue: OutboundQueue,
    epoch: Epoch,
}

impl Pending {
    pub(crate) fn new(epoch: Epoch) -> Pending {
        Pending {
            queue: OutboundQueue::new(),
            epoch,
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.queue.len()
    }

    /// One captured event. Its epoch, generation and sequence are the
    /// source engine's and mean nothing to the target; they are replaced.
    pub(crate) fn input(&mut self, mut event: DeskEvent) -> Enqueued {
        event.epoch = self.epoch;
        event.generation = 0;
        event.sequence = STAMPED;
        self.push(event)
    }

    /// A cursor placement (R92): a motion to `at` without a delta.
    pub(crate) fn place(&mut self, at: DeskPoint) -> Enqueued {
        self.push(DeskEvent {
            epoch: self.epoch,
            generation: 0,
            sequence: UNSTAMPED,
            t_source: SourceTime(0),
            body: DeskBody::Motion {
                at,
                delta: Delta::ZERO,
            },
        })
    }

    fn push(&mut self, event: DeskEvent) -> Enqueued {
        let size = encoded_len(&event);
        self.queue.push(event, size)
    }

    /// The events in order, stamped for the admission: `generation`, the
    /// run's `epoch`, sequences from 1. A placement takes the source time
    /// of the last input before it, or else `last_t`. A pointer-only
    /// admission keeps motion only (R92); the second value counts what it
    /// dropped.
    pub(crate) fn admit(
        mut self,
        generation: u64,
        epoch: Epoch,
        pointer_only: bool,
        last_t: SourceTime,
    ) -> (Vec<DeskEvent>, u64) {
        let mut events = Vec::with_capacity(self.queue.len());
        let mut dropped = 0;
        let mut latest = None;
        while let Some(outbound) = self.queue.pop() {
            let mut event = outbound.event;
            if event.sequence == STAMPED {
                latest = Some(event.t_source);
            } else {
                event.t_source = latest.unwrap_or(last_t);
            }
            if pointer_only && !matches!(event.body, DeskBody::Motion { .. }) {
                dropped += 1;
                continue;
            }
            event.epoch = epoch;
            event.generation = generation;
            event.sequence = u64::try_from(events.len()).unwrap_or(u64::MAX) + 1;
            events.push(event);
        }
        (events, dropped)
    }
}

/// The size of `event` on the input stream; one that does not convert is
/// dropped there and counts as nothing here.
fn encoded_len(event: &DeskEvent) -> usize {
    wire::event_to_wire(event).map_or(0, |e| e.encoded_len())
}

/// This Mac's own use of its keyboard and mouse at home, as the source
/// engine sees it (R151): how long ago its input last routed to this Mac,
/// if it did, and whether it holds a key or button now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LocalSample {
    pub age_ns: Option<u64>,
    pub holds: bool,
}

/// What the input adapter answered an arm or a disarm with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CaptureAck {
    /// Capture is armed for this run epoch.
    Armed {
        epoch: Epoch,
    },
    /// Not armed: this Mac cannot send its pointer (R103, R105), with what
    /// the adapter measured, if anything.
    NotArmed {
        caps: Option<InputCapabilities>,
    },
    Disarmed,
}

#[cfg(test)]
mod tests {
    use muster_desk::event::{KeyCode, KeyboardType, LayoutClass, Locks, Modifiers};
    use muster_desk::policy::{self, Availability as Session, Suspension};
    use muster_desk::rate::MAX_PENDING_EVENTS;
    use muster_desk::wire::Rights;
    use muster_desk::{Panel, Rect, Streams};

    use super::*;

    const ME: DeviceId = DeviceId([1; 32]);
    const MAC_B: DeviceId = DeviceId([2; 32]);
    const MAC_C: DeviceId = DeviceId([3; 32]);
    const MAC_D: DeviceId = DeviceId([4; 32]);
    const MAC_E: DeviceId = DeviceId([5; 32]);
    const MAC_F: DeviceId = DeviceId([6; 32]);
    const MAC_G: DeviceId = DeviceId([7; 32]);
    const MAC_H: DeviceId = DeviceId([8; 32]);
    const MAC_I: DeviceId = DeviceId([9; 32]);
    const MAC_J: DeviceId = DeviceId([10; 32]);

    fn own() -> Conditions {
        Conditions {
            adapter: ReadinessState::Ready(InputCapabilities {
                capture_keyboard: true,
                capture_pointer: true,
                suppress: true,
                inject: true,
                restart_required: false,
            }),
            enabled: true,
            run_active: true,
            ..Conditions::default()
        }
    }

    /// One 100 × 100 panel per Mac, left to right in `devices` order.
    fn desk(devices: &[DeviceId]) -> Topology {
        Topology::new(
            devices
                .iter()
                .enumerate()
                .map(|(i, device)| Panel {
                    id: Panel::id_for(device, "display"),
                    device: *device,
                    name: String::new(),
                    local: Rect::new(0.0, 0.0, 100.0, 100.0),
                    frame: Rect::new(100.0 * i as f64, 0.0, 100.0, 100.0),
                })
                .collect(),
        )
    }

    fn status(availability: Availability, reasons: &[Reason]) -> PeerStatus {
        PeerStatus {
            availability,
            reasons: reasons.to_vec(),
            occupancy: Occupancy::Free,
            // A seat that refuses for its state grants no input either.
            rights: Rights {
                input: availability == Availability::Available,
                clipboard: false,
                displays: false,
                relay: true,
            },
            accepts_placement: false,
        }
    }

    /// A Mac with an entry, linked, available, its seat free.
    fn peer(device: DeviceId) -> PeerFacts {
        PeerFacts {
            device,
            entry: true,
            candidate: true,
            incompatible: false,
            linked_out: true,
            status: Some(status(Availability::Available, &[])),
            relay_ok: true,
            admitted_here: false,
            pointing_here: false,
        }
    }

    fn view(peers: &[PeerFacts], holds: &Holds, current: Option<DeviceId>) -> CaptureView {
        let mut devices = vec![ME];
        devices.extend(peers.iter().map(|p| p.device));
        classify(
            ME,
            &desk(&devices),
            Stamp::ZERO,
            &own(),
            peers,
            holds,
            current,
            Instant::now(),
        )
    }

    fn devices(topology: &Topology) -> BTreeSet<DeviceId> {
        topology.panels.iter().map(|p| p.device).collect()
    }

    /// The arbitration the engine thread builds from the view.
    fn streams(view: &CaptureView) -> Streams {
        let mut streams = Streams::new(view.topology.clone());
        policy::apply_members(&mut streams, &view.members);
        streams
    }

    fn with(device: DeviceId, change: impl FnOnce(&mut PeerStatus)) -> PeerFacts {
        let mut facts = peer(device);
        if let Some(status) = facts.status.as_mut() {
            change(status);
        }
        facts
    }

    #[test]
    fn classify_busy_remote_controlled_ungranted_relay_and_unknown_are_walls() {
        let local = with(MAC_B, |s| s.occupancy = Occupancy::LocalActive);
        let someone_else = with(MAC_C, |s| s.occupancy = Occupancy::Remote);
        let ungranted = with(MAC_D, |s| s.rights.input = false);
        let remote = PeerFacts {
            status: Some(status(
                Availability::Unavailable,
                &[Reason::RemoteControlled],
            )),
            ..peer(MAC_E)
        };
        let relayed = PeerFacts {
            relay_ok: false,
            ..peer(MAC_F)
        };
        let unknown = PeerFacts {
            status: None,
            ..peer(MAC_G)
        };
        let no_entry = PeerFacts {
            entry: false,
            ..peer(MAC_H)
        };
        let incompatible = PeerFacts {
            incompatible: true,
            ..peer(MAC_I)
        };
        // This Mac's own admission there is no wall.
        let mine = PeerFacts {
            admitted_here: true,
            ..with(MAC_J, |s| s.occupancy = Occupancy::Remote)
        };
        let peers = [
            local,
            someone_else,
            ungranted,
            remote,
            relayed,
            unknown,
            no_entry,
            incompatible,
            mine,
        ];
        let view = view(&peers, &Holds::default(), None);
        let walls: BTreeSet<DeviceId> =
            [MAC_B, MAC_C, MAC_D, MAC_E, MAC_F, MAC_G, MAC_H, MAC_I].into();
        assert_eq!(view.walls, walls);
        assert_eq!(devices(&view.topology), [ME, MAC_J].into());
        let members: Vec<DeviceId> = view.members.iter().map(|m| m.device).collect();
        assert_eq!(members, [ME, MAC_J]);
        assert_eq!(view.stamp, Stamp::ZERO);
    }

    #[test]
    fn classify_unavailable_paused_stopped_and_unlinked_are_offline_members() {
        let paused = PeerFacts {
            status: Some(status(Availability::Unavailable, &[Reason::Paused])),
            ..peer(MAC_B)
        };
        let stopped = PeerFacts {
            status: Some(status(Availability::Unavailable, &[Reason::Stopped])),
            ..peer(MAC_C)
        };
        let unlinked = PeerFacts {
            linked_out: false,
            status: None,
            ..peer(MAC_D)
        };
        let view = view(
            &[paused, stopped, unlinked, peer(MAC_E)],
            &Holds::default(),
            None,
        );
        assert!(view.walls.is_empty());
        assert_eq!(
            devices(&view.topology),
            [ME, MAC_B, MAC_C, MAC_D, MAC_E].into()
        );
        // Skipped, as an offline Mac is (§5.8, R91); this Mac never is.
        assert_eq!(streams(&view).offline, [MAC_B, MAC_C, MAC_D].into());
        assert!(view.member(&MAC_D).is_some_and(|m| !m.connected));
        assert!(policy::can_share(&view.members));
    }

    #[test]
    fn classify_pointer_only_with_placement_is_cursor_target() {
        let placing = PeerFacts {
            status: Some(PeerStatus {
                accepts_placement: true,
                ..status(Availability::PointerOnly, &[Reason::Locked])
            }),
            ..peer(MAC_B)
        };
        let not_placing = PeerFacts {
            status: Some(status(Availability::PointerOnly, &[Reason::Locked])),
            ..peer(MAC_C)
        };
        // Admitted pointer-only without offering placement in its Status.
        let pointing = PeerFacts {
            pointing_here: true,
            ..peer(MAC_D)
        };
        let view = view(&[placing, not_placing, pointing], &Holds::default(), None);
        assert!(view.cursor_target(&MAC_B));
        assert!(!view.cursor_target(&MAC_C));
        assert!(view.cursor_target(&MAC_D));
        let arbitration = streams(&view);
        assert_eq!(arbitration.cursor_targets, [MAC_B, MAC_D].into());
        assert!(arbitration.offline.contains(&MAC_C));
        assert!(!view.pointer_source(&ME));

        // A locked Mac sends plain motion only (R93).
        let mut session = Session::default();
        session.set(Suspension::Lock, true);
        let locked = Conditions { session, ..own() };
        let view = classify(
            ME,
            &desk(&[ME, MAC_E]),
            Stamp::ZERO,
            &locked,
            &[peer(MAC_E)],
            &Holds::default(),
            None,
            Instant::now(),
        );
        assert!(view.pointer_source(&ME));
        assert!(streams(&view).pointer_sources.contains(&ME));
        assert!(policy::can_share(&view.members));
    }

    #[test]
    fn classify_never_removes_own_panels_or_current_target() {
        let now = Instant::now();
        let busy = with(MAC_B, |s| s.occupancy = Occupancy::LocalActive);
        let mut holds = Holds::default();
        holds.refused(MAC_B, now);
        holds.link_lost(MAC_C, now);
        let peers = [busy, peer(MAC_C), peer(MAC_D)];
        // Mac-B is being entered: it stays, whatever its Status or hold.
        let entering = view(&peers, &holds, Some(MAC_B));
        assert_eq!(entering.walls, [MAC_C].into());
        assert_eq!(devices(&entering.topology), [ME, MAC_B, MAC_D].into());
        assert!(entering.member(&MAC_B).is_some());
        // Home: Mac-B and Mac-C are walls; this Mac's own panel stays, even
        // when this Mac is listed among the peers without an entry.
        let mut with_me = peers.to_vec();
        with_me.push(PeerFacts {
            entry: false,
            ..peer(ME)
        });
        let home = classify(
            ME,
            &desk(&[ME, MAC_B, MAC_C, MAC_D]),
            Stamp::ZERO,
            &own(),
            &with_me,
            &holds,
            None,
            now,
        );
        assert_eq!(home.walls, [MAC_B, MAC_C].into());
        assert_eq!(devices(&home.topology), [ME, MAC_D].into());
        assert_eq!(home.member(&ME), Some(&own_member(ME, &own())));
    }

    #[test]
    fn holds_lift_on_status_stamp_epoch_or_after_two_seconds() {
        let now = Instant::now();
        let stamp = Stamp::ZERO;
        let newer = Stamp {
            lamport: 1,
            author: ME,
        };
        let epoch = Epoch([1; 16]);
        let mut holds = Holds::default();
        holds.basis(stamp, epoch);

        // Two seconds.
        holds.refused(MAC_B, now);
        holds.timed_out(MAC_C, now);
        assert_eq!(holds.walls(now), [MAC_B, MAC_C].into());
        let almost = now + REFUSAL_HOLD - Duration::from_millis(1);
        assert_eq!(holds.walls(almost), [MAC_B, MAC_C].into());
        assert!(holds.walls(now + REFUSAL_HOLD).is_empty());
        holds.expire(now + REFUSAL_HOLD);
        let mut empty = Holds::default();
        empty.basis(stamp, epoch);
        assert_eq!(holds, empty);

        // A Status from the target.
        holds.refused(MAC_B, now);
        holds.refused(MAC_C, now);
        holds.status(&MAC_B);
        assert_eq!(holds.walls(now), [MAC_C].into());

        // The same layout and run change nothing; a new layout lifts them.
        holds.basis(stamp, epoch);
        assert_eq!(holds.walls(now), [MAC_C].into());
        holds.basis(newer, epoch);
        assert!(holds.walls(now).is_empty());

        // So does a new run.
        holds.timed_out(MAC_D, now);
        holds.basis(newer, Epoch([2; 16]));
        assert!(holds.walls(now).is_empty());
    }

    #[test]
    fn resume_wall_lifts_on_relink_status_or_after_ten_seconds() {
        let now = Instant::now();
        let mut holds = Holds::default();
        holds.basis(Stamp::ZERO, Epoch([1; 16]));
        holds.link_lost(MAC_B, now);
        let almost = now + RESUME_WALL - Duration::from_millis(1);
        assert_eq!(holds.walls(almost), [MAC_B].into());
        assert!(holds.walls(now + RESUME_WALL).is_empty());

        // A new layout or run does not lift it, and a refusal does not
        // shorten it.
        holds.basis(
            Stamp {
                lamport: 3,
                author: ME,
            },
            Epoch([2; 16]),
        );
        holds.refused(MAC_B, now);
        assert_eq!(holds.walls(almost), [MAC_B].into());

        // The Mac linked again and sent its Status.
        holds.status(&MAC_B);
        assert!(holds.walls(now).is_empty());

        // While it is held, Mac-B's panel is gone, not offline: a push
        // stops at its edge instead of skipping to Mac-C.
        holds.link_lost(MAC_B, now);
        let dropped = PeerFacts {
            linked_out: false,
            status: None,
            ..peer(MAC_B)
        };
        let view = view(&[dropped, peer(MAC_C)], &holds, None);
        assert_eq!(view.walls, [MAC_B].into());
        assert_eq!(devices(&view.topology), [ME, MAC_C].into());
    }

    fn key(usage: u16, down: bool) -> DeskBody {
        DeskBody::Key {
            code: KeyCode::new(muster_desk::keymap::PAGE_KEYBOARD, usage),
            down,
            repeat: false,
            mods: Modifiers::EMPTY,
            locks: Locks::default(),
            kbd: KeyboardType {
                raw: 40,
                class: LayoutClass::Ansi,
            },
        }
    }

    fn motion(x: f64, dx: f64) -> DeskBody {
        DeskBody::Motion {
            at: DeskPoint { x, y: 10.0 },
            delta: Delta { dx, dy: 0.0 },
        }
    }

    /// An event as the source engine emits it, with its own stream's
    /// stamps, at `t_ms` on the engine clock.
    fn captured(body: DeskBody, t_ms: u64) -> DeskEvent {
        DeskEvent {
            epoch: Epoch([9; 16]),
            generation: 77,
            sequence: 1_000 + t_ms,
            t_source: SourceTime(t_ms * 1_000_000),
            body,
        }
    }

    #[test]
    fn pending_bounds_reset_and_restamps_from_one() {
        let run = Epoch([1; 16]);
        let mut pending = Pending::new(run);
        assert_eq!(
            pending.input(captured(motion(10.0, 1.0), 1)),
            Enqueued::Queued
        );
        assert_eq!(pending.input(captured(key(4, true), 2)), Enqueued::Queued);
        assert_eq!(pending.input(captured(key(4, false), 3)), Enqueued::Queued);
        let (events, dropped) = pending.admit(5, run, false, SourceTime(0));
        assert_eq!(dropped, 0);
        let stamps: Vec<(Epoch, u64, u64, u64)> = events
            .iter()
            .map(|e| (e.epoch, e.generation, e.sequence, e.t_source.0))
            .collect();
        assert_eq!(
            stamps,
            [
                (run, 5, 1, 1_000_000),
                (run, 5, 2, 2_000_000),
                (run, 5, 3, 3_000_000)
            ]
        );
        assert_eq!(events[1].body, key(4, true));

        // 256 events; a key that does not fit resets the queue (R32).
        let mut pending = Pending::new(run);
        for n in 0..MAX_PENDING_EVENTS {
            assert_eq!(
                pending.input(captured(key(4, n % 2 == 0), 1)),
                Enqueued::Queued
            );
        }
        assert_eq!(pending.len(), MAX_PENDING_EVENTS);
        assert_eq!(pending.input(captured(key(5, true), 2)), Enqueued::Reset);
        assert_eq!(pending.len(), 0);

        // Motion that does not fit is coalesced into the last one.
        let mut pending = Pending::new(run);
        for n in 0..MAX_PENDING_EVENTS {
            pending.input(captured(motion(n as f64, 1.0), 1));
        }
        assert_eq!(
            pending.input(captured(motion(500.0, 1.0), 2)),
            Enqueued::Merged
        );
        let (events, _) = pending.admit(9, run, false, SourceTime(0));
        assert_eq!(events.len(), MAX_PENDING_EVENTS);
        let last = events.last().unwrap();
        assert_eq!(last.sequence, 256);
        assert_eq!(last.body.at().map(|at| at.x), Some(500.0));
    }

    #[test]
    fn pending_pointer_only_keeps_motion_and_turns_place_into_zero_motion() {
        let epoch = Epoch([1; 16]);
        let at = DeskPoint { x: 40.0, y: 20.0 };
        let mut pending = Pending::new(epoch);
        // A placement before any input takes the admission's time.
        pending.place(at);
        pending.input(captured(motion(10.0, 1.0), 5));
        pending.input(captured(key(4, true), 6));
        pending.place(at);
        let (events, dropped) = pending.admit(3, epoch, true, SourceTime(42));
        assert_eq!(dropped, 1);
        let got: Vec<(u64, u64, DeskBody)> = events
            .iter()
            .map(|e| (e.sequence, e.t_source.0, e.body))
            .collect();
        let zero = DeskBody::Motion {
            at,
            delta: Delta::ZERO,
        };
        assert_eq!(
            got,
            [
                (1, 42, zero),
                (2, 5_000_000, motion(10.0, 1.0)),
                (3, 6_000_000, zero)
            ]
        );
    }
}
