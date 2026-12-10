// Portions of this file are ported from Flowbar
// `Tests/FlowbarTests/UniversalControlTests.swift`, MIT License, Copyright
// (c) 2026 Sheng. The full MIT notice is in docs/third-party/flowbar-MIT.txt
// (docs/DESK_INPUT_SPEC.md R4).

//! Arbitration tests ported from Flowbar (R139 item 22) and source engine
//! tests in a state-machine harness with a recording shim per Mac (R139
//! items 8, 9, 14, 16, 17, 19–21, 23, 26, 28–31, 35), and the seat of a
//! stream the desk layer admitted (R139 items 37–46: R149–R151; items 47
//! and 48 run in the simulator).

use super::*;
use crate::geometry::Panel;
use crate::keymap::macos::{flags, vk};
use crate::shim::fake::{Call, FakeShim};
use crate::shim::{ShimDisplay, TapLocation, TapOption, capture_mask};
use crate::sim::{Hardware, SimCall, SimClock, SimShim};
use crate::target::{TargetConfig, TargetEngine};
use crate::validate::{Gates, Origin};

const A: DeviceId = DeviceId([0xA; 32]);
const B: DeviceId = DeviceId([0xB; 32]);
const C: DeviceId = DeviceId([0xC; 32]);
const UNKNOWN: DeviceId = DeviceId([0xF; 32]);
const MS: u64 = 1_000_000;
const SEC: u64 = 1_000_000_000;
const EPOCH: Epoch = Epoch([9; 16]);

fn name(device: &DeviceId) -> &'static str {
    match device.0[0] {
        0xA => "Mac-A",
        0xB => "Mac-B",
        0xC => "Mac-C",
        _ => "Mac-unknown",
    }
}

/// A 100 × 100 display of `device` at desk `x` and local `local_x`
/// (Flowbar's test `panel`).
fn panel_at(device: DeviceId, x: f64, y: f64, local_x: f64) -> Panel {
    Panel {
        id: format!("{}:{x}:{y}", name(&device)),
        device,
        name: name(&device).into(),
        local: Rect::new(local_x, 0.0, 100.0, 100.0),
        frame: Rect::new(x, y, 100.0, 100.0),
    }
}

fn panel(device: DeviceId, x: f64) -> Panel {
    panel_at(device, x, 0.0, 0.0)
}

fn two() -> Topology {
    Topology::new(vec![panel(A, 0.0), panel(B, 100.0)])
}

fn three() -> Topology {
    Topology::new(vec![panel(A, 0.0), panel(B, 100.0), panel(C, 200.0)])
}

fn none() -> BTreeSet<DeviceId> {
    BTreeSet::new()
}

/// Flowbar's test `input`: a motion at (x, 50) with a delta.
fn motion(sequence: u64, x: f64, dx: f64, generation: u64) -> RouteInput {
    RouteInput {
        sequence,
        generation,
        at: LocalPoint { x, y: 50.0 },
        kind: InputKind::Motion {
            delta: Delta { dx, dy: 0.0 },
            native: false,
            plain: true,
        },
        held: None,
    }
}

fn native(sequence: u64, x: f64, dx: f64, generation: u64) -> RouteInput {
    let mut input = motion(sequence, x, dx, generation);
    input.kind = InputKind::Motion {
        delta: Delta { dx, dy: 0.0 },
        native: true,
        plain: true,
    };
    input
}

fn key(sequence: u64, down: bool, code: u16, generation: u64) -> RouteInput {
    RouteInput {
        sequence,
        generation,
        at: LocalPoint { x: 50.0, y: 50.0 },
        kind: if down {
            InputKind::KeyDown { repeat: false }
        } else {
            InputKind::KeyUp
        },
        held: Some((HeldInput::Key(code), down)),
    }
}

fn device(t: &Topology, position: Position) -> DeviceId {
    t.panels[position.panel].device
}

fn targets(pairs: &[(DeviceId, DeviceId)]) -> BTreeMap<DeviceId, DeviceId> {
    pairs.iter().copied().collect()
}

// ---------------------------------------------------------------------------
// Ported Flowbar arbitration tests (R139 item 22)
// ---------------------------------------------------------------------------

#[test]
fn native_motion_uses_accelerated_position_and_still_finds_remote_edges() {
    let t = two();
    let mut s = Session::new();
    s.route(&t, &A, &native(1, 50.0, 2.0, 0), &none(), &none())
        .unwrap();
    let moved = s
        .route(&t, &A, &native(2, 80.0, 2.0, 1), &none(), &none())
        .unwrap();
    // Not 52: macOS already accelerated it.
    assert_eq!(moved.position.point.x, 80.0);
    let crossed = s
        .route(&t, &A, &native(3, 99.0, 2.0, 1), &none(), &none())
        .unwrap();
    assert_eq!(device(&t, crossed.position), B);
    let returned = s
        .route(&t, &A, &motion(4, 99.0, -10.0, 1), &none(), &none())
        .unwrap();
    assert_eq!(device(&t, returned.position), A);
    let blocked = s
        .route(&t, &A, &native(5, 0.0, -2.0, 1), &none(), &none())
        .unwrap();
    assert_eq!(blocked.position.point.x, 0.0);
}

#[test]
fn native_multi_display_motion_does_not_skip_an_interleaved_peer() {
    let t = Topology::new(vec![
        panel(A, 0.0),
        panel(B, 100.0),
        panel_at(A, 200.0, 0.0, 100.0),
    ]);
    assert!(t.validate().is_ok());
    let mut s = Session::new();
    s.route(&t, &A, &native(1, 95.0, 1.0, 0), &none(), &none())
        .unwrap();
    let crossed = s
        .route(&t, &A, &native(2, 105.0, 10.0, 1), &none(), &none())
        .unwrap();
    assert_eq!(device(&t, crossed.position), B);
}

#[test]
fn same_source_can_leave_and_return_across_the_actual_laptop_seam() {
    let main = Panel {
        id: "mac-a:main".into(),
        device: A,
        name: "Mac-A".into(),
        local: Rect::new(0.0, 0.0, 1728.0, 1117.0),
        frame: Rect::new(0.0, 0.0, 1728.0, 1117.0),
    };
    let external = Panel {
        id: "mac-a:external".into(),
        device: A,
        name: "Mac-A".into(),
        local: Rect::new(-192.0, -1080.0, 1920.0, 1080.0),
        frame: Rect::new(-192.0, -1080.0, 1920.0, 1080.0),
    };
    let laptop = Panel {
        id: "mac-b:main".into(),
        device: B,
        name: "Mac-B".into(),
        local: Rect::new(0.0, 0.0, 1728.0, 1117.0),
        frame: Rect::new(1728.0, 0.0, 1728.0, 1117.0),
    };
    let t = Topology::new(vec![main, external, laptop]);
    assert!(t.validate().is_ok());
    let mut s = Session::new();
    let mut claim = motion(1, 20.0, 1.0, 0);
    claim.at.y = 700.0;
    s.route(&t, &B, &claim, &none(), &none()).unwrap();
    let mut sequence = 1;
    for _ in 0..20 {
        sequence += 1;
        let left = s
            .route(&t, &B, &motion(sequence, 0.0, -400.0, 1), &none(), &none())
            .unwrap();
        assert_eq!(left.position.panel, 0);
        sequence += 1;
        let right = s
            .route(&t, &B, &motion(sequence, 0.0, 400.0, 1), &none(), &none())
            .unwrap();
        assert_eq!(right.position.panel, 2);
        let local = t.panels[2].local_point(right.position.point);
        assert!((local.x - 20.0).abs() < 0.1, "{local:?}");
        assert_eq!(right.generation, 1);
    }
    // The external display above does not touch the laptop's edge.
    let from = Position {
        panel: 1,
        point: DeskPoint {
            x: 1700.0,
            y: -500.0,
        },
    };
    let moved = t.moved(from, Delta { dx: 100.0, dy: 0.0 }, &none());
    assert_eq!(moved.panel, 1);
}

#[test]
fn takeover_releases_old_target_and_rejects_queued_old_owner_input() {
    let t = two();
    let mut s = Session::new();
    let n = &none();
    assert_eq!(
        s.route(&t, &A, &motion(1, 50.0, 1.0, 0), n, n)
            .unwrap()
            .generation,
        1
    );
    let moved = s.route(&t, &A, &motion(2, 50.0, 70.0, 0), n, n).unwrap();
    assert_eq!(device(&t, moved.position), B);
    let takeover = s.route(&t, &B, &key(1, true, 0x00, 1), n, n).unwrap();
    assert_eq!(takeover.reset_device, Some(B));
    assert_eq!(takeover.generation, 2);
    assert!(s.route(&t, &A, &motion(3, 50.0, 5.0, 1), n, n).is_none());
    assert!(s.route(&t, &A, &key(4, false, 0x00, 2), n, n).is_none());
    assert_eq!(
        s.route(&t, &A, &motion(5, 50.0, 1.0, 2), n, n)
            .unwrap()
            .generation,
        3
    );
    assert!(s.route(&t, &A, &motion(5, 50.0, 1.0, 3), n, n).is_none());
    assert!(
        s.route(&t, &UNKNOWN, &motion(10, 50.0, 1.0, 3), n, n)
            .is_none()
    );
}

#[test]
fn simultaneous_sources_keep_their_own_positions_and_do_not_steal_busy_screens() {
    let mut s = Streams::new(three());
    for source in [A, B, C] {
        s.route(&source, &motion(1, 50.0, 1.0, 0), 0).unwrap();
    }
    assert_eq!(s.targets(), targets(&[(A, A), (B, B), (C, C)]));
    let blocked = s.route(&A, &motion(2, 50.0, 500.0, 0), 100 * MS).unwrap();
    assert_eq!(s.device_at(blocked.position), Some(A));
    assert_eq!(s.position(&B).unwrap().point.x, 150.0);
    assert_eq!(s.position(&C).unwrap().point.x, 250.0);
    let over = s.route(&A, &motion(3, 50.0, 20.0, 0), 2 * SEC).unwrap();
    assert_eq!(s.device_at(over.position), Some(B));
    assert_eq!(s.targets(), targets(&[(A, B), (C, C)]));
    let stays = s.route(&C, &motion(2, 50.0, -100.0, 0), 10 * SEC).unwrap();
    assert_eq!(s.device_at(stays.position), Some(C));
    let back = s.route(&A, &motion(4, 50.0, -30.0, 0), 11 * SEC).unwrap();
    assert_eq!(s.device_at(back.position), Some(A));
}

#[test]
fn held_keys_prevent_idle_takeover_and_release_cannot_claim() {
    let mut s = Streams::new(three());
    s.route(&B, &key(1, true, 55, 0), 0).unwrap();
    s.route(&A, &motion(1, 50.0, 1.0, 0), 0).unwrap();
    s.route(&A, &motion(2, 50.0, 80.0, 0), 20 * SEC).unwrap();
    assert_eq!(s.targets().get(&A), Some(&A));
    s.route(&B, &key(2, false, 55, 0), 21 * SEC).unwrap();
    s.route(&A, &motion(3, 50.0, 80.0, 0), 23 * SEC).unwrap();
    assert_eq!(s.targets().get(&A), Some(&B));
    assert!(s.route(&B, &key(3, false, 0x00, 2), 24 * SEC).is_none());
}

