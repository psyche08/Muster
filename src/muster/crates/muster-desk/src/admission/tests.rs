use super::*;
use crate::event::{Button, Delta, KeyCode, KeyboardType, Locks, Modifiers};
use crate::geometry::Rect;
use crate::policy::InputCapabilities;

// Mac-A is this Mac, the target. Mac-B and Mac-C are visitors.
const A: DeviceId = DeviceId([1; 32]);
const B: DeviceId = DeviceId([2; 32]);
const C: DeviceId = DeviceId([3; 32]);
const EPOCH: Epoch = Epoch([7; 16]);
const OTHER_EPOCH: Epoch = Epoch([8; 16]);
const SEC: u64 = 1_000_000_000;
const LINK: u64 = 41;

fn stamp(lamport: u64) -> Stamp {
    Stamp { lamport, author: B }
}

/// One 100 × 100 display per Mac; Mac-B at desk x 0, Mac-A at `a_x`.
fn topology(a_x: f64) -> Topology {
    let panel = |device: DeviceId, uuid: &str, x: f64| Panel {
        id: Panel::id_for(&device, uuid),
        device,
        name: uuid.to_owned(),
        local: Rect::new(0.0, 0.0, 100.0, 100.0),
        frame: Rect::new(x, 0.0, 100.0, 100.0),
    };
    Topology::new(vec![panel(B, "b1", 0.0), panel(A, "a1", a_x)])
}

fn ready() -> Conditions {
    Conditions {
        adapter: ReadinessState::Ready(InputCapabilities::default()),
        enabled: true,
        run_active: true,
        announces_placement: true,
        ..Conditions::default()
    }
}

fn locked() -> Conditions {
    let mut conditions = ready();
    conditions.session.set(Suspension::Lock, true);
    conditions
}

/// Everything a passing `Enter` needs; tests break one fact at a time.
struct World {
    conditions: Conditions,
    topology: Topology,
    granted: Granted,
    local: Option<LocalUse>,
    path: Path,
    allow_relay: bool,
    lane_required: bool,
    on_lane: bool,
    link_current: bool,
    candidate: bool,
    entry: bool,
    layout: Stamp,
    now: u64,
}

impl World {
    fn new() -> World {
        World {
            conditions: ready(),
            topology: topology(100.0),
            granted: Granted {
                input: true,
                pointer_placement: false,
            },
            local: None,
            path: Path::Direct,
            allow_relay: false,
            lane_required: false,
            on_lane: false,
            link_current: true,
            candidate: true,
            entry: true,
            layout: stamp(1),
            now: 10 * SEC,
        }
    }

    /// The facts a locked Mac-A has: `authorize` grants placement, not
    /// input.
    fn locked() -> World {
        World {
            conditions: locked(),
            granted: Granted {
                input: false,
                pointer_placement: true,
            },
            ..World::new()
        }
    }

    fn facts(&self, peer: DeviceId) -> Facts<'_> {
        Facts {
            peer,
            link: LINK,
            link_current: self.link_current,
            candidate: self.candidate,
            entry: self.entry,
            path: self.path,
            allow_relay: self.allow_relay,
            lane_required: self.lane_required,
            on_lane: self.on_lane,
            run_epoch: EPOCH,
            layout: self.layout,
            topology: &self.topology,
            granted: self.granted,
            conditions: &self.conditions,
            local: self.local,
            now_ns: self.now,
        }
    }
}

fn enter(x: f64) -> Enter {
    Enter {
        request: 5,
        epoch: EPOCH,
        layout: stamp(1),
        at: DeskPoint { x, y: 50.0 },
        pointer_only: false,
    }
}

fn pointer(x: f64) -> Enter {
    Enter {
        pointer_only: true,
        ..enter(x)
    }
}

fn refused(decision: &Decision) -> Reason {
    match decision.answer {
        Answer::Refuse { reason, .. } => reason,
        Answer::Admit { .. } => panic!("admitted: {decision:?}"),
    }
}