#[test]
fn a_macs_own_input_takes_it_back_from_the_stream_controlling_it() {
    let mut s = Streams::new(three());
    // A's mouse went over to B and stays there.
    s.route(&A, &motion(1, 50.0, 1.0, 0), 0).unwrap();
    s.route(&A, &motion(2, 50.0, 100.0, 0), 100 * MS).unwrap();
    assert_eq!(s.targets(), targets(&[(A, B)]));
    // Neither a key release nor an event from before A arrived claims B.
    assert!(s.route(&B, &key(1, false, 0x00, 0), 200 * MS).is_none());
    assert!(s.route(&B, &motion(2, 50.0, 1.0, 7), 200 * MS).is_none());
    assert_eq!(s.targets(), targets(&[(A, B)]));
    // B's trackpad does: A's stream ends, and the keys it held on B are
    // released.
    let mut trackpad = motion(3, 30.0, 0.0, 0);
    trackpad.kind = InputKind::Motion {
        delta: Delta { dx: 0.0, dy: 1.0 },
        native: false,
        plain: true,
    };
    let back = s.route(&B, &trackpad, 300 * MS).unwrap();
    assert_eq!(s.device_at(back.position), Some(B));
    assert_eq!(back.position.point.x, 130.0);
    assert_eq!(back.reset_devices, BTreeSet::from([B]));
    assert_eq!(back.ended, vec![(A, B)]);
    assert_eq!(s.targets(), targets(&[(B, B)]));
    // B's mouse can now go over to A, the Mac whose stream it ended.
    let over = s.route(&B, &motion(4, 50.0, -40.0, 0), 400 * MS).unwrap();
    assert_eq!(s.device_at(over.position), Some(A));
    assert_eq!(s.targets(), targets(&[(B, A)]));
    // And A's own mouse takes A back the same way.
    let generation = s.generation(&A);
    let home = s
        .route(&A, &motion(3, 50.0, 1.0, generation), 500 * MS)
        .unwrap();
    assert_eq!(s.device_at(home.position), Some(A));
    assert_eq!(home.reset_devices, BTreeSet::from([A]));
    assert_eq!(s.targets(), targets(&[(A, A)]));
}

#[test]
fn source_can_continue_while_its_home_is_used_by_another_stream() {
    let mut s = Streams::new(three());
    s.route(&B, &motion(1, 50.0, 1.0, 0), 0).unwrap();
    s.route(&B, &motion(2, 50.0, 100.0, 0), 100 * MS).unwrap();
    s.route(&A, &motion(1, 50.0, 1.0, 0), 200 * MS).unwrap();
    s.route(&A, &motion(2, 50.0, 100.0, 0), 300 * MS).unwrap();
    assert_eq!(s.targets(), targets(&[(A, B), (B, C)]));
    let on = s.route(&B, &motion(3, 50.0, 10.0, 0), 400 * MS).unwrap();
    assert_eq!(on.position.point.x, 260.0);
    let blocked = s.route(&B, &motion(4, 50.0, -100.0, 0), 500 * MS).unwrap();
    assert_eq!(s.device_at(blocked.position), Some(C));
}

/// R139 item 26.
#[test]
fn claim_rules() {
    let t = two();
    let claims = |input: RouteInput| Session::new().claims(&t, &A, &input);
    let mut input = motion(1, 50.0, 1.0, 0);
    assert!(claims(input));
    input.kind = InputKind::Motion {
        delta: Delta::ZERO,
        native: true,
        plain: true,
    };
    assert!(!claims(input), "zero-delta motion");
    for kind in [
        InputKind::ButtonDown,
        InputKind::Scroll,
        InputKind::KeyDown { repeat: false },
    ] {
        input.kind = kind;
        assert!(claims(input), "{kind:?}");
    }
    for kind in [
        InputKind::ButtonUp,
        InputKind::KeyUp,
        InputKind::KeyDown { repeat: true },
        InputKind::FlagsChanged,
    ] {
        input.kind = kind;
        assert!(!claims(input), "{kind:?}");
    }
    // A stale generation never claims, nor does an invalid point or a
    // source without a display.
    assert!(!claims(motion(1, 50.0, 1.0, 1)));
    assert!(!claims(motion(1, f64::NAN, 1.0, 0)));
    assert!(!claims(motion(1, 50.0, 200_000.0, 0)));
    assert!(!Session::new().claims(&t, &UNKNOWN, &motion(1, 50.0, 1.0, 0)));
    assert!(!claims(motion(0, 50.0, 1.0, 0)));
}

/// R8 item 1 (Flowbar `updateFocus`).
#[test]
fn focus_modes() {
    let mut s = Streams::new(three());
    assert_eq!(s.focus(&A).mode, Mode::Idle);
    s.route(&A, &motion(1, 50.0, 1.0, 0), 0).unwrap();
    assert_eq!(s.focus(&A).mode, Mode::Native);
    s.route(&A, &motion(2, 50.0, 100.0, 0), 0).unwrap();
    let a = s.focus(&A);
    assert_eq!(
        (a.mode, a.outgoing, a.show),
        (Mode::Sending, Some(B), false)
    );
    let b = s.focus(&B);
    assert_eq!(
        (b.mode, b.incoming, b.show),
        (Mode::Receiving, Some(A), true)
    );
    s.cursor_targets.insert(B);
    s.offline.insert(B);
    assert_eq!(s.focus(&A).mode, Mode::Pointing);
    assert_eq!(Mode::Pointing.tap_mode(), TapMode::Suppress);
    assert_eq!(Mode::Receiving.tap_mode(), TapMode::Pass);
}

// ---------------------------------------------------------------------------
// Park point and interruptions
// ---------------------------------------------------------------------------

/// R139 item 18.
#[test]
fn park_point_insets_and_clears_corners() {
    let display = Rect::new(0.0, 0.0, 100.0, 100.0);
    let p = |x, y| LocalPoint { x, y };
    assert_eq!(
        park_point(&display, p(100.0, 50.0), Edge::Right),
        p(98.0, 50.0)
    );
    assert_eq!(park_point(&display, p(0.0, 50.0), Edge::Left), p(2.0, 50.0));
    assert_eq!(park_point(&display, p(40.0, 0.0), Edge::Top), p(40.0, 2.0));
    assert_eq!(
        park_point(&display, p(40.0, 100.0), Edge::Bottom),
        p(40.0, 98.0)
    );
    // Corners keep 16 points of clearance along the edge.
    assert_eq!(
        park_point(&display, p(100.0, 3.0), Edge::Right),
        p(98.0, 16.0)
    );
    assert_eq!(
        park_point(&display, p(100.0, 99.0), Edge::Right),
        p(98.0, 84.0)
    );
    assert_eq!(park_point(&display, p(1.0, 0.0), Edge::Top), p(16.0, 2.0));
    assert_eq!(
        park_point(&display, p(99.0, 100.0), Edge::Bottom),
        p(84.0, 98.0)
    );
    // A secondary display left of the main one, in negative coordinates.
    let left = Rect::new(-1920.0, -200.0, 1920.0, 1080.0);
    assert_eq!(
        park_point(&left, p(-1920.0, -195.0), Edge::Left),
        p(-1918.0, -184.0)
    );
    // Too small for the clearance: the middle of the edge.
    let tiny = Rect::new(0.0, 0.0, 20.0, 3.0);
    assert_eq!(park_point(&tiny, p(20.0, 1.0), Edge::Right), p(18.0, 1.5));
    assert_eq!(park_point(&tiny, p(5.0, 3.0), Edge::Bottom), p(10.0, 1.5));
    // The edge a movement leaves through.
    let frame = Rect::new(100.0, 0.0, 100.0, 100.0);
    let from = DeskPoint { x: 150.0, y: 50.0 };
    assert_eq!(
        exit_edge(&frame, from, Delta { dx: -52.0, dy: 0.0 }),
        Some((Edge::Left, DeskPoint { x: 100.0, y: 50.0 }))
    );
    assert_eq!(
        exit_edge(
            &frame,
            from,
            Delta {
                dx: 10.0,
                dy: 100.0
            }
        ),
        Some((Edge::Bottom, DeskPoint { x: 155.0, y: 100.0 }))
    );
    assert_eq!(exit_edge(&frame, from, Delta::ZERO), None);
    assert_eq!(nearest_edge(&display, p(97.0, 40.0)), Edge::Right);
}

/// R139 item 23 (R87).
#[test]
fn interruptions_stop_after_three_in_sixty_seconds() {
    let mut interruptions = Interruptions::default();
    assert!(!interruptions.record(0));
    assert!(!interruptions.record(10 * SEC));
    assert!(interruptions.record(59 * SEC));
    let mut spaced = Interruptions::default();
    assert!(!spaced.record(0));
    assert!(!spaced.record(30 * SEC));
    assert!(!spaced.record(61 * SEC));
    assert!(spaced.record(62 * SEC));
    spaced.clear();
    assert!(!spaced.record(63 * SEC));
}

// ---------------------------------------------------------------------------
// The engine harness
// ---------------------------------------------------------------------------

/// One Mac: its source and target engines sharing one recording shim.
struct Mac {
    id: DeviceId,
    source: SourceEngine,
    target: TargetEngine,
    shim: FakeShim,
    seq: u64,
}

/// The desk layer, played by the test: it owns arbitration, delivers each
/// engine's output to the target Macs (the target learns each stream's
/// generation on the control path), and reconciles every engine after each
/// step.
struct Desk {
    streams: Streams,
    macs: Vec<Mac>,
    log: Vec<(DeviceId, Outgoing)>,
}

fn rec(cg_type: u32, x: f64, y: f64, dx: f64, dy: f64) -> ShimRecord {
    ShimRecord {
        kind: 0,
        cg_type,
        x,
        y,
        dx,
        dy,
        origin: Origin::Hardware as u8,
        ..ShimRecord::default()
    }
}

fn key_rec(code: u16, down: bool) -> ShimRecord {
    let mut r = rec(if down { 10 } else { 11 }, 0.0, 0.0, 0.0, 0.0);
    r.keycode = code;
    r
}

fn flags_rec(code: u16, event_flags: u64) -> ShimRecord {
    let mut r = rec(12, 0.0, 0.0, 0.0, 0.0);
    r.keycode = code;
    r.flags = event_flags;
    r
}

fn scroll_rec(phase: ScrollPhase, momentum: MomentumPhase) -> ShimRecord {
    let mut r = rec(22, 0.0, 0.0, 0.0, 0.0);
    r.continuous = 1;
    r.px_dy = -4.0;
    r.line_dy = -1.0;
    r.scroll_phase = phase.raw();
    r.momentum_phase = momentum.raw();
    r
}

fn notice_rec(notice: Notice, arg: u32) -> ShimRecord {
    ShimRecord {
        kind: 1,
        notice: notice as u16,
        notice_arg: arg,
        ..ShimRecord::default()
    }
}

fn injected(calls: &[Call]) -> Vec<Call> {
    calls
        .iter()
        .filter(|c| {
            matches!(
                c,
                Call::Motion { .. } | Call::Button { .. } | Call::Key { .. } | Call::Scroll { .. }
            )
        })
        .cloned()
        .collect()
}

fn warps(calls: &[Call]) -> Vec<Call> {
    calls
        .iter()
        .filter(|c| matches!(c, Call::Warp(..)))
        .cloned()
        .collect()
}

fn lp(x: f64, y: f64) -> LocalPoint {
    LocalPoint { x, y }
}

impl Desk {
    fn new(topology: Topology) -> Desk {
        assert_eq!(topology.validate(), Ok(()));
        let mut devices: Vec<DeviceId> = topology.panels.iter().map(|p| p.device).collect();
        devices.sort();
        devices.dedup();
        let streams = Streams::new(topology);
        let macs = devices
            .into_iter()
            .map(|id| {
                let mut mac = Mac {
                    id,
                    source: SourceEngine::new(id),
                    target: TargetEngine::new(id, TargetConfig::default()),
                    shim: FakeShim::default(),
                    seq: 0,
                };
                mac.source.arm(&mut mac.shim, EPOCH, &streams);
                mac.shim.take();
                mac
            })
            .collect();
        Desk {
            streams,
            macs,
            log: Vec::new(),
        }
    }