fn admitted(decision: &Decision) -> (u64, bool) {
    match decision.answer {
        Answer::Admit {
            generation,
            pointer_only,
            ..
        } => (generation, pointer_only),
        Answer::Refuse { reason, .. } => panic!("refused with {reason:?}"),
    }
}

/// Mac-B admitted on a fresh seat of `world`'s Mac-A.
fn seated(world: &World, request: Enter) -> Seat {
    let mut seat = Seat::new(A);
    admitted(&seat.enter(&world.facts(B), &request));
    seat
}

fn motion() -> DeskBody {
    DeskBody::Motion {
        at: DeskPoint { x: 150.0, y: 50.0 },
        delta: Delta { dx: 1.0, dy: 0.0 },
    }
}

#[test]
fn reason_codes_round_trip() {
    for (code, reason) in Reason::ALL.iter().enumerate() {
        assert_eq!(reason.code() as usize, code);
        assert_eq!(Reason::from_code(reason.code()), Some(*reason));
    }
    assert_eq!(Reason::from_code(32), None);
    assert_eq!(Reason::from_code(u32::MAX), None);
}

/// §5.5: the checks run in order and the first failure answers. Every fact
/// starts broken; fixing them one at a time walks the reasons in order. A
/// refusal never mints a generation or touches the seat.
#[test]
fn check_order() {
    let mut w = World::new();
    let mut seat = Seat::new(A);
    // Mac-C holds the seat, so check 6 has another visitor to find.
    let (generation_c, _) = admitted(&seat.enter(&w.facts(C), &enter(150.0)));
    assert_eq!(generation_c, 1);

    let mut request = enter(250.0); // outside Mac-A's display (check 7)
    request.epoch = OTHER_EPOCH; // check 3
    request.layout = stamp(0); // check 3
    w.link_current = false; // check 1
    w.lane_required = true; // check 2, the lane
    w.path = Path::Relay; // check 2, the path
    w.granted = Granted::default(); // check 4
    w.conditions.session.set(Suspension::Sleep, true); // check 5
    w.local = Some(LocalUse {
        last_input_ns: w.now - SEC,
        holds: false,
    }); // check 6, after Mac-C
    w.conditions.remote_host = true; // check 6, last

    let mut walk = Vec::new();
    loop {
        let before = seat.clone();
        let decision = seat.enter(&w.facts(B), &request);
        let Answer::Refuse { reason, .. } = decision.answer else {
            break;
        };
        assert_eq!(decision.replaced, None);
        assert_eq!(seat, before, "{reason:?} changed the seat");
        walk.push(reason);
        match walk.len() {
            1 => w.link_current = true,
            2 => w.lane_required = false,
            3 => w.allow_relay = true,
            4 => request.epoch = EPOCH,
            5 => request.layout = stamp(1),
            6 => w.granted.input = true,
            7 => {
                w.conditions.session.set(Suspension::Sleep, false);
            }
            8 => assert!(seat.leave(&C, LINK, generation_c, Reason::None).is_some()),
            9 => w.local = None,
            10 => w.conditions.remote_host = false,
            11 => request.at.x = 150.0,
            _ => panic!("too many refusals: {walk:?}"),
        }
    }
    assert_eq!(
        walk,
        [
            Reason::NotMember,
            Reason::InterfaceDown,
            Reason::RelayPath,
            Reason::StaleEpoch,
            Reason::StaleGeometry,
            Reason::NotGranted,
            Reason::Asleep,
            Reason::Busy,
            Reason::Busy,
            Reason::RemoteControlled,
            Reason::StaleGeometry,
        ]
    );
    // Mac-C's leave minted 2; the admission mints 3.
    assert_eq!(seat.generation(), 3);
    assert_eq!(seat.visitor().map(Visitor::source), Some(B));

    // Each part of check 1 on its own.
    for broken in 0..4 {
        let mut w = World::new();
        let mut peer = B;
        match broken {
            0 => w.link_current = false,
            1 => w.candidate = false,
            2 => w.entry = false,
            _ => peer = A, // never its own visitor
        }
        let mut seat = Seat::new(A);
        assert_eq!(
            refused(&seat.enter(&w.facts(peer), &enter(150.0))),
            Reason::NotMember
        );
    }
    // A non-member over relay is answered as a non-member (check 1 first).
    let mut seat = Seat::new(A);
    let mut relayed = World::new();
    relayed.path = Path::Relay;
    relayed.entry = false;
    assert_eq!(
        refused(&seat.enter(&relayed.facts(B), &enter(150.0))),
        Reason::NotMember
    );
}

/// UC 16, locked-target part: a locked Mac is pointer-only. It admits
/// placement only, never typing; motion passes and anything else revokes.
#[test]
fn locked_is_pointer_only() {
    let w = World::locked();
    let status = Seat::new(A).status(&w.conditions, None, w.now);
    assert_eq!(status.availability, Availability::PointerOnly);
    assert_eq!(status.reasons, [Reason::Locked]);
    assert!(status.accepts_placement);

    // A full Enter is refused with the lock; a pointer-only one is admitted
    // pointer-only.
    let mut seat = Seat::new(A);
    assert_eq!(
        refused(&seat.enter(&w.facts(B), &enter(150.0))),
        Reason::Locked
    );
    let (generation, pointer_only) = admitted(&seat.enter(&w.facts(B), &pointer(150.0)));
    assert!(pointer_only);
    let visitor = seat.visitor().unwrap();
    assert!(visitor.pointer_only());

    // Motion places the cursor; keepalives and releases have nothing to do;
    // every other event is a violation.
    assert_eq!(visitor.screen(&motion()), Screen::Pointer);
    assert_eq!(visitor.screen(&DeskBody::Held), Screen::Ignore);
    assert_eq!(visitor.screen(&DeskBody::ReleaseAll), Screen::Ignore);
    let at = DeskPoint { x: 150.0, y: 50.0 };
    let violations = [
        DeskBody::Key {
            code: KeyCode::new(0x07, 0x04),
            down: true,
            repeat: false,
            mods: Modifiers::EMPTY,
            locks: Locks::default(),
            kbd: KeyboardType::default(),
        },
        DeskBody::Button {
            button: Button::Left,
            down: true,
            at,
        },
        DeskBody::Scroll {
            at,
            continuous: false,
            lines: Delta { dx: 0.0, dy: 1.0 },
            pixels: Delta::ZERO,
            phase: crate::event::ScrollPhase::None,
            momentum: crate::event::MomentumPhase::None,
        },
        DeskBody::Lock {
            locks: Locks { caps: true },
        },
    ];
    for body in &violations {
        assert_eq!(visitor.screen(body), Screen::Violation, "{body:?}");
    }
    // The caller revokes a violation with the lock as reason.
    let ended = seat.revoke(Reason::Locked).unwrap();
    assert_eq!((ended.source, ended.generation), (B, generation));
    assert_eq!(ended.revoke(), Some(Reason::Locked));
    assert!(seat.visitor().is_none());

    // A Mac that does not announce placement admits nobody while locked.
    let mut quiet = World::locked();
    quiet.conditions.announces_placement = false;
    assert!(
        !Seat::new(A)
            .status(&quiet.conditions, None, quiet.now)
            .accepts_placement
    );
    assert_eq!(
        refused(&Seat::new(A).enter(&quiet.facts(B), &pointer(150.0))),
        Reason::Locked
    );
    // Without the input entry there is no placement either.
    let mut ungranted = World::locked();
    ungranted.granted = Granted::default();
    assert_eq!(
        refused(&Seat::new(A).enter(&ungranted.facts(B), &pointer(150.0))),
        Reason::NotGranted
    );

    // A full admission ends when this Mac locks (§10: release and
    // Revoke{LOCKED}); a pointer-only one stays while locked.
    let mut open = World::new();
    let mut seat = seated(&open, enter(150.0));
    open.conditions = locked();
    let ended = seat
        .recheck(
            &open.conditions,
            Granted {
                input: false,
                pointer_placement: true,
            },
        )
        .unwrap();
    assert_eq!(ended.revoke(), Some(Reason::Locked));
    let mut seat = seated(&w, pointer(150.0));
    assert_eq!(seat.recheck(&w.conditions, w.granted), None);
    // An unlocked Mac keeps a pointer-only visitor (a locked source, R93)
    // under the input right.
    assert_eq!(
        seat.recheck(
            &ready(),
            Granted {
                input: true,
                pointer_placement: false
            }
        ),
        None
    );
    assert!(seat.visitor().unwrap().pointer_only());
}