    fn index(&self, id: DeviceId) -> usize {
        self.macs.iter().position(|m| m.id == id).unwrap()
    }

    fn mac(&mut self, id: DeviceId) -> &mut Mac {
        let i = self.index(id);
        &mut self.macs[i]
    }

    fn mode(&mut self, id: DeviceId) -> Mode {
        self.mac(id).source.mode()
    }

    fn take(&mut self, id: DeviceId) -> Vec<Call> {
        self.mac(id).shim.take()
    }

    fn take_log(&mut self) -> Vec<(DeviceId, Outgoing)> {
        std::mem::take(&mut self.log)
    }

    /// One hardware record as the shim would decide it: suppressed while
    /// its mode is Suppress, passed otherwise.
    fn hw(&mut self, id: DeviceId, r: ShimRecord, now: u64) {
        let mode = self.mac(id).shim.mode;
        let disposition = match mode {
            TapMode::Pass => Disposition::Passed,
            TapMode::Suppress => Disposition::Suppressed,
        };
        self.feed(id, r, disposition, None, now);
    }

    fn feed(
        &mut self,
        id: DeviceId,
        mut r: ShimRecord,
        disposition: Disposition,
        mode_gen: Option<u64>,
        now: u64,
    ) {
        let i = self.index(id);
        let mac = &mut self.macs[i];
        mac.seq += 1;
        r.seq = mac.seq;
        r.mode_gen = mode_gen.unwrap_or(mac.shim.generation);
        r.disposition = disposition as u8;
        if r.t_capture_ns == 0 {
            r.t_capture_ns = now;
        }
        let mut out = Vec::new();
        mac.source
            .handle_record(&mut mac.shim, &mut self.streams, &r, now, &mut out);
        mac.source.end_batch(&mut mac.shim, now);
        self.settle(id, out, now);
    }

    /// A native (passed) motion to local (x, 50).
    fn native(&mut self, id: DeviceId, x: f64, dx: f64, now: u64) {
        self.mac(id).shim.cursor = lp(x, 50.0);
        self.feed(id, rec(5, x, 50.0, dx, 0.0), Disposition::Passed, None, now);
    }

    /// A suppressed motion at the parked cursor.
    fn parked(&mut self, id: DeviceId, dx: f64, now: u64) {
        let at = self.mac(id).shim.cursor;
        let r = rec(5, at.x, at.y, dx, 0.0);
        self.feed(id, r, Disposition::Suppressed, None, now);
    }

    fn tick(&mut self, id: DeviceId, now: u64) {
        let mut out = Vec::new();
        self.mac(id).source.tick(now, &mut out);
        self.settle(id, out, now);
    }

    fn with_source(
        &mut self,
        id: DeviceId,
        now: u64,
        f: impl FnOnce(&mut SourceEngine, &mut FakeShim, &mut Streams, &mut Vec<Outgoing>),
    ) {
        let i = self.index(id);
        let mut out = Vec::new();
        let mac = &mut self.macs[i];
        f(&mut mac.source, &mut mac.shim, &mut self.streams, &mut out);
        self.settle(id, out, now);
    }

    fn settle(&mut self, from: DeviceId, out: Vec<Outgoing>, now: u64) {
        let mut pending = vec![(from, out)];
        for i in 0..self.macs.len() {
            let mac = &mut self.macs[i];
            let mut out = Vec::new();
            mac.source
                .sync(&mut mac.shim, &mut self.streams, now, &mut out);
            pending.push((mac.id, out));
        }
        for (from, out) in pending {
            for o in out {
                self.log.push((from, o.clone()));
                self.deliver(from, o, now);
            }
        }
    }

    fn panels(&self, id: DeviceId) -> Vec<Panel> {
        self.streams
            .topology()
            .panels
            .iter()
            .filter(|p| p.device == id)
            .cloned()
            .collect()
    }

    fn deliver(&mut self, from: DeviceId, o: Outgoing, now: u64) {
        match o {
            Outgoing::Input { target, event } => {
                let panels = self.panels(target);
                let mac = self.mac(target);
                mac.target.set_dissociated(mac.source.dissociated());
                mac.target
                    .open_stream(&mut mac.shim, &from, event.epoch, event.generation, now)
                    .unwrap();
                let _ = mac.target.receive(
                    &mut mac.shim,
                    &Gates::OPEN,
                    &panels,
                    &from,
                    &event,
                    64,
                    now,
                );
            }
            Outgoing::Release { target, event } => {
                let panels = self.panels(target);
                let mac = self.mac(target);
                let _ = mac.target.receive(
                    &mut mac.shim,
                    &Gates::OPEN,
                    &panels,
                    &from,
                    &event,
                    64,
                    now,
                );
            }
            Outgoing::Place { target, at } => {
                let panels = self.panels(target);
                let mac = self.mac(target);
                mac.target.place(&mut mac.shim, &panels, at, true);
            }
            Outgoing::Ended { source, device } => {
                let mac = self.mac(device);
                mac.target
                    .release_stream(&mut mac.shim, &source, ReleaseTrigger::TakenBack);
            }
            Outgoing::Escape(_) | Outgoing::DisplaysChanged => {}
        }
    }

    /// A claims its own Mac at local 50 and crosses right onto the next
    /// panel with a native motion at its right edge; returns the park
    /// point.
    fn cross_right(&mut self, id: DeviceId, now: u64) -> LocalPoint {
        self.native(id, 50.0, 2.0, now);
        self.native(id, 99.0, 2.0, now + MS);
        assert!(self.mode(id).sends());
        self.mac(id).source.park().unwrap()
    }
}

fn released_to(log: &[(DeviceId, Outgoing)], to: DeviceId) -> usize {
    log.iter()
        .filter(|(_, o)| {
            matches!(o, Outgoing::Release { target, event }
                if *target == to && event.body == DeskBody::ReleaseAll)
        })
        .count()
}