/// A cover (the privacy cover, Locked Use, the blackout) makes this Mac
/// unavailable, not even for placement, whatever the grant says; so do
/// Pause and a stopped desk. Each is answered with its own reason, not as a
/// missing grant, although `authorize` refuses then too.
#[test]
fn covered_is_unavailable() {
    type Raise = fn(&mut Conditions);
    let covers: [(&str, Raise, Reason); 5] = [
        ("cover", |c| c.covered = true, Reason::Covered),
        (
            "locked use",
            |c| {
                c.session.set_locked_use(true);
            },
            Reason::LockedUse,
        ),
        ("blackout", |c| c.blackout = true, Reason::Blackout),
        ("pause", |c| c.enabled = false, Reason::Paused),
        ("stop", |c| c.run_active = false, Reason::Stopped),
    ];
    for (name, raise, reason) in covers {
        for base in [World::new(), World::locked()] {
            let mut w = base;
            raise(&mut w.conditions);
            assert!(w.conditions.refuses_rights(), "{name}");
            let status = Seat::new(A).status(&w.conditions, None, w.now);
            assert_eq!(status.availability, Availability::Unavailable, "{name}");
            assert_eq!(status.reasons.first(), Some(&reason), "{name}");
            assert!(!status.accepts_placement, "{name}");
            // What authorize answers under the cover, then a stale answer
            // that still says yes: the cover refuses either way.
            for granted in [
                Granted::default(),
                Granted {
                    input: true,
                    pointer_placement: true,
                },
            ] {
                w.granted = granted;
                let mut seat = Seat::new(A);
                for request in [enter(150.0), pointer(150.0)] {
                    assert_eq!(
                        refused(&seat.enter(&w.facts(B), &request)),
                        reason,
                        "{name}"
                    );
                }
                assert_eq!(seat.generation(), 0);
            }
        }
    }

    // A visitor is revoked when the cover rises, with the cover as reason.
    let mut w = World::new();
    let mut seat = seated(&w, enter(150.0));
    w.conditions.covered = true;
    let ended = seat.recheck(&w.conditions, Granted::default()).unwrap();
    assert_eq!(ended.revoke(), Some(Reason::Covered));
    assert_eq!(seat.generation(), 2);
    // A lost grant on an uncovered Mac is a revoked grant.
    let w = World::new();
    let mut seat = seated(&w, enter(150.0));
    let ended = seat.recheck(&w.conditions, Granted::default()).unwrap();
    assert_eq!(ended.revoke(), Some(Reason::GrantRevoked));
}

/// A Muster Remote host session holds this Mac: visitors are refused, and a
/// visitor never replaces Remote (owner decision 10).
#[test]
fn remote_controlled_refused() {
    for bind in [
        (|c: &mut Conditions| c.remote_host = true) as fn(&mut Conditions),
        |c: &mut Conditions| {
            c.session.set_remote_bound(true);
        },
    ] {
        for base in [World::new(), World::locked()] {
            let mut w = base;
            bind(&mut w.conditions);
            let status = Seat::new(A).status(&w.conditions, None, w.now);
            assert_eq!(status.availability, Availability::Unavailable);
            assert!(status.reasons.contains(&Reason::RemoteControlled));
            assert!(!status.accepts_placement);
            let request = if w.conditions.locked() {
                pointer(150.0)
            } else {
                enter(150.0)
            };
            let decision = Seat::new(A).enter(&w.facts(B), &request);
            assert_eq!(
                decision.answer,
                Answer::Refuse {
                    request: 5,
                    reason: Reason::RemoteControlled,
                    occupancy: Occupancy::Free,
                }
            );
        }
    }

    // Check 6 order: this Mac's own recent input is answered first.
    let mut w = World::new();
    w.conditions.remote_host = true;
    w.local = Some(LocalUse {
        last_input_ns: 0,
        holds: true,
    });
    assert_eq!(
        refused(&Seat::new(A).enter(&w.facts(B), &enter(150.0))),
        Reason::Busy
    );

    // Remote replaces a visitor: the desk revokes it first, then refuses
    // it while Remote holds the seat, its own re-entry included.
    let mut w = World::new();
    let mut seat = seated(&w, enter(150.0));
    w.conditions.remote_host = true;
    let ended = seat.revoke(Reason::RemoteControlled).unwrap();
    assert_eq!(
        (ended.source, ended.revoke()),
        (B, Some(Reason::RemoteControlled))
    );
    assert_eq!(
        refused(&seat.enter(&w.facts(B), &enter(150.0))),
        Reason::RemoteControlled
    );
    // A visitor still seated when Remote takes the seat is revoked on the
    // re-check, with the same reason.
    let mut w = World::new();
    let mut seat = seated(&w, enter(150.0));
    w.conditions.remote_host = true;
    let ended = seat.recheck(&w.conditions, w.granted).unwrap();
    assert_eq!(ended.revoke(), Some(Reason::RemoteControlled));
}

/// §5.5 check 2: a relayed path is refused unless this Mac allows relay.
#[test]
fn relay_path_refused_unless_allowed() {
    let mut w = World::new();
    w.path = Path::Relay;
    assert_eq!(
        refused(&Seat::new(A).enter(&w.facts(B), &enter(150.0))),
        Reason::RelayPath
    );
    w.allow_relay = true;
    admitted(&Seat::new(A).enter(&w.facts(B), &enter(150.0)));
    // A direct path needs no permission.
    let mut w = World::new();
    w.allow_relay = false;
    admitted(&Seat::new(A).enter(&w.facts(B), &enter(150.0)));
}

/// §5.5 check 2, ADR 0452: a pair bound to a desk lane admits only over
/// the lane; a lane is never relayed, so `allow_relay` does not apply.
#[test]
fn bound_pair_admits_only_over_the_lane() {
    let mut w = World::new();
    w.lane_required = true;
    assert_eq!(
        refused(&Seat::new(A).enter(&w.facts(B), &enter(150.0))),
        Reason::InterfaceDown
    );
    // Relay allowed or not, the PeerLink carrier is still the wrong one.
    w.path = Path::Relay;
    w.allow_relay = true;
    assert_eq!(
        refused(&Seat::new(A).enter(&w.facts(B), &enter(150.0))),
        Reason::InterfaceDown
    );
    // Over the lane, the PeerLink path does not count.
    w.on_lane = true;
    w.allow_relay = false;
    admitted(&Seat::new(A).enter(&w.facts(B), &enter(150.0)));
    // A lane the pair does not require admits as well: auto, not learned.
    w.lane_required = false;
    admitted(&Seat::new(A).enter(&w.facts(B), &enter(150.0)));
    // The link check still comes first.
    w.lane_required = true;
    w.on_lane = false;
    w.entry = false;
    assert_eq!(
        refused(&Seat::new(A).enter(&w.facts(B), &enter(150.0))),
        Reason::NotMember
    );
}