fn inputs_to(log: &[(DeviceId, Outgoing)], to: DeviceId) -> Vec<DeskBody> {
    log.iter()
        .filter_map(|(_, o)| match o {
            Outgoing::Input { target, event } if *target == to => Some(event.body),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Engine tests
// ---------------------------------------------------------------------------

/// Flowbar `nativeLocalEventsAreNotReinjectedAndRemoteHandoffsStillWork`,
/// engine half (R106, R107, R117; R139 item 21).
#[test]
fn native_local_events_are_not_reinjected_and_remote_handoffs_still_work() {
    let mut desk = Desk::new(two());
    // A's native motion and a key that already acted locally: nothing is
    // injected and nothing is warped.
    desk.native(A, 50.0, 2.0, 0);
    desk.native(A, 80.0, 2.0, MS);
    desk.hw(A, key_rec(0x00, true), 2 * MS);
    desk.hw(A, key_rec(0x00, false), 3 * MS);
    let calls = desk.take(A);
    assert!(
        injected(&calls).is_empty() && warps(&calls).is_empty(),
        "{calls:?}"
    );
    assert_eq!(desk.mode(A), Mode::Native);
    // A remote handoff still works.
    desk.native(A, 99.0, 2.0, 4 * MS);
    assert_eq!(injected(&desk.take(B)).len(), 1);
    assert_eq!(desk.mode(B), Mode::Receiving);
    assert_eq!(desk.mode(A), Mode::Sending);
    // Coming back re-injects the suppressed event at home.
    desk.take(A);
    desk.parked(A, -10.0, 5 * MS);
    let calls = desk.take(A);
    assert_eq!(injected(&calls).len(), 1, "{calls:?}");
    assert_eq!(desk.mode(A), Mode::Native);
    assert_eq!(desk.mode(B), Mode::Idle);
    assert_eq!(desk.mac(A).source.counters().reinjected, 1);
    // Native again: no further injection, no warps.
    desk.native(A, 50.0, 2.0, SEC);
    let calls = desk.take(A);
    assert!(
        injected(&calls).is_empty() && warps(&calls).is_empty(),
        "{calls:?}"
    );
    // B's own input takes B; after A idles for 1.5 s, B's native motion at
    // its left edge crosses onto A.
    desk.native(B, 50.0, 2.0, SEC + 100 * MS);
    assert_eq!(desk.mode(B), Mode::Native);
    desk.take(A);
    desk.take(B);
    desk.native(B, 0.0, -2.0, 3 * SEC);
    assert_eq!(desk.mode(A), Mode::Receiving);
    assert_eq!(desk.mode(B), Mode::Sending);
    assert_eq!(injected(&desk.take(A)).len(), 1);
    // B comes back with a suppressed motion, which is re-injected on B.
    desk.take(B);
    desk.parked(B, 10.0, 3 * SEC + MS);
    assert_eq!(injected(&desk.take(B)).len(), 1);
    assert_eq!(desk.mode(B), Mode::Native);
    assert_eq!(desk.mode(A), Mode::Idle);
}

/// R139 item 17 (R112, R113, R114, R116).
#[test]
fn crossing_call_order_and_return_call_order() {
    let mut desk = Desk::new(two());
    desk.native(A, 50.0, 2.0, 0);
    desk.take(A);
    desk.take_log();
    desk.native(A, 99.0, 2.0, MS);
    let g = desk.mac(A).shim.generation;
    assert_eq!(
        desk.take(A),
        vec![
            Call::SetMode(TapMode::Suppress, g),
            Call::Associate(false),
            Call::Warp(lp(98.0, 50.0), false),
            Call::CursorHide,
        ]
    );
    // The first event on the target is a motion to the entry point, then
    // the Caps Lock state.
    assert_eq!(
        inputs_to(&desk.take_log(), B),
        vec![
            DeskBody::Motion {
                at: DeskPoint { x: 101.0, y: 50.0 },
                delta: Delta { dx: 2.0, dy: 0.0 },
            },
            DeskBody::Lock {
                locks: Locks { caps: false },
            },
        ]
    );
    assert_eq!(
        desk.take(B),
        vec![Call::Motion {
            at: lp(1.0, 50.0),
            delta: Delta { dx: 2.0, dy: 0.0 },
            drag: None,
            click: 0,
            flags: 0,
        }]
    );
    assert_eq!(desk.mac(A).source.cursor(), CursorVisibility::HideRequested);
    // Return: releases on the remote target first, then warp to the entry
    // point, associate, show, pass; then the re-injected motion.
    desk.parked(A, -10.0, 2 * MS);
    let log = desk.take_log();
    assert_eq!(released_to(&log, B), 1);
    let g = desk.mac(A).shim.generation;
    // Traversal enters Mac-A just inside its right edge (99.999) and goes
    // on by the rest of the delta.
    let position = desk.streams.position(&A).unwrap();
    let entry = desk.streams.topology().panels[position.panel].local_point(position.point);
    assert!(
        (entry.x - 91.0).abs() < 0.01 && entry.y == 50.0,
        "{entry:?}"
    );
    assert_eq!(
        desk.take(A),
        vec![
            Call::Warp(entry, false),
            Call::Associate(true),
            Call::CursorShow,
            Call::SetMode(TapMode::Pass, g),
            Call::Motion {
                at: entry,
                delta: Delta { dx: -10.0, dy: 0.0 },
                drag: None,
                click: 0,
                flags: 0,
            },
        ]
    );
    assert_eq!(desk.mac(A).source.park(), None);
    assert!(!desk.mac(A).source.dissociated());
}

/// R139 item 21 (R106, R107).
#[test]
fn transition_window_dispositions() {
    let mut desk = Desk::new(two());
    desk.cross_right(A, 0);
    desk.take(B);
    // Already acted locally: a passed key is not forwarded, passed motion
    // is.
    desk.feed(A, key_rec(0x01, true), Disposition::Passed, None, 10 * MS);
    desk.feed(
        A,
        rec(5, 99.0, 50.0, 2.0, 0.0),
        Disposition::Passed,
        None,
        11 * MS,
    );
    assert_eq!(desk.mac(A).source.counters().transition_leaks, 1);
    let calls = injected(&desk.take(B));
    assert!(
        matches!(calls.as_slice(), [Call::Motion { .. }]),
        "{calls:?}"
    );
    // Suppressed events routed home are re-injected in order.
    desk.parked(A, -10.0, 12 * MS);
    desk.hw(A, key_rec(0x00, true), 13 * MS);
    // The shim already passes again; this down was decided before that.
    desk.feed(
        A,
        key_rec(0x02, true),
        Disposition::Suppressed,
        None,
        14 * MS,
    );
    desk.feed(
        A,
        key_rec(0x02, false),
        Disposition::Suppressed,
        None,
        15 * MS,
    );
    let calls = injected(&desk.take(A));
    let summary: Vec<(u16, bool)> = calls
        .iter()
        .filter_map(|c| match c {
            Call::Key { vk, down, .. } => Some((*vk, *down)),
            _ => None,
        })
        .collect();
    assert!(matches!(calls[0], Call::Motion { .. }));
    assert_eq!(summary, vec![(0x02, true), (0x02, false)]);
    assert_eq!(desk.mac(A).source.counters().reinjected, 3);
    // A passed up whose down was re-injected follows it.
    desk.feed(
        A,
        key_rec(0x03, true),
        Disposition::Suppressed,
        None,
        16 * MS,
    );
    desk.feed(A, key_rec(0x03, false), Disposition::Passed, None, 17 * MS);
    let calls = injected(&desk.take(A));
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(!desk.mac(A).source.forwarded().holds_anything());
}

/// R139 item 19 (R111).
#[test]
fn no_crossing_while_button_held() {
    let mut desk = Desk::new(two());
    desk.native(A, 50.0, 2.0, 0);
    desk.feed(
        A,
        rec(1, 60.0, 50.0, 0.0, 0.0),
        Disposition::Passed,
        None,
        MS,
    );
    desk.feed(
        A,
        rec(6, 99.0, 50.0, 2.0, 0.0),
        Disposition::Passed,
        None,
        2 * MS,
    );
    assert_eq!(desk.mode(A), Mode::Native);
    assert!(desk.take(B).is_empty());
    desk.feed(
        A,
        rec(2, 99.0, 50.0, 0.0, 0.0),
        Disposition::Passed,
        None,
        3 * MS,
    );
    desk.native(A, 99.0, 2.0, 4 * MS);
    assert_eq!(desk.mode(A), Mode::Sending);
    // On the target too: a drag cannot carry the stream back.
    desk.hw(A, rec(1, 98.0, 50.0, 0.0, 0.0), 5 * MS);
    desk.hw(A, rec(6, 98.0, 50.0, -50.0, 0.0), 6 * MS);
    assert_eq!(desk.mode(A), Mode::Sending);
    let calls = injected(&desk.take(B));
    assert!(
        matches!(
            calls.last(),
            Some(Call::Motion {
                drag: Some(Button::Left),
                click: 1,
                ..
            })
        ),
        "{calls:?}"
    );
    desk.hw(A, rec(2, 98.0, 50.0, 0.0, 0.0), 7 * MS);
    desk.hw(A, rec(5, 98.0, 50.0, -10.0, 0.0), 8 * MS);
    assert_eq!(desk.mode(A), Mode::Native);
}

/// R139 item 20 (R120), source half; the target half is in `target`.
#[test]
fn keepalive_release_after_one_second() {
    let mut desk = Desk::new(two());
    desk.cross_right(A, 0);
    desk.hw(A, key_rec(0x00, true), 10 * MS);
    desk.take_log();
    desk.tick(A, 100 * MS);
    assert!(inputs_to(&desk.take_log(), B).is_empty());
    desk.tick(A, 260 * MS);
    assert_eq!(inputs_to(&desk.take_log(), B), vec![DeskBody::Held]);
    assert_eq!(desk.mac(A).source.counters().keepalives, 1);
    // B heard the keepalive at 260 ms: not expired at 1.2 s, expired at
    // 1.26 s.
    let mac = desk.mac(B);
    mac.shim.take();
    mac.target.tick(&mut mac.shim, 1_200 * MS);
    assert!(mac.shim.take().is_empty());
    mac.target.tick(&mut mac.shim, 1_260 * MS);
    assert!(matches!(
        mac.shim.take().first(),
        Some(Call::ReleaseAll(_, steps)) if steps == &vec![crate::held::ReleaseStep::Key(0x00)]
    ));
    let expired = ReleaseTrigger::KeepaliveExpired.index();
    assert_eq!(mac.target.counters().releases[expired], 1);
    // Nothing held after the up: no keepalive.
    desk.hw(A, key_rec(0x00, false), 1_300 * MS);
    desk.take_log();
    desk.tick(A, 2 * SEC);
    assert!(inputs_to(&desk.take_log(), B).is_empty());
}

/// R139 item 14 (R119).
#[test]
fn repeat_policy() {
    let mut desk = Desk::new(two());
    desk.cross_right(A, 0);
    desk.take(B);
    let mut repeat = key_rec(0x00, true);
    repeat.autorepeat = 1;
    desk.hw(A, key_rec(0x00, true), 10 * MS);
    desk.hw(A, repeat, 20 * MS);
    desk.hw(A, key_rec(0x00, false), 30 * MS);
    desk.hw(A, repeat, 40 * MS);
    let keys: Vec<(bool, bool)> = injected(&desk.take(B))
        .iter()
        .filter_map(|c| match c {
            Call::Key { down, repeat, .. } => Some((*down, *repeat)),
            _ => None,
        })
        .collect();
    assert_eq!(keys, vec![(true, false), (true, true), (false, false)]);
    assert_eq!(desk.mac(A).source.counters().repeats_dropped, 1);
}

/// R139 item 8, the trigger half: moving on, returning and being taken
/// back each release the stream on the target it left (R96).
#[test]
fn release_triggers_in_state_machine() {
    let mut desk = Desk::new(three());
    desk.cross_right(A, 0);
    desk.hw(A, key_rec(0x00, true), 10 * MS);
    desk.take(B);
    // Moved on to C.
    desk.parked(A, 100.0, 20 * MS);
    assert_eq!(desk.streams.target(&A), Some(C));
    assert_eq!(
        desk.take(B),
        vec![
            Call::ReleaseAll(
                Some(lp(1.0, 50.0)),
                vec![crate::held::ReleaseStep::Key(0x00)]
            ),
            // R122: the release is verified.
            Call::KeyState(0x00),
        ]
    );
    // The key is not held on C: its up is not forwarded there.
    desk.hw(A, key_rec(0x00, false), 21 * MS);
    let calls = injected(&desk.take(C));
    assert!(
        calls.iter().all(|c| !matches!(c, Call::Key { .. })),
        "{calls:?}"
    );
    // Returned home through B.
    desk.hw(A, key_rec(0x01, true), 22 * MS);
    desk.take(C);
    desk.parked(A, -200.0, 30 * MS);
    assert_eq!(desk.streams.target(&A), Some(A));
    assert!(matches!(desk.take(C).first(), Some(Call::ReleaseAll(..))));
    let releases = desk.mac(A).source.counters().releases;
    assert_eq!(releases[ReleaseTrigger::Moved.index()], 1);
    assert_eq!(releases[ReleaseTrigger::Returned.index()], 1);
    // Taken back: A crosses again, through B onto C, and C's own input
    // ends A's stream there.
    desk.hw(A, key_rec(0x01, false), 31 * MS);
    desk.native(A, 50.0, 2.0, 40 * MS);
    desk.native(A, 99.0, 150.0, 41 * MS);
    assert_eq!(desk.streams.target(&A), Some(C));
    desk.hw(A, key_rec(0x00, true), 43 * MS);
    desk.take(C);
    desk.native(C, 30.0, 1.0, 50 * MS);
    assert_eq!(desk.streams.target(&C), Some(C));
    assert!(matches!(desk.take(C).first(), Some(Call::ReleaseAll(..))));
    let taken = ReleaseTrigger::TakenBack.index();
    assert_eq!(desk.mac(A).source.counters().releases[taken], 1);
    assert_eq!(desk.mac(C).target.counters().releases[taken], 1);
    assert_eq!(desk.mode(A), Mode::Idle);
}

/// Takeover at the engine level (Flowbar
/// `aMacsOwnInputTakesItBackFromTheStreamControllingIt` and
/// `takeoverReleasesOldTargetAndRejectsQueuedOldOwnerInput`): the old
/// owner's queued input cannot reclaim; its next input claims its own Mac.
#[test]
fn a_macs_own_input_takes_it_back_in_the_engine() {
    let mut desk = Desk::new(two());
    desk.cross_right(A, 0);
    let suppress_gen = desk.mac(A).shim.generation;
    desk.hw(A, key_rec(0x00, true), 10 * MS);
    desk.take(A);
    desk.take(B);
    desk.native(B, 30.0, 1.0, 20 * MS);
    assert_eq!(desk.mode(B), Mode::Native);
    assert_eq!(desk.mode(A), Mode::Idle);
    assert!(matches!(
        desk.take(B).first(),
        Some(Call::ReleaseAll(_, steps)) if steps == &vec![crate::held::ReleaseStep::Key(0x00)]
    ));
    let g = desk.mac(A).shim.generation;
    assert_eq!(
        desk.take(A),
        vec![
            Call::Warp(lp(98.0, 50.0), false),
            Call::Associate(true),
            Call::CursorShow,
            Call::SetMode(TapMode::Pass, g),
        ]
    );
    // Input decided while A was suppressing does not claim.
    let queued = rec(5, 98.0, 50.0, -10.0, 0.0);
    desk.feed(
        A,
        queued,
        Disposition::Suppressed,
        Some(suppress_gen),
        21 * MS,
    );
    assert_eq!(desk.mode(A), Mode::Idle);
    assert_eq!(desk.mac(A).source.counters().unrouted, 1);
    assert!(injected(&desk.take(A)).is_empty());
    // A's next own input claims A.
    desk.native(A, 60.0, 1.0, 22 * MS);
    assert_eq!(desk.mode(A), Mode::Native);
    assert_eq!(desk.mode(B), Mode::Native);
}

/// R139 item 9 (R88–R90, R85).
#[test]
fn escape_chord_policy() {
    let mut desk = Desk::new(two());
    desk.cross_right(A, 0);
    // ⌃⌥⌘Esc is an ordinary key combination while sending.
    let control = flags::CONTROL | flags::DEVICE_LEFT_CONTROL;
    let option = control | flags::ALTERNATE | flags::DEVICE_LEFT_ALTERNATE;
    let command = option | flags::COMMAND | flags::DEVICE_LEFT_COMMAND;
    desk.hw(A, flags_rec(vk::CONTROL, control), 10 * MS);
    desk.hw(A, flags_rec(vk::OPTION, option), 11 * MS);
    desk.hw(A, flags_rec(vk::COMMAND, command), 12 * MS);
    desk.hw(A, key_rec(vk::ESCAPE, true), 13 * MS);
    desk.hw(A, key_rec(vk::ESCAPE, false), 14 * MS);
    desk.hw(A, flags_rec(vk::COMMAND, option), 15 * MS);
    let downs: Vec<u16> = injected(&desk.take(B))
        .iter()
        .filter_map(|c| match c {
            Call::Key { vk, down: true, .. } => Some(*vk),
            _ => None,
        })
        .collect();
    assert_eq!(
        downs,
        vec![vk::CONTROL, vk::OPTION, vk::COMMAND, vk::ESCAPE]
    );
    // ⌃⌥⇧X: the shim matched it (the X never reaches the engine), flipped
    // to Pass and latched; the modifiers forwarded before are released on
    // the target.
    let shift = option | flags::SHIFT | flags::DEVICE_LEFT_SHIFT;
    desk.hw(A, flags_rec(vk::SHIFT, shift), 16 * MS);
    desk.take(A);
    desk.take(B);
    desk.take_log();
    desk.mac(A).shim.latched = true;
    desk.feed(
        A,
        notice_rec(Notice::Chord, 0),
        Disposition::Passed,
        None,
        17 * MS,
    );
    let log = desk.take_log();
    assert_eq!(released_to(&log, B), 1);
    assert!(log.iter().any(|(_, o)| *o
        == Outgoing::Escape(Escape {
            kind: EscapeKind::Chord(0),
            resumes: false,
        })));
    let released = desk.take(B);
    assert!(
        matches!(
            released.as_slice(),
            [Call::ReleaseAll(_, steps), ..] if steps.len() == 3
        ),
        "{released:?}"
    );
    assert_eq!(desk.mode(A), Mode::Disarmed);
    assert_eq!(desk.streams.target(&A), None);
    let calls = desk.take(A);
    assert!(calls.contains(&Call::Associate(true)) && calls.contains(&Call::CursorShow));
    // A key that reaches the engine afterwards is not forwarded.
    desk.feed(
        A,
        key_rec(vk::ANSI_X, true),
        Disposition::Passed,
        None,
        18 * MS,
    );
    assert!(inputs_to(&desk.take_log(), B).is_empty());
    // RESTORED is acknowledged with its id after the batch.
    desk.feed(
        A,
        notice_rec(Notice::Restored, 7),
        Disposition::Passed,
        None,
        19 * MS,
    );
    assert_eq!(desk.take(A), vec![Call::AckRestore(7)]);
    assert!(!desk.mac(A).shim.latched);
}

/// R87, R135: tap-disabled and watchdog escapes resume until the third
/// within 60 s; a tap disabled by the lock screen is a suspension.
#[test]
fn escapes_resume_until_three_interruptions() {
    let mut desk = Desk::new(two());
    let escape = |desk: &mut Desk| {
        desk.take_log()
            .into_iter()
            .find_map(|(_, o)| match o {
                Outgoing::Escape(e) => Some(e),
                _ => None,
            })
            .unwrap()
    };
    desk.cross_right(A, 0);
    desk.feed(
        A,
        notice_rec(Notice::WatchdogExpired, 0),
        Disposition::Passed,
        None,
        SEC,
    );
    assert!(escape(&mut desk).resumes);
    let rearm = |desk: &mut Desk| {
        let streams = desk.streams.clone();
        let mac = desk.mac(A);
        mac.source.arm(&mut mac.shim, EPOCH, &streams);
    };
    rearm(&mut desk);
    desk.feed(
        A,
        notice_rec(Notice::TapDisabledTimeout, 0),
        Disposition::Passed,
        None,
        2 * SEC,
    );
    assert_eq!(
        escape(&mut desk),
        Escape {
            kind: EscapeKind::TapDisabled { by_user: false },
            resumes: true,
        }
    );
    rearm(&mut desk);
    desk.mac(A).shim.console.screen_locked = true;
    desk.feed(
        A,
        notice_rec(Notice::TapDisabledUser, 0),
        Disposition::Passed,
        None,
        3 * SEC,
    );
    assert_eq!(
        escape(&mut desk),
        Escape {
            kind: EscapeKind::Locked,
            resumes: true,
        }
    );
    desk.mac(A).shim.console.screen_locked = false;
    rearm(&mut desk);
    desk.feed(
        A,
        notice_rec(Notice::Overflow, 0),
        Disposition::Passed,
        None,
        4 * SEC,
    );
    assert!(!escape(&mut desk).resumes);
    // Only the first escape found a stream on a target to release.
    let suspended = ReleaseTrigger::Suspended.index();
    let escaped = ReleaseTrigger::Escape.index();
    let releases = desk.mac(A).source.counters().releases;
    assert_eq!((releases[suspended], releases[escaped]), (0, 1));
}

/// R139 item 16 (R133).
#[test]
fn secure_input_policy() {
    let mut desk = Desk::new(two());
    desk.native(A, 50.0, 2.0, 0);
    desk.with_source(A, MS, |s, shim, streams, out| {
        s.set_secure_input(shim, streams, true, MS, out)
    });
    desk.native(A, 99.0, 2.0, 2 * MS);
    assert_eq!(desk.mode(A), Mode::Native);
    assert!(desk.take(B).is_empty());
    desk.with_source(A, 3 * MS, |s, shim, streams, out| {
        s.set_secure_input(shim, streams, false, 3 * MS, out)
    });
    desk.native(A, 99.0, 2.0, 4 * MS);
    assert_eq!(desk.mode(A), Mode::Sending);
    desk.hw(A, key_rec(0x00, true), 5 * MS);
    desk.take(A);
    desk.take(B);
    desk.with_source(A, 6 * MS, |s, shim, streams, out| {
        s.set_secure_input(shim, streams, true, 6 * MS, out)
    });
    assert_eq!(desk.mode(A), Mode::Native);
    assert!(matches!(desk.take(B).first(), Some(Call::ReleaseAll(..))));
    let calls = desk.take(A);
    assert_eq!(calls[0], Call::Warp(lp(98.0, 50.0), false));
    assert_eq!(calls[1], Call::Associate(true));
    assert_eq!(
        desk.mac(A).source.counters().releases[ReleaseTrigger::SecureInput.index()],
        1
    );
}

/// R139 item 35 (R146).
#[test]
fn remote_viewer_exclusion() {
    let mut desk = Desk::new(two());
    desk.native(A, 50.0, 2.0, 0);
    desk.with_source(A, MS, |s, shim, streams, out| {
        s.set_remote_viewer_capture(shim, streams, true, MS, out)
    });
    desk.native(A, 99.0, 2.0, 2 * MS);
    assert_eq!(desk.mode(A), Mode::Native);
    assert!(desk.take(B).is_empty());
    desk.with_source(A, 3 * MS, |s, shim, streams, out| {
        s.set_remote_viewer_capture(shim, streams, false, 3 * MS, out)
    });
    desk.native(A, 99.0, 2.0, 4 * MS);
    assert_eq!(desk.mode(A), Mode::Sending);
}

/// R139 item 28 (R70, R115).
#[test]
fn association_check_in_engine() {
    let mut desk = Desk::new(two());
    let park = desk.cross_right(A, 0);
    desk.take(A);
    let far = |desk: &mut Desk, now| {
        desk.feed(
            A,
            rec(5, 60.0, 50.0, 0.5, 0.0),
            Disposition::Suppressed,
            None,
            now,
        );
    };
    let near = |desk: &mut Desk, now| {
        desk.feed(
            A,
            rec(5, park.x - 1.0, park.y, 0.5, 0.0),
            Disposition::Suppressed,
            None,
            now,
        );
    };
    far(&mut desk, 10 * MS);
    far(&mut desk, 11 * MS);
    near(&mut desk, 12 * MS);
    far(&mut desk, 13 * MS);
    far(&mut desk, 14 * MS);
    assert!(!desk.mac(A).source.dissociation_ineffective());
    assert!(warps(&desk.take(A)).is_empty());
    far(&mut desk, 15 * MS);
    assert!(desk.mac(A).source.dissociation_ineffective());
    // The fallback re-warps after a batch of motion, at most every 8 ms.
    assert_eq!(warps(&desk.take(A)), vec![Call::Warp(park, false)]);
    far(&mut desk, 20 * MS);
    assert!(warps(&desk.take(A)).is_empty());
    far(&mut desk, 23 * MS);
    assert_eq!(warps(&desk.take(A)), vec![Call::Warp(park, false)]);
    far(&mut desk, 40 * MS);
    far(&mut desk, 41 * MS);
    far(&mut desk, 42 * MS);
    let counters = desk.mac(A).source.counters().clone();
    assert_eq!(counters.association_ineffective, 1);
    assert_eq!(counters.park_rewarps, 3);
    // A refused dissociation is direct evidence.
    let mut desk = Desk::new(two());
    desk.mac(A).shim.associate_fails = true;
    let park = desk.cross_right(A, 0);
    assert!(desk.mac(A).source.dissociation_ineffective());
    desk.take(A);
    near(&mut desk, 10 * MS);
    assert_eq!(warps(&desk.take(A)), vec![Call::Warp(park, false)]);
}

/// R139 item 29 (R145).
#[test]
fn sending_while_receiving() {
    // Mac-B left of Mac-A left of Mac-C.
    let t = Topology::new(vec![panel(B, 0.0), panel(A, 100.0), panel(C, 200.0)]);
    let mut desk = Desk::new(t);
    let park = desk.cross_right(A, 0);
    assert_eq!(desk.streams.target(&A), Some(C));
    desk.take(A);
    // B's stream enters A while A sends to C.
    desk.cross_right(B, 2 * SEC);
    assert_eq!(desk.streams.target(&B), Some(A));
    assert!(desk.mac(A).source.incoming());
    let calls = desk.take(A);
    assert_eq!(calls[0], Call::CursorShow);
    // A's own mouse is dissociated: B's motion is followed by a warp.
    assert!(matches!(calls[1], Call::Motion { at, .. } if at == lp(1.0, 50.0)));
    assert_eq!(calls[2], Call::Warp(lp(1.0, 50.0), false));
    assert_eq!(calls.len(), 3);
    // No association check and no park re-warps meanwhile.
    for i in 0..5 {
        let r = rec(5, 30.0, 50.0, 0.5, 0.0);
        desk.feed(A, r, Disposition::Suppressed, None, 3 * SEC + i * 10 * MS);
    }
    assert!(!desk.mac(A).source.dissociation_ineffective());
    assert!(warps(&desk.take(A)).is_empty());
    // B leaves: A parks and hides again, and the check resumes.
    desk.parked(B, -10.0, 4 * SEC);
    assert_eq!(desk.streams.target(&B), Some(B));
    assert_eq!(
        desk.take(A),
        vec![Call::Warp(park, false), Call::CursorHide]
    );
    for i in 0..3 {
        let r = rec(5, 30.0, 50.0, 0.5, 0.0);
        desk.feed(A, r, Disposition::Suppressed, None, 5 * SEC + i * 10 * MS);
    }
    assert!(desk.mac(A).source.dissociation_ineffective());
}

/// R139 item 30 (R108).
#[test]
fn native_warp_correction() {
    // Mac-A's second display sits lower on the desk than macOS places it.
    let t = Topology::new(vec![
        Panel {
            id: "mac-a:1".into(),
            device: A,
            name: "Mac-A".into(),
            local: Rect::new(0.0, 0.0, 100.0, 100.0),
            frame: Rect::new(0.0, 0.0, 100.0, 100.0),
        },
        Panel {
            id: "mac-a:2".into(),
            device: A,
            name: "Mac-A".into(),
            local: Rect::new(100.0, 0.0, 100.0, 100.0),
            frame: Rect::new(100.0, 50.0, 100.0, 100.0),
        },
    ]);
    let mut desk = Desk::new(t);
    desk.feed(
        A,
        rec(5, 95.0, 20.0, 1.0, 0.0),
        Disposition::Passed,
        None,
        0,
    );
    desk.take(A);
    desk.feed(
        A,
        rec(5, 105.0, 20.0, 10.0, 0.0),
        Disposition::Passed,
        None,
        MS,
    );
    let calls = desk.take(A);
    assert_eq!(warps(&calls).len(), 1, "{calls:?}");
    assert!(
        matches!(warps(&calls)[0], Call::Warp(at, true) if (at.x - 99.999).abs() < 1e-6 && at.y == 20.0)
    );
    // A blocked outer edge yields none.
    desk.feed(
        A,
        rec(5, 99.0, 20.0, 2.0, 0.0),
        Disposition::Passed,
        None,
        2 * MS,
    );
    desk.feed(
        A,
        rec(5, 99.0, 20.0, 2.0, 0.0),
        Disposition::Passed,
        None,
        3 * MS,
    );
    assert!(warps(&desk.take(A)).is_empty());
    assert_eq!(desk.mac(A).source.counters().warp_corrections, 1);
}

/// R139 item 31, routing half (R91–R93): an offline Mac is skipped and
/// receives nothing; a locked Mac that accepts placement gets warps only.
#[test]
fn unavailable_mac_is_not_a_destination() {
    let mut desk = Desk::new(three());
    desk.streams.offline.insert(B);
    desk.cross_right(A, 0);
    assert_eq!(desk.streams.target(&A), Some(C));
    assert!(desk.take(B).is_empty());

    let mut desk = Desk::new(three());
    desk.streams.offline.insert(B);
    desk.streams.cursor_targets.insert(B);
    desk.cross_right(A, 0);
    assert_eq!(desk.mode(A), Mode::Pointing);
    desk.hw(A, key_rec(0x00, true), 10 * MS);
    desk.hw(A, rec(1, 98.0, 50.0, 0.0, 0.0), 11 * MS);
    desk.hw(A, rec(2, 98.0, 50.0, 0.0, 0.0), 12 * MS);
    // R139 item 15: no scroll reaches a locked target either.
    desk.hw(
        A,
        scroll_rec(ScrollPhase::Began, MomentumPhase::None),
        12 * MS + MS / 2,
    );
    desk.hw(A, rec(5, 98.0, 50.0, 5.0, 0.0), 13 * MS);
    let calls = desk.take(B);
    assert!(injected(&calls).is_empty(), "{calls:?}");
    assert_eq!(
        warps(&calls),
        vec![
            Call::Warp(lp(1.0, 50.0), false),
            Call::Warp(lp(6.0, 50.0), false)
        ]
    );
    assert_eq!(desk.mac(A).source.counters().pointing_drops, 4);
    // No Caps Lock state goes to a pointing target.
    assert!(
        desk.take_log()
            .iter()
            .all(|(_, o)| !matches!(o, Outgoing::Input { event, .. }
                if matches!(event.body, DeskBody::Lock { .. })))
    );
}

/// R137: Caps Lock travels as a state, with the first event on a target
/// and on every change; a target that refuses it marks sync unsupported.
#[test]
fn caps_lock_travels_as_state() {
    let mut desk = Desk::new(two());
    desk.mac(A).shim.caps = true;
    let streams = desk.streams.clone();
    let mac = desk.mac(A);
    mac.source.arm(&mut mac.shim, EPOCH, &streams);
    desk.cross_right(A, 0);
    let calls = desk.take(B);
    assert_eq!(calls.last(), Some(&Call::SetCapsLock(true)));
    desk.hw(A, flags_rec(vk::CAPS_LOCK, 0), 10 * MS);
    assert_eq!(desk.take(B), vec![Call::SetCapsLock(false)]);
    // Leaving keeps the target's state; coming home sends nothing home.
    desk.take_log();
    desk.parked(A, -10.0, 20 * MS);
    assert!(
        desk.take_log()
            .iter()
            .all(|(_, o)| !matches!(o, Outgoing::Input { event, .. }
                if matches!(event.body, DeskBody::Lock { .. })))
    );
    // Unsupported on the target.
    desk.feed(
        A,
        flags_rec(vk::CAPS_LOCK, flags::ALPHA_SHIFT),
        Disposition::Passed,
        None,
        SEC,
    );
    desk.mac(B).shim.caps_fails = true;
    desk.native(A, 99.0, 2.0, SEC + MS);
    assert!(desk.mac(B).target.caps_unsupported());
}

/// R22, R27, R129, R130, R132, R136: keys travel as portable codes with
/// the source's keyboard type and layout class; the target computes the
/// flags; t_source is the capture time.
#[test]
fn keys_keep_their_keyboard_and_flags_are_computed_by_the_target() {
    let mut desk = Desk::new(two());
    desk.mac(A).shim.layout = macos::LAYOUT_ISO;
    desk.cross_right(A, 0);
    desk.take(B);
    desk.take_log();
    let shift = flags::SHIFT | flags::DEVICE_LEFT_SHIFT;
    desk.hw(A, flags_rec(vk::SHIFT, shift), 10 * MS);
    let mut section = key_rec(0x0A, true);
    section.keyboard_type = 41;
    section.t_capture_ns = 11 * MS + 5;
    section.flags = shift;
    desk.hw(A, section, 11 * MS);
    let mut arrow = key_rec(0x7B, true);
    arrow.flags = flags::ALPHA_SHIFT;
    desk.hw(A, arrow, 12 * MS);
    desk.hw(A, key_rec(0x48, true), 13 * MS);
    desk.hw(A, key_rec(0x68, true), 14 * MS);
    let log = desk.take_log();
    let event = log
        .iter()
        .find_map(|(_, o)| match o {
            Outgoing::Input { event, .. } => match event.body {
                DeskBody::Key { code, kbd, .. } if code == macos::forward(0x0A).unwrap() => {
                    Some((*event, kbd))
                }
                _ => None,
            },
            _ => None,
        })
        .unwrap();
    assert_eq!(
        event.1,
        KeyboardType {
            raw: 41,
            class: LayoutClass::Iso,
        }
    );
    assert_eq!(event.0.t_source, SourceTime(11 * MS + 5));
    let keys: Vec<(u16, u64, u8)> = injected(&desk.take(B))
        .iter()
        .filter_map(|c| match c {
            Call::Key { vk, flags, kbd, .. } => Some((*vk, *flags, *kbd)),
            _ => None,
        })
        .collect();
    let held = Modifiers::EMPTY.with(Modifier::LeftShift);
    assert_eq!(
        keys,
        vec![
            (
                vk::SHIFT,
                macos::injected_flags(held, false, Some(vk::SHIFT)),
                0
            ),
            (0x0A, macos::injected_flags(held, false, Some(0x0A)), 41),
            // The source's AlphaShift is not copied; the arrow's intrinsic
            // bits are the target's.
            (0x7B, macos::injected_flags(held, false, Some(0x7B)), 0),
            (0x48, macos::injected_flags(held, false, Some(0x48)), 0),
            (0x68, macos::injected_flags(held, false, Some(0x68)), 0),
        ]
    );
}

/// R25 item 3, R117, R131, R138: unmapped keys, gestures and records that
/// are not hardware are never forwarded.
#[test]
fn unmapped_gestures_and_synthetic_input_are_not_forwarded() {
    let mut desk = Desk::new(two());
    desk.cross_right(A, 0);
    desk.take(B);
    desk.take_log();
    desk.hw(A, key_rec(0x34, true), 10 * MS);
    desk.hw(A, key_rec(0x34, false), 11 * MS);
    for gesture in [18, 23, 24, 29, 30, 31, 32, 33, 34, 40] {
        desk.hw(A, rec(gesture, 98.0, 50.0, 0.0, 0.0), 12 * MS);
    }
    let mut ours = rec(5, 98.0, 50.0, 1.0, 0.0);
    ours.origin = Origin::Ours as u8;
    desk.hw(A, ours, 13 * MS);
    let mut other = key_rec(0x00, true);
    other.origin = Origin::OtherSynthetic as u8;
    desk.hw(A, other, 14 * MS);
    assert!(inputs_to(&desk.take_log(), B).is_empty());
    assert!(desk.take(B).is_empty());
    let counters = desk.mac(A).source.counters().clone();
    assert_eq!(counters.unmapped_keys[0x34], 2);
    assert_eq!(counters.gestures, 10);
    assert_eq!(counters.invalid_records, 2);
}

/// R139 item 13 in the engine (R127): a gesture that began on Mac-B is
/// cancelled there when the stream comes home, and its rest is dropped.
#[test]
fn scroll_gesture_bound_to_target_in_engine() {
    let mut desk = Desk::new(two());
    desk.cross_right(A, 0);
    desk.take(B);
    desk.hw(
        A,
        scroll_rec(ScrollPhase::Began, MomentumPhase::None),
        10 * MS,
    );
    desk.hw(
        A,
        scroll_rec(ScrollPhase::Changed, MomentumPhase::None),
        11 * MS,
    );
    desk.parked(A, -10.0, 12 * MS);
    desk.feed(
        A,
        scroll_rec(ScrollPhase::Changed, MomentumPhase::None),
        Disposition::Suppressed,
        None,
        13 * MS,
    );
    let phases: Vec<ScrollPhase> = desk
        .take(B)
        .iter()
        .filter_map(|c| match c {
            Call::Scroll { scroll, .. } => Some(scroll.phase),
            _ => None,
        })
        .collect();
    assert_eq!(
        phases,
        vec![
            ScrollPhase::Began,
            ScrollPhase::Changed,
            ScrollPhase::Cancelled
        ]
    );
    let home = injected(&desk.take(A));
    assert!(
        home.iter().all(|c| !matches!(c, Call::Scroll { .. })),
        "{home:?}"
    );
}

// ---------------------------------------------------------------------------
// Streams admitted by the desk layer (R149–R151)
// ---------------------------------------------------------------------------

/// Mac-B alone, as its engine thread runs it: its own arbitration, which
/// never routes another Mac's input, so Mac-A's stream reaches it only
/// through the desk layer's seat (R149), and a [`SimShim`] with a running
/// filtering tap over one 100 × 100 display.
struct Solo {
    clock: SimClock,
    shim: SimShim,
    source: SourceEngine,
    streams: Streams,
}

impl Solo {
    fn new(topology: Topology) -> Solo {
        let clock = SimClock::new();
        let display = ShimDisplay {
            id: 1,
            uuid: "mac-b-display".into(),
            is_main: true,
            is_builtin: false,
            is_mirror_secondary: false,
            bounds: Rect::new(0.0, 0.0, 100.0, 100.0),
        };
        let mut shim = SimShim::new(clock.clone(), vec![display]);
        shim.tap_start(TapLocation::Session, TapOption::Filter, capture_mask(26))
            .unwrap();
        let streams = Streams::new(topology);
        let mut source = SourceEngine::new(B);
        source.arm(&mut shim, EPOCH, &streams);
        shim.take_calls();
        Solo {
            clock,
            shim,
            source,
            streams,
        }
    }

    fn now(&self) -> u64 {
        self.clock.now()
    }

    /// One hardware event at Mac-B's own keyboard or mouse, drained and
    /// handled at once.
    fn hw(&mut self, event: Hardware) -> Vec<Outgoing> {
        self.shim.hardware(event);
        let mut buf = vec![ShimRecord::default(); 8];
        let count = self.shim.drain(&mut buf).unwrap();
        let now = self.now();
        let mut out = Vec::new();
        for record in &buf[..count] {
            self.source
                .handle_record(&mut self.shim, &mut self.streams, record, now, &mut out);
        }
        self.source.end_batch(&mut self.shim, now);
        out
    }

    fn sync(&mut self) -> Vec<Outgoing> {
        let now = self.now();
        let mut out = Vec::new();
        self.source
            .sync(&mut self.shim, &mut self.streams, now, &mut out);
        out
    }

    /// The desk layer seats Mac-A's stream on Mac-B at `at`; then the
    /// engine reconciles, as the next turn of its loop does (R150 item 4).
    fn seat(&mut self, at: DeskPoint) -> (Option<Vec<(DeviceId, DeviceId)>>, Vec<Outgoing>) {
        let now = self.now();
        let ended = self.streams.seat(&A, &B, at, now);
        (ended, self.sync())
    }
}

fn ended_in(out: &[Outgoing]) -> Vec<(DeviceId, DeviceId)> {
    out.iter()
        .filter_map(|o| match o {
            Outgoing::Ended { source, device } => Some((*source, *device)),
            _ => None,
        })
        .collect()
}

fn dp(x: f64, y: f64) -> DeskPoint {
    DeskPoint { x, y }
}

/// R139 item 37 (R149, R150 item 1): a seat ends the device's idle own
/// stream, places the stream and makes the device receive; nothing else
/// changes.
#[test]
fn seat_places_a_stream_and_ends_the_idle_own_stream() {
    let mut s = Streams::new(three());
    // Mac-A's own stream on Mac-A holds a key in arbitration.
    s.route(&A, &key(1, true, 0x00, 0), 0).unwrap();
    assert!(!s.held(&A).is_empty());
    s.route(&B, &motion(1, 50.0, 1.0, 0), 0).unwrap();
    s.route(&C, &motion(1, 50.0, 1.0, 0), 100 * MS).unwrap();
    let owner = s.owner().copied();
    let c_session = s.session(&C).cloned();
    let b_generation = s.generation(&B);
    assert_eq!(s.seat(&A, &B, dp(150.0, 40.0), 2 * SEC), Some(vec![(B, B)]));
    assert_eq!(s.target(&A), Some(B));
    assert_eq!(s.seated(&B), Some(A));
    assert_eq!(s.incoming(&B), Some(A));
    assert_eq!(
        s.position(&A),
        Some(Position {
            panel: 1,
            point: dp(150.0, 40.0)
        })
    );
    let focus = s.focus(&B);
    assert_eq!(
        (focus.mode, focus.show, focus.incoming, focus.outgoing),
        (Mode::Receiving, true, Some(A), None)
    );
    // Mac-B's own stream ended as a route onto Mac-B ends it.
    assert_eq!(s.target(&B), None);
    assert_eq!(focus.generation, b_generation + 1);
    assert!(s.held(&B).is_empty());
    assert_eq!(s.last_input(&B), None);
    // The seated stream is a new one: owned, a generation above the one it
    // had, holding nothing (the key it held on Mac-A is forgotten), active
    // now.
    assert_eq!(s.session(&A).and_then(Session::owner), Some(&A));
    assert_eq!(s.generation(&A), 2);
    assert!(s.held(&A).is_empty());
    assert_eq!(s.last_input(&A), Some(2 * SEC));
    assert_eq!(s.focus(&A).mode, Mode::Sending);
    // Neither the latest routed source nor any stream not ended changes.
    assert_eq!(s.owner().copied(), owner);
    assert_eq!(s.session(&C).cloned(), c_session);
    assert_eq!(s.targets(), targets(&[(A, B), (C, C)]));
}

/// R139 item 38 (R149 (a)–(c)): refused without any change.
#[test]
fn seat_refused_for_own_device_unknown_device_or_third_stream() {
    let mut s = Streams::new(three());
    s.route(&B, &motion(1, 50.0, 1.0, 0), 0).unwrap();
    let before = s.clone();
    // (a) A Mac's own stream is never seated on itself.
    assert_eq!(s.seat(&B, &B, dp(150.0, 50.0), 5 * SEC), None);
    // (b) A device without a panel.
    assert_eq!(s.seat(&A, &UNKNOWN, dp(150.0, 50.0), 5 * SEC), None);
    assert_eq!(s, before);
    // (c) Mac-C's stream, which entered Mac-B once Mac-B's own stream had
    // idled, reserves Mac-B.
    s.route(&C, &motion(1, 50.0, 1.0, 0), 5 * SEC).unwrap();
    s.route(&C, &motion(2, 50.0, -100.0, 0), 5 * SEC).unwrap();
    assert_eq!(s.targets(), targets(&[(C, B)]));
    let before = s.clone();
    assert_eq!(s.seat(&A, &B, dp(150.0, 50.0), 60 * SEC), None);
    assert_eq!(s, before);
}

/// R139 item 39 (R149 (d)): the yield rule of `route_with`, at its exact
/// threshold.
#[test]
fn seat_refused_while_own_stream_is_active_or_holding() {
    let mut s = Streams::new(two());
    s.route(&B, &motion(1, 50.0, 1.0, 0), SEC).unwrap();
    let before = s.clone();
    assert_eq!(
        s.seat(&A, &B, dp(150.0, 50.0), SEC + IDLE_YIELD_NS - 1),
        None
    );
    assert_eq!(s, before);
    assert_eq!(
        s.seat(&A, &B, dp(150.0, 50.0), SEC + IDLE_YIELD_NS),
        Some(vec![(B, B)])
    );
    // A held key keeps the own stream however long it idles.
    let mut s = Streams::new(two());
    s.route(&B, &key(1, true, 0x00, 0), SEC).unwrap();
    let before = s.clone();
    assert_eq!(s.seat(&A, &B, dp(150.0, 50.0), 20 * SEC), None);
    assert_eq!(s, before);
    s.route(&B, &key(2, false, 0x00, 1), 21 * SEC).unwrap();
    assert_eq!(
        s.seat(&A, &B, dp(150.0, 50.0), 21 * SEC + IDLE_YIELD_NS - 1),
        None
    );
    assert_eq!(
        s.seat(&A, &B, dp(150.0, 50.0), 21 * SEC + IDLE_YIELD_NS),
        Some(vec![(B, B)])
    );
}

/// R139 item 40 (R149 items 2 and 3): a seat replaces the session the
/// source had elsewhere; a second seat of the same source on the same
/// device only moves it.
#[test]
fn reseat_moves_the_same_source() {
    let mut s = Streams::new(two());
    // Mac-A's own stream on Mac-A, holding a key.
    s.route(&A, &key(1, true, 0x00, 0), 0).unwrap();
    assert_eq!(s.target(&A), Some(A));
    assert!(!s.held(&A).is_empty());
    assert_eq!(s.seat(&A, &B, dp(120.0, 30.0), SEC), Some(vec![]));
    assert_eq!(s.target(&A), Some(B));
    assert_eq!(s.generation(&A), 2);
    assert!(s.held(&A).is_empty());
    // A key Mac-A holds on Mac-B, as a shared arbitration routes it.
    s.route(&A, &key(2, true, 0x01, 2), SEC + MS).unwrap();
    let held = s.held(&A);
    assert!(!held.is_empty());
    assert_eq!(s.seat(&A, &B, dp(180.0, 70.0), 2 * SEC), Some(vec![]));
    assert_eq!(s.position(&A).map(|p| p.point), Some(dp(180.0, 70.0)));
    assert_eq!(s.targets(), targets(&[(A, B)]));
    // Only moved: the stream, its generation and its held keys go on.
    assert_eq!(s.generation(&A), 2);
    assert_eq!(s.held(&A), held);
    assert_eq!(s.session(&A).and_then(Session::owner), Some(&A));
    assert_eq!(s.last_input(&A), Some(2 * SEC));
}

/// R139 item 41 (R149 item 2): the panel of the device that contains the
/// point, else the device's first panel in topology order, clamped into its
/// desk frame.
#[test]
fn seat_clamps_into_the_panel_containing_at_or_the_first_panel() {
    let t = Topology::new(vec![
        panel(A, 0.0),
        panel(B, 100.0),
        panel_at(B, 200.0, 0.0, 100.0),
    ]);
    assert_eq!(t.validate(), Ok(()));
    let first = t.panels[1].frame;
    let mut s = Streams::new(t);
    s.seat(&A, &B, dp(250.0, 40.0), 0).unwrap();
    assert_eq!(
        s.position(&A),
        Some(Position {
            panel: 2,
            point: dp(250.0, 40.0)
        })
    );
    // On Mac-A's panel, below and right of every panel of Mac-B: the first
    // panel, clamped, never the nearest one.
    for (x, y) in [(50.0, 500.0), (900.0, 50.0), (f64::NAN, f64::INFINITY)] {
        s.seat(&A, &B, dp(x, y), 0).unwrap();
        let (cx, cy) = first.clamp(x, y);
        let position = s.position(&A).unwrap();
        assert_eq!((position.panel, position.point), (1, dp(cx, cy)), "{x} {y}");
        assert!(first.contains(cx, cy), "{x} {y}");
    }
}

/// R139 item 42 (R150 item 2; R8 items 1 and 3, R96): Mac-B's own claiming
/// input ends the seated stream with `Ended`; input that does not claim
/// leaves it.
#[test]
fn own_claim_ends_a_seated_stream_with_ended() {
    let mut mac_b = Solo::new(two());
    let (ended, out) = mac_b.seat(dp(150.0, 50.0));
    assert_eq!(ended, Some(vec![]));
    assert!(out.is_empty(), "{out:?}");
    assert!(mac_b.source.incoming());
    assert_eq!(mac_b.source.mode(), Mode::Receiving);
    // A key up, a modifier, and a motion without a delta never claim.
    for event in [
        Hardware::Key {
            vk: 0x00,
            down: false,
        },
        Hardware::Modifier {
            vk: vk::SHIFT,
            down: true,
        },
        Hardware::Modifier {
            vk: vk::SHIFT,
            down: false,
        },
        Hardware::Motion { dx: 0.0, dy: 0.0 },
    ] {
        mac_b.clock.advance(MS);
        let out = mac_b.hw(event);
        assert!(ended_in(&out).is_empty(), "{event:?}: {out:?}");
        assert_eq!(mac_b.streams.seated(&B), Some(A), "{event:?}");
    }
    // Mac-B's mouse takes Mac-B back.
    mac_b.clock.advance(MS);
    let out = mac_b.hw(Hardware::Motion { dx: 1.0, dy: 0.0 });
    assert_eq!(ended_in(&out), vec![(A, B)]);
    assert_eq!(mac_b.streams.targets(), targets(&[(B, B)]));
    assert_eq!(mac_b.source.mode(), Mode::Native);
    assert!(!mac_b.source.incoming());
    // Seated again once Mac-B idles, a button down takes it back too.
    mac_b.clock.advance(2 * SEC);
    let (ended, _) = mac_b.seat(dp(150.0, 50.0));
    assert_eq!(ended, Some(vec![(B, B)]));
    mac_b.clock.advance(MS);
    let out = mac_b.hw(Hardware::Button {
        button: Button::Left,
        down: true,
    });
    assert_eq!(ended_in(&out), vec![(A, B)]);
    let out = mac_b.hw(Hardware::Button {
        button: Button::Left,
        down: false,
    });
    assert!(ended_in(&out).is_empty());
    assert_eq!(mac_b.source.mode(), Mode::Native);
}

/// R139 item 43 (R150 items 2 and 3, R145): while Mac-A is seated on
/// Mac-B, Mac-B's own stream on Mac-C cannot route back onto Mac-B, Mac-B's
/// button down drives it there and leaves the seat, and a recall ends it
/// instead of bringing it home.
#[test]
fn seated_device_blocks_own_return_and_recall_ends_own_stream() {
    let mut mac_b = Solo::new(three());
    mac_b.shim.set_cursor(lp(98.0, 50.0));
    mac_b.hw(Hardware::Motion { dx: 1.0, dy: 0.0 });
    mac_b.clock.advance(MS);
    mac_b.hw(Hardware::Motion { dx: 5.0, dy: 0.0 });
    assert_eq!(mac_b.streams.target(&B), Some(C));
    assert_eq!(mac_b.source.mode(), Mode::Sending);
    mac_b.shim.take_calls();
    // Seated while Mac-B's own stream is on another Mac: nothing ends and
    // Mac-B keeps sending (R145).
    let (ended, out) = mac_b.seat(dp(150.0, 50.0));
    assert_eq!(ended, Some(vec![]));
    assert!(out.is_empty(), "{out:?}");
    let focus = mac_b.streams.focus(&B);
    assert_eq!(
        (focus.mode, focus.show, focus.incoming, focus.outgoing),
        (Mode::Sending, true, Some(A), Some(C))
    );
    assert_eq!(mac_b.source.mode(), Mode::Sending);
    assert!(mac_b.source.incoming());
    assert_eq!(mac_b.shim.take_calls(), vec![SimCall::CursorShow]);
    // On a locked Mac-C that accepts placement it would be pointing.
    let mut pointing = mac_b.streams.clone();
    pointing.offline.insert(C);
    pointing.cursor_targets.insert(C);
    assert_eq!(pointing.focus(&B).mode, Mode::Pointing);
    // Mac-B's mouse stops at Mac-C's left edge.
    mac_b.clock.advance(MS);
    let out = mac_b.hw(Hardware::Motion { dx: -50.0, dy: 0.0 });
    assert!(ended_in(&out).is_empty());
    assert_eq!(mac_b.streams.target(&B), Some(C));
    assert_eq!(mac_b.streams.seated(&B), Some(A));
    assert!(mac_b.streams.position(&B).unwrap().point.x >= 200.0);
    // A button down, a kind of input that may claim, goes on to Mac-C:
    // Mac-B owns its stream there, so nothing claims and the seat stays
    // (R150 item 2).
    let out = mac_b.hw(Hardware::Button {
        button: Button::Left,
        down: true,
    });
    assert!(ended_in(&out).is_empty());
    assert_eq!(mac_b.streams.seated(&B), Some(A));
    assert_eq!(mac_b.streams.target(&B), Some(C));
    mac_b.hw(Hardware::Button {
        button: Button::Left,
        down: false,
    });
    // A recall ends Mac-B's own stream: it cannot enter its screens.
    let now = mac_b.now();
    let mut out = Vec::new();
    mac_b.source.recall(
        &mut mac_b.shim,
        &mut mac_b.streams,
        ReleaseTrigger::PeerLost,
        now,
        &mut out,
    );
    assert_eq!(
        out.iter()
            .filter(|o| matches!(o, Outgoing::Release { target, .. } if *target == C))
            .count(),
        1,
        "{out:?}"
    );
    assert_eq!(mac_b.streams.target(&B), None);
    assert_eq!(mac_b.source.target(), None);
    assert_eq!(mac_b.streams.seated(&B), Some(A));
    assert_eq!(mac_b.source.mode(), Mode::Receiving);
    assert_eq!(mac_b.shim.mode(), TapMode::Pass);
}

/// R139 item 44 (R150 item 4): the existing reconciliation of `sync` after
/// a seat ended Mac-B's idle own stream.
#[test]
fn sync_after_seat_releases_own_stream_taken_back_and_receives() {
    let mut mac_b = Solo::new(two());
    mac_b.hw(Hardware::Motion { dx: 1.0, dy: 0.0 });
    assert_eq!(mac_b.source.mode(), Mode::Native);
    mac_b.clock.advance(2 * SEC);
    let (ended, out) = mac_b.seat(dp(150.0, 50.0));
    assert_eq!(ended, Some(vec![(B, B)]));
    assert!(
        matches!(out.as_slice(), [Outgoing::Release { target, event }]
            if *target == B && event.body == DeskBody::ReleaseAll),
        "{out:?}"
    );
    let taken = ReleaseTrigger::TakenBack.index();
    assert_eq!(mac_b.source.counters().releases[taken], 1);
    assert!(mac_b.source.incoming());
    assert_eq!(mac_b.source.mode(), Mode::Receiving);
    assert_eq!(mac_b.source.target(), None);
    assert_eq!(mac_b.shim.mode(), TapMode::Pass);
}

/// R139 item 45 (R150 item 5): arming and disarming touch only this Mac's
/// own stream; a seat follows its device across a topology change and ends
/// with the device's last panel; `end` and `reset` end it.
#[test]
fn seat_survives_arm_and_disarm_and_ends_with_topology_and_reset() {
    let mut mac_b = Solo::new(two());
    mac_b.seat(dp(150.0, 50.0));
    let now = mac_b.now();
    let mut out = Vec::new();
    mac_b.source.disarm(
        &mut mac_b.shim,
        &mut mac_b.streams,
        ReleaseTrigger::DeskStopped,
        now,
        &mut out,
    );
    assert_eq!(mac_b.source.mode(), Mode::Disarmed);
    assert_eq!(mac_b.streams.seated(&B), Some(A));
    mac_b
        .source
        .arm(&mut mac_b.shim, Epoch([7; 16]), &mac_b.streams);
    assert_eq!(mac_b.streams.seated(&B), Some(A));
    mac_b.sync();
    assert!(mac_b.source.incoming());
    assert_eq!(mac_b.source.mode(), Mode::Receiving);
    // `end` removes it and says where it was.
    assert_eq!(mac_b.streams.end(&A), Some(B));
    assert_eq!(mac_b.streams.seated(&B), None);
    assert_eq!(mac_b.streams.last_input(&A), None);
    assert_eq!(mac_b.streams.end(&A), None);
    // A layout that keeps Mac-B's panel keeps it; one without Mac-B ends it.
    let mut s = Streams::new(two());
    s.seat(&A, &B, dp(150.0, 50.0), 0).unwrap();
    s.set_topology(Topology::new(vec![panel(B, 100.0)]));
    assert_eq!(s.target(&A), Some(B));
    assert_eq!(s.position(&A).map(|p| p.panel), Some(0));
    s.set_topology(Topology::new(vec![panel(A, 0.0)]));
    assert_eq!(s.target(&A), None);
    assert_eq!(s.last_input(&A), None);
    // Mac-B has two displays and loses only the seated one, where Mac-A's
    // stream may no longer be: Mac-B's arbitration never saw it move. The
    // seat moves to Mac-B's remaining display, clamped into it, and goes on
    // with its generation, held set and activity.
    let b1 = panel(B, 100.0);
    let b2 = panel_at(B, 200.0, 0.0, 100.0);
    let mut s = Streams::new(Topology::new(vec![panel(A, 0.0), b1.clone(), b2.clone()]));
    s.seat(&A, &B, dp(150.0, 40.0), 5 * SEC).unwrap();
    assert_eq!(s.position(&A).map(|p| p.panel), Some(1));
    let generation = s.generation(&A);
    let without_b1 = Topology::new(vec![panel(A, 0.0), b2.clone()]);
    s.set_topology(without_b1.clone());
    let (x, y) = b2.frame.clamp(150.0, 40.0);
    assert_eq!(
        s.position(&A),
        Some(Position {
            panel: 1,
            point: dp(x, y)
        })
    );
    assert_eq!(s.seated(&B), Some(A));
    assert_eq!(s.generation(&A), generation);
    assert!(s.held(&A).is_empty());
    assert_eq!(s.last_input(&A), Some(5 * SEC));
    assert_eq!(s.focus(&B).incoming, Some(A));
    // Mac-B's own claim still ends it.
    let back = s.route(&B, &motion(1, 150.0, 1.0, 0), 6 * SEC).unwrap();
    assert_eq!(back.ended, vec![(A, B)]);
    // It ends when Mac-B's last display goes.
    s.set_topology(Topology::new(vec![panel(A, 0.0), b1.clone(), b2.clone()]));
    s.end(&B);
    s.seat(&A, &B, dp(150.0, 40.0), 10 * SEC).unwrap();
    s.set_topology(without_b1.clone());
    assert_eq!(s.seated(&B), Some(A));
    s.set_topology(Topology::new(vec![panel(A, 0.0)]));
    assert_eq!(s.target(&A), None);
    assert_eq!(s.seated(&B), None);
    assert_eq!(s.last_input(&A), None);
    // Once Mac-A's own input is routed here (one arbitration for every
    // Mac, as in the simulator) the stream is a routed one and ends with
    // its panel.
    let mut s = Streams::new(Topology::new(vec![panel(A, 0.0), b1, b2]));
    s.seat(&A, &B, dp(150.0, 40.0), 0).unwrap();
    let generation = s.generation(&A);
    s.route(&A, &key(1, true, 0x00, generation), MS).unwrap();
    assert_eq!(s.target(&A), Some(B));
    s.set_topology(without_b1);
    assert_eq!(s.target(&A), None);
    // `reset` forgets it.
    s.set_topology(two());
    s.seat(&A, &B, dp(150.0, 50.0), 0).unwrap();
    s.reset();
    assert_eq!(s.seated(&B), None);
    assert_eq!(s.last_input(&A), None);
}

/// R139 item 46 (R151): the time of the latest routed input or seat,
/// forgotten when the stream ends.
#[test]
fn last_input_follows_route_and_seat_and_clears_on_end() {
    let mut s = Streams::new(three());
    assert_eq!(s.last_input(&A), None);
    s.route(&A, &motion(1, 50.0, 1.0, 0), 10).unwrap();
    assert_eq!(s.last_input(&A), Some(10));
    s.route(&A, &key(2, true, 0x00, 1), 20).unwrap();
    s.route(&A, &key(3, false, 0x00, 1), 30).unwrap();
    assert_eq!(s.last_input(&A), Some(30));
    // A route that returns `None` records nothing.
    assert!(s.route(&A, &motion(3, 50.0, 1.0, 1), 40).is_none());
    assert_eq!(s.last_input(&A), Some(30));
    // A seat records its time; `end` forgets it.
    s.seat(&A, &B, dp(150.0, 50.0), 50).unwrap();
    assert_eq!(s.last_input(&A), Some(50));
    s.end(&A);
    assert_eq!(s.last_input(&A), None);
    // Ended by another stream's route: Mac-B's own claim.
    s.seat(&A, &B, dp(150.0, 50.0), 60).unwrap();
    let back = s.route(&B, &motion(1, 50.0, 1.0, 0), 70).unwrap();
    assert_eq!(back.ended, vec![(A, B)]);
    assert_eq!(s.last_input(&A), None);
    assert_eq!(s.last_input(&B), Some(70));
    // Ended by another stream's seat: Mac-C's seat on the idle Mac-B.
    let later = 70 + IDLE_YIELD_NS;
    assert_eq!(s.seat(&C, &B, dp(150.0, 50.0), later), Some(vec![(B, B)]));
    assert_eq!(s.last_input(&B), None);
    assert_eq!(s.last_input(&C), Some(later));
    s.reset();
    assert_eq!(s.last_input(&C), None);
}