/// §5.10: an admission keeps the layout it was admitted under; a newer
/// revision applies from the next `Enter`.
#[test]
fn pinned_layout_until_next_enter() {
    let mut w = World::new();
    let mut seat = seated(&w, enter(150.0));
    let first = seat.visitor().unwrap().generation();
    let local = LocalPoint { x: 50.0, y: 50.0 };
    assert_eq!(seat.visitor().unwrap().layout(), stamp(1));
    assert_eq!(
        seat.visitor()
            .unwrap()
            .local_point(DeskPoint { x: 150.0, y: 50.0 }),
        Some(local)
    );

    // Someone applies an arrangement that moves Mac-A to Mac-B's left.
    w.topology = topology(-100.0);
    w.layout = stamp(2);
    let visitor = seat.visitor().unwrap();
    assert_eq!(visitor.panels().len(), 1);
    assert_eq!(visitor.panels()[0].frame.x, 100.0);
    assert_eq!(
        visitor.local_point(DeskPoint { x: 150.0, y: 50.0 }),
        Some(local)
    );
    assert_eq!(visitor.local_point(DeskPoint { x: -50.0, y: 50.0 }), None);

    // An Enter under the old revision is stale and leaves the admission be.
    let decision = seat.enter(&w.facts(B), &enter(150.0));
    assert_eq!(refused(&decision), Reason::StaleGeometry);
    assert_eq!(decision.replaced, None);
    assert_eq!(seat.visitor().unwrap().generation(), first);

    // The next Enter, under the new revision, replaces the admission and
    // pins the new panels.
    let mut request = enter(-50.0);
    request.layout = stamp(2);
    let decision = seat.enter(&w.facts(B), &request);
    let (second, _) = admitted(&decision);
    let replaced = decision.replaced.unwrap();
    assert_eq!(
        (replaced.generation, replaced.cause),
        (first, EndCause::Replaced)
    );
    assert!(second > first);
    let visitor = seat.visitor().unwrap();
    assert_eq!(visitor.layout(), stamp(2));
    assert_eq!(
        visitor.local_point(DeskPoint { x: -50.0, y: 50.0 }),
        Some(local)
    );
    assert_eq!(visitor.local_point(DeskPoint { x: 150.0, y: 50.0 }), None);

    // A point on no live panel of this Mac is stale geometry.
    let mut gone = World::new();
    gone.topology.panels.retain(|p| p.device != A);
    assert_eq!(
        refused(&Seat::new(A).enter(&gone.facts(B), &enter(150.0))),
        Reason::StaleGeometry
    );
}

/// §5.6 rule 7: Take Back releases the visitor and revokes it with
/// RELEASED; sharing stays on, so the visitor may enter again.
#[test]
fn take_back_revokes_with_released() {
    let w = World::new();
    let mut seat = Seat::new(A);
    assert_eq!(seat.take_back(), None);
    assert_eq!(seat.generation(), 0);

    let (generation, _) = admitted(&seat.enter(&w.facts(B), &enter(150.0)));
    let ended = seat.take_back().unwrap();
    assert_eq!(
        ended,
        Ended {
            source: B,
            generation,
            link: LINK,
            pointer_only: false,
            cause: EndCause::Revoked(Reason::Released),
        }
    );
    assert_eq!(ended.revoke(), Some(Reason::Released));
    assert!(seat.visitor().is_none());
    assert!(seat.generation() > generation);
    assert_eq!(seat.occupancy(None, w.now), Occupancy::Free);

    // Frames of the revoked admission do nothing.
    assert_eq!(seat.leave(&B, LINK, generation, Reason::None), None);
    assert!(!seat.input(&B, LINK, generation, w.now));

    // Sharing is still on: the status is unchanged and a new Enter is
    // admitted under a new generation.
    assert_eq!(
        Seat::new(A).status(&w.conditions, None, w.now).availability,
        Availability::Available
    );
    let (again, _) = admitted(&seat.enter(&w.facts(B), &enter(150.0)));
    assert_eq!(again, seat.generation());
    assert!(again > generation + 1);
}

/// §4.6: the admitted generation keeps an admission alive; another one, or
/// silence, ends it. A heartbeat sent while the source was still entering
/// (generation 0, before it saw the `Admit`) does neither.
#[test]
fn liveness_follows_the_admitted_generation() {
    let w = World::new();
    let mut seat = seated(&w, enter(150.0));
    let g = seat.visitor().unwrap().generation();
    let t = w.now;

    assert_eq!(seat.heartbeat(&B, LINK, 0, t + 1), None);
    assert!(!seat.visitor().unwrap().confirmed());
    // Another peer's or another link's heartbeat is not this admission's.
    assert_eq!(seat.heartbeat(&C, LINK, 99, t + 1), None);
    assert_eq!(seat.heartbeat(&B, LINK + 1, 99, t + 1), None);
    assert!(seat.visitor().is_some());

    assert_eq!(seat.heartbeat(&B, LINK, g, t + SEC / 2), None);
    assert!(seat.visitor().unwrap().confirmed());
    assert!(seat.input(&B, LINK, g, t + SEC));
    assert_eq!(seat.tick(t + SEC + SEC / 2), None);
    // Once confirmed, generation 0 means the source is home: a Leave.
    let ended = seat.heartbeat(&B, LINK, 0, t + SEC + SEC / 2).unwrap();
    assert_eq!(
        (ended.cause, ended.revoke()),
        (EndCause::StaleHeartbeat, None)
    );

    // A stale non-zero generation ends it at once, confirmed or not.
    let mut seat = seated(&w, enter(150.0));
    let g = seat.visitor().unwrap().generation();
    assert_eq!(
        seat.heartbeat(&B, LINK, g + 7, t).unwrap().cause,
        EndCause::StaleHeartbeat
    );

    // Silence: 1 s without the admitted generation, whatever else arrives.
    let mut seat = seated(&w, enter(150.0));
    assert_eq!(seat.heartbeat(&B, LINK, 0, t + SEC / 2), None);
    assert!(!seat.input(&B, LINK, 12345, t + SEC / 2));
    assert_eq!(seat.tick(t + SEC - 1), None);
    let ended = seat.tick(t + SEC).unwrap();
    assert_eq!(ended.revoke(), Some(Reason::Silence));

    // The link ends: no admission survives it.
    let mut seat = seated(&w, enter(150.0));
    assert_eq!(seat.link_ended(&B, LINK + 1), None);
    assert_eq!(
        seat.link_ended(&B, LINK).unwrap().cause,
        EndCause::LinkEnded
    );

    // ReleaseAll and Leave end it only under its own generation.
    let mut seat = seated(&w, enter(150.0));
    let g = seat.visitor().unwrap().generation();
    assert_eq!(seat.release_all(&B, LINK, g + 1, Reason::None), None);
    let ended = seat.release_all(&B, LINK, g, Reason::Overloaded).unwrap();
    assert_eq!(ended.cause, EndCause::ReleasedAll(Reason::Overloaded));
}

/// §5.5 check 6: a new `Enter` from the visitor ends its own admission
/// first (it never saw the `Admit`), even when the new one is refused
/// later; another source is busy.
#[test]
fn same_source_enter_replaces_own_admission() {
    let mut w = World::new();
    let mut seat = seated(&w, enter(150.0));
    let first = seat.visitor().unwrap().generation();

    assert_eq!(
        refused(&seat.enter(&w.facts(C), &enter(150.0))),
        Reason::Busy
    );
    assert_eq!(seat.visitor().unwrap().generation(), first);

    let decision = seat.enter(&w.facts(B), &enter(250.0)); // off Mac-A
    assert_eq!(refused(&decision), Reason::StaleGeometry);
    assert_eq!(decision.replaced.unwrap().cause, EndCause::Replaced);
    assert!(seat.visitor().is_none());
    assert_eq!(seat.occupancy(None, w.now), Occupancy::Free);

    // This Mac's own input: busy while recent or holding, free after 1.5 s.
    w.local = Some(LocalUse {
        last_input_ns: w.now - IDLE_YIELD_NS + 1,
        holds: false,
    });
    assert_eq!(seat.occupancy(w.local, w.now), Occupancy::LocalActive);
    assert_eq!(
        refused(&seat.enter(&w.facts(B), &enter(150.0))),
        Reason::Busy
    );
    w.local = Some(LocalUse {
        last_input_ns: w.now - IDLE_YIELD_NS,
        holds: false,
    });
    admitted(&seat.enter(&w.facts(B), &enter(150.0)));
}
