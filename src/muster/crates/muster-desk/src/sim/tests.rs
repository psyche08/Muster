// Portions of this file are ported from Flowbar
// `Tests/FlowbarTests/UniversalControlTests.swift`
// (`threeMacsRouteInterleavedMonitorsAndRearrangeOnHotplug`,
// `survivingPairUsesOriginalLayoutAcrossLockPeerLossAndPrimaryFailover`,
// `lockWakeReconnectAndDisplayChangesResumeOnlyThePreviouslyActiveDesk`,
// `captureThatStopsByItselfResumesTheDeskUntilItKeepsHappening`,
// `relaunchKeepsTryingWhileTheDisplaysAreAsleep`), MIT License,
// Copyright (c) 2026 Sheng. The full MIT notice is in
// docs/third-party/flowbar-MIT.txt (docs/DESK_INPUT_SPEC.md R4).

//! Desk tests over the simulator: the ported Flowbar desk tests (R139
//! item 22) and R139 items 8 (the trigger sweep), 15, 32, 33 and 36.
//! Mac-A, Mac-B and Mac-C are synthetic.

use super::*;
use crate::keymap::macos::vk;
use crate::policy::{Interruption, MacState};

/// Mac-A.
const A: DeviceId = DeviceId([0xA; 32]);
/// Mac-B.
const B: DeviceId = DeviceId([0xB; 32]);
/// Mac-C.
const C: DeviceId = DeviceId([0xC; 32]);

/// `kVK_ANSI_A`: an ordinary key.
const KEY: u16 = 0x00;

fn square(uuid: &str, desk_x: f64) -> SimDisplay {
    SimDisplay::new(uuid, Rect::new(0.0, 0.0, 100.0, 100.0), desk_x, 0.0)
}

/// Macs with one 100-point display each, left to right in this order.
fn row(ids: &[DeviceId]) -> SimDesk {
    SimDesk::new(
        ids.iter()
            .zip(0u32..)
            .map(|(id, n)| SimMacSpec {
                id: *id,
                displays: vec![square(&format!("d{n}"), f64::from(n) * 100.0)],
            })
            .collect(),
    )
}

fn started(ids: &[DeviceId]) -> SimDesk {
    let mut desk = row(ids);
    desk.start();
    for id in ids {
        assert!(full(&desk, *id), "{id}");
    }
    desk
}

fn mac(desk: &SimDesk, id: DeviceId) -> &SimMac {
    &desk.macs[desk.index(id)]
}

/// Armed with a filtering tap: it sends and receives.
fn full(desk: &SimDesk, id: DeviceId) -> bool {
    desk.armed(id) && mac(desk, id).shim.tap() == Some(TapOption::Filter)
}

/// Armed with a listen-only tap: a locked Mac whose pointer still moves
/// (R93).
fn pointer_only(desk: &SimDesk, id: DeviceId) -> bool {
    desk.armed(id) && mac(desk, id).shim.tap() == Some(TapOption::ListenOnly)
}

fn mode(desk: &SimDesk, id: DeviceId) -> Mode {
    mac(desk, id).source.mode()
}

fn point(x: f64, y: f64) -> LocalPoint {
    LocalPoint { x, y }
}

fn motions(calls: &[SimCall]) -> Vec<LocalPoint> {
    calls
        .iter()
        .filter_map(|c| match c {
            SimCall::Motion { at, .. } => Some(*at),
            _ => None,
        })
        .collect()
}

fn injections(calls: &[SimCall]) -> Vec<SimCall> {
    calls.iter().filter(|c| c.is_injection()).cloned().collect()
}

/// `id` claims its own stream at local x 99 and, with an outward delta of
/// `dx` at its right edge, crosses onto the next panel at local `dx - 100`
/// past its own display.
fn cross_right(desk: &mut SimDesk, id: DeviceId, dx: f64) {
    desk.place_cursor(id, 98.0, 50.0);
    desk.motion(id, 1.0, 0.0);
    desk.motion(id, dx, 0.0);
}

fn released(desk: &SimDesk, source: DeviceId, target: DeviceId, trigger: ReleaseTrigger) -> u64 {
    mac(desk, source).source.counters().releases[trigger.index()]
        + mac(desk, target).target.counters().releases[trigger.index()]
}

// ---------------------------------------------------------------------------
// Ported Flowbar desk tests (R139 item 22)
// ---------------------------------------------------------------------------

/// Flowbar `threeMacsRouteInterleavedMonitorsAndRearrangeOnHotplug`, the
/// engine half: Mac-A's two displays sit on both sides of Mac-B, Mac-C at
/// the right. Native motion crosses from Mac-A's external display into
/// Mac-B, a suppressed delta from Mac-B lands on Mac-A's built-in display
/// and is injected there (R107), and Mac-C reaches Mac-A's external display
/// across the desk once Mac-A's own stream idles. A narrower Mac-B display
/// re-arms the desk at a new epoch without a gap; a Mac-B without displays
/// leaves the desk to Mac-A and Mac-C.
///
/// Flowbar's fake input reports a delta only, so Mac-C's long move lands at
/// local -200 there; here macOS clamps Mac-C's cursor at its left edge and
/// the native rule of R108 adds the raw delta to the clamped position, so
/// it lands at -300.
#[test]
fn three_macs_route_interleaved_monitors_and_rearrange_on_hotplug() {
    let mut desk = SimDesk::new(vec![
        SimMacSpec {
            id: A,
            displays: vec![
                SimDisplay::new("ext", Rect::new(-1000.0, 0.0, 1000.0, 700.0), 0.0, 0.0),
                SimDisplay::new("builtin", Rect::new(0.0, 0.0, 1000.0, 700.0), 1900.0, 0.0),
            ],
        },
        SimMacSpec {
            id: B,
            displays: vec![SimDisplay::new(
                "portrait",
                Rect::new(0.0, 0.0, 900.0, 1400.0),
                1000.0,
                0.0,
            )],
        },
        SimMacSpec {
            id: C,
            displays: vec![SimDisplay::new(
                "c",
                Rect::new(0.0, 0.0, 1200.0, 700.0),
                2900.0,
                0.0,
            )],
        },
    ]);
    desk.start();
    assert!([A, B, C].iter().all(|id| full(&desk, *id)));

    desk.place_cursor(A, -910.0, 350.0);
    desk.motion(A, 10.0, 0.0);
    assert_eq!(mode(&desk, A), Mode::Native);
    desk.take_calls(B);
    desk.motion(A, 1100.0, 0.0);
    assert_eq!(mac(&desk, A).source.target(), Some(B));
    assert_eq!(motions(&desk.take_calls(B)), vec![point(200.0, 350.0)]);

    // Suppressed while on Mac-B: the delta crosses onto Mac-A's built-in
    // display and is injected at home.
    desk.take_calls(A);
    desk.motion(A, 1000.0, 0.0);
    assert_eq!(mac(&desk, A).source.target(), Some(A));
    assert_eq!(
        motions(&desk.take_calls(A)).last(),
        Some(&point(300.0, 350.0))
    );
    assert!(!mac(&desk, B).shim.holds_injected());

    desk.place_cursor(C, 90.0, 350.0);
    desk.motion(C, 10.0, 0.0);
    assert_eq!(mode(&desk, C), Mode::Native);
    // Mac-A's own stream yields after 1.5 s idle (R8 item 3).
    desk.step(1600 * MS);
    desk.take_calls(A);
    desk.motion(C, -2200.0, 0.0);
    assert_eq!(mac(&desk, C).source.target(), Some(A));
    // The traversal crosses three panel edges, each adding a hair.
    let landed = motions(&desk.take_calls(A));
    assert_eq!(landed.len(), 1);
    assert!(
        (landed[0].x + 300.0).abs() < 0.01 && landed[0].y == 350.0,
        "{landed:?}"
    );

    // A narrower Mac-B display: a new epoch, every Mac armed, no gap.
    let epoch = desk.epoch();
    desk.set_displays(
        B,
        vec![SimDisplay::new(
            "portrait",
            Rect::new(0.0, 0.0, 800.0, 1400.0),
            1000.0,
            0.0,
        )],
    );
    desk.step(20 * MS);
    assert!(desk.epoch().is_some() && desk.epoch() != epoch);
    assert!([A, B, C].iter().all(|id| full(&desk, *id)));
    let frames: Vec<(DeviceId, f64, f64)> = desk
        .streams
        .topology()
        .panels
        .iter()
        .map(|p| (p.device, p.frame.x, p.frame.width))
        .collect();
    assert_eq!(
        frames,
        vec![
            (A, 0.0, 1000.0),
            (A, 1800.0, 1000.0),
            (B, 1000.0, 800.0),
            (C, 2800.0, 1200.0),
        ]
    );

    // Mac-B without displays is not a destination; Mac-A and Mac-C share.
    desk.set_displays(B, Vec::new());
    desk.step(20 * MS);
    assert!(!desk.armed(B) && full(&desk, A) && full(&desk, C));
    assert!(desk.streams.topology().panels.iter().all(|p| p.device != B));
}

/// Flowbar `survivingPairUsesOriginalLayoutAcrossLockPeerLossAndPrimaryFailover`,
/// the layout and peer-loss half (Muster has no primary): a locked Mac's
/// pointer still crosses the desk and injects nothing at home (R93); a
/// pointer on a locked Mac only places its cursor (R92); the surviving
/// pair keeps the original layout, and a lost Mac's tile is skipped.
///
/// Flowbar crosses the locked Mac with a button held; R111 makes the edge
/// solid while a button is held, so here the button is released first.
#[test]
fn surviving_pair_uses_original_layout_across_lock_and_peer_loss() {
    let mut desk = started(&[B, A, C]);
    let layout = desk.streams.topology().clone();

    desk.lock(B);
    assert!(pointer_only(&desk, B) && full(&desk, A) && full(&desk, C));
    desk.take_calls(B);
    cross_right(&mut desk, B, 5.0);
    assert_eq!(mac(&desk, B).source.target(), Some(A));
    assert_eq!(motions(&desk.take_calls(A)), vec![point(4.0, 50.0)]);
    desk.motion(B, 105.0, 0.0);
    assert_eq!(mac(&desk, B).source.target(), Some(C));
    assert_eq!(motions(&desk.take_calls(C)), vec![point(9.0, 50.0)]);
    assert!(injections(&desk.take_calls(B)).is_empty());
    desk.unlock(B);
    assert!([A, B, C].iter().all(|id| full(&desk, *id)));

    let epoch = desk.epoch();
    desk.lock(A);
    assert_ne!(desk.epoch(), epoch);
    assert!(pointer_only(&desk, A) && full(&desk, B) && full(&desk, C));
    desk.take_calls(A);
    cross_right(&mut desk, B, 4.0);
    assert_eq!(mode(&desk, B), Mode::Pointing);
    let calls = desk.take_calls(A);
    assert!(
        calls.contains(&SimCall::Warp(point(3.0, 50.0), false)),
        "{calls:?}"
    );
    // Keys and buttons never reach a locked Mac.
    let drops = mac(&desk, B).source.counters().pointing_drops;
    for down in [true, false] {
        desk.hardware(B, Hardware::Key { vk: KEY, down });
    }
    for down in [true, false] {
        desk.hardware(
            B,
            Hardware::Button {
                button: Button::Left,
                down,
            },
        );
    }
    assert!(mac(&desk, B).source.counters().pointing_drops > drops);
    assert!(injections(&desk.take_calls(A)).is_empty());
    desk.motion(B, 103.0, 0.0);
    assert_eq!(mac(&desk, B).source.target(), Some(C));
    assert_eq!(motions(&desk.take_calls(C)).last(), Some(&point(6.0, 50.0)));
    desk.unlock(A);
    assert!([A, B, C].iter().all(|id| full(&desk, *id)));

    // Mac-B is lost: Mac-A and Mac-C keep sharing the original layout.
    desk.cut_link(B);
    assert!(!desk.armed(B) && full(&desk, A) && full(&desk, C));
    assert_eq!(*desk.streams.topology(), layout);
    desk.restore_link(B);
    assert!([A, B, C].iter().all(|id| full(&desk, *id)));

    // Mac-A is lost: Mac-B reaches Mac-C across Mac-A's offline tile.
    desk.cut_link(A);
    assert!(!desk.armed(A) && full(&desk, B) && full(&desk, C));
    assert_eq!(*desk.streams.topology(), layout);
    desk.take_calls(C);
    cross_right(&mut desk, B, 4.0);
    assert_eq!(mac(&desk, B).source.target(), Some(C));
    assert_eq!(motions(&desk.take_calls(C)), vec![point(3.0, 50.0)]);
    assert_eq!(desk.undelivered, 0);
}

/// Flowbar `lockWakeReconnectAndDisplayChangesResumeOnlyThePreviouslyActiveDesk`.
#[test]
fn lock_wake_reconnect_and_display_changes_resume_only_the_previously_active_desk() {
    let mut desk = started(&[A, B]);
    let layout = desk.streams.topology().clone();
    for (locked, other) in [(A, B), (B, A)] {
        let epoch = desk.epoch();
        desk.lock(locked);
        // Duplicate notifications must not lose intent.
        desk.lock(locked);
        desk.suspend(locked, Suspension::Screens, true);
        assert!(!desk.armed(A) && !desk.armed(B));
        assert!(desk.sharing.resume_pending());
        // Waking the display does not unlock it.
        desk.suspend(locked, Suspension::Screens, false);
        desk.step(100 * MS);
        assert!(pointer_only(&desk, locked) && full(&desk, other));
        desk.unlock(locked);
        assert!(full(&desk, A) && full(&desk, B));
        assert_ne!(desk.epoch(), epoch);
        assert_eq!(*desk.streams.topology(), layout);
    }

    // Capture disabled by macOS while locking keeps the desk to resume and
    // is not an interruption (R135).
    let pauses = desk.sharing.pauses().count();
    desk.lock(B);
    desk.mac(B).shim.disable_tap(false, true);
    desk.step(20 * MS);
    assert!(desk.sharing.active().is_some() && pointer_only(&desk, B));
    assert!(
        desk.sharing
            .pauses()
            .skip(pauses)
            .all(|p| !matches!(p.reason, PauseReason::Interrupted(_)))
    );
    desk.unlock(B);
    assert!(full(&desk, A) && full(&desk, B));

    // Two locked Macs have no destination. Unlocking one makes it one.
    desk.lock(A);
    desk.lock(B);
    assert!(!desk.armed(A) && !desk.armed(B));
    desk.unlock(A);
    desk.step(100 * MS);
    assert!(full(&desk, A) && pointer_only(&desk, B));
    desk.unlock(B);
    assert!(full(&desk, A) && full(&desk, B));

    // Sleep and a dropped link, then wake and reconnect.
    desk.suspend(B, Suspension::Sleep, true);
    desk.cut_link(B);
    assert!(desk.sharing.active().is_none() && !desk.armed(B));
    desk.suspend(B, Suspension::Sleep, false);
    assert!(desk.sharing.active().is_none());
    desk.restore_link(B);
    assert!(full(&desk, A) && full(&desk, B));
    assert_eq!(*desk.streams.topology(), layout);

    // A temporary loss of displays stays recoverable.
    let original = vec![square("d1", 100.0)];
    desk.set_displays(B, Vec::new());
    desk.step(20 * MS);
    assert!(desk.sharing.active().is_none() && !desk.armed(B));
    desk.set_displays(B, original.clone());
    desk.step(20 * MS);
    assert!(full(&desk, A) && full(&desk, B));

    // A different native geometry is arranged and shared straight away,
    // and so is the original one when it comes back.
    let epoch = desk.epoch();
    desk.set_displays(
        B,
        vec![SimDisplay::new(
            "d1",
            Rect::new(0.0, 0.0, 80.0, 100.0),
            100.0,
            0.0,
        )],
    );
    desk.step(20 * MS);
    assert!(full(&desk, A) && full(&desk, B) && desk.epoch() != epoch);
    assert!(
        desk.streams
            .topology()
            .panels
            .iter()
            .any(|p| p.frame.width == 80.0)
    );
    let epoch = desk.epoch();
    desk.set_displays(B, original);
    desk.step(20 * MS);
    assert!(full(&desk, A) && full(&desk, B) && desk.epoch() != epoch);
    assert_eq!(*desk.streams.topology(), layout);

    // An explicit pause, even while suspended, cancels the recovery.
    desk.lock(B);
    assert!(pointer_only(&desk, B));
    desk.pause();
    assert!(!desk.sharing.resume_pending());
    desk.unlock(B);
    desk.step(1200 * MS);
    assert!(!desk.armed(A) && !desk.armed(B));
    desk.start();
    assert!(full(&desk, A) && full(&desk, B));
    desk.pause();
    desk.lock(A);
    desk.unlock(A);
    desk.step(100 * MS);
    assert!(desk.sharing.active().is_none() && !desk.armed(B));
}

/// Flowbar `captureThatStopsByItselfResumesTheDeskUntilItKeepsHappening`
/// (R87; R139 item 23 at the desk): the watchdog expiring and macOS
/// disabling the tap pause the desk, keep it and resume it at a new
/// epoch; the third interruption within a minute stops sharing until the
/// owner starts it again.
#[test]
fn capture_that_stops_by_itself_resumes_the_desk_until_it_keeps_happening() {
    let mut desk = started(&[A, B]);
    let watchdog = |desk: &mut SimDesk, id: DeviceId| {
        desk.mac(id).stalled = true;
        desk.step(1100 * MS);
        desk.mac(id).stalled = false;
        desk.step(20 * MS);
    };

    // macOS disabling the tap while nothing is shared forgets nothing.
    desk.pause_preserving_intent();
    desk.mac(A).shim.disable_tap(false, true);
    desk.step(20 * MS);
    assert!(full(&desk, A) && full(&desk, B));
    assert!(desk.sharing.wanted());

    for (id, kind) in [(B, Interruption::Watchdog), (A, Interruption::TapDisabled)] {
        let epoch = desk.epoch();
        if kind == Interruption::Watchdog {
            watchdog(&mut desk, id);
        } else {
            desk.mac(id).shim.disable_tap(false, true);
            desk.step(20 * MS);
        }
        assert!(full(&desk, A) && full(&desk, B) && desk.epoch() != epoch);
        let last = desk.sharing.last_pause().unwrap();
        assert_eq!(
            (last.reason, last.resumes),
            (PauseReason::Interrupted(kind), true)
        );
    }
    assert_eq!(desk.mac(B).shim.status().unwrap().watchdog_trips, 1);

    // A third interruption within a minute stops the desk.
    watchdog(&mut desk, B);
    desk.step(1200 * MS);
    assert!(desk.sharing.active().is_none() && !desk.armed(A) && !desk.armed(B));
    let stopped = PauseReason::RepeatedInterruptions(Interruption::Watchdog);
    assert_eq!(desk.reports(B), vec![Report::SharingStopped(stopped)]);
    assert_eq!(desk.sharing.last_pause().map(|p| p.resumes), Some(false));
    assert!(!desk.sharing.wanted());

    // With nothing to resume, a lock and an unlock start nothing.
    desk.lock(B);
    desk.unlock(B);
    desk.step(1200 * MS);
    assert!(desk.sharing.active().is_none());

    // Starting again counts afresh, and the owner's pause forgets the desk.
    desk.start();
    let epoch = desk.epoch();
    watchdog(&mut desk, B);
    assert!(full(&desk, A) && full(&desk, B) && desk.epoch() != epoch);
    desk.pause();
    desk.step(1200 * MS);
    assert!(desk.sharing.active().is_none() && !desk.sharing.wanted());
}

/// Flowbar `relaunchKeepsTryingWhileTheDisplaysAreAsleep`, the policy half:
/// a Mac whose displays are asleep at launch reports none, so it is not a
/// destination; the desk keeps trying and shares once they wake; a pause
/// by the owner ends the retries.
#[test]
fn relaunch_keeps_trying_while_the_displays_are_asleep() {
    let mut desk = row(&[A, B]);
    let awake = [square("d1", 100.0)];
    desk.set_displays(B, Vec::new());
    desk.step(20 * MS);
    desk.start();
    assert!(desk.sharing.wanted() && desk.sharing.active().is_none());
    desk.step(200 * MS);
    assert!(desk.sharing.active().is_none() && !desk.armed(B));
    // The displays wake without a reconfiguration callback: the periodic
    // read finds them (R73).
    desk.mac(B).shim.displays = awake.iter().map(|d| d.shim(1)).collect();
    desk.step(1100 * MS);
    assert!(full(&desk, A) && full(&desk, B));

    // The owner stops while the displays are asleep: no retries.
    desk.set_displays(B, Vec::new());
    desk.step(20 * MS);
    desk.pause();
    desk.mac(B).shim.displays = awake.iter().map(|d| d.shim(1)).collect();
    desk.step(1200 * MS);
    assert!(desk.sharing.active().is_none() && !desk.armed(A));
}

/// Flowbar `lockingOneMacLocksTheOthersWithoutEchoOnlyWhenTheCoordinatorSaysSo`
/// over the desk: a lock the person asked for spreads after the share
/// delay to the other connected Macs, whose own locks do not come back.
#[test]
fn locking_one_mac_locks_the_others_over_the_desk() {
    let mut desk = started(&[A, B, C]);
    desk.lock(A);
    desk.step(2 * SEC_NS);
    assert!(!mac(&desk, B).locked() && !mac(&desk, C).locked());
    desk.unlock(A);

    desk.locks_together = true;
    desk.lock(A);
    desk.step(500 * MS);
    assert!(!mac(&desk, B).locked());
    desk.step(600 * MS);
    assert!(mac(&desk, B).locked() && mac(&desk, C).locked());
    desk.step(3 * SEC_NS);
    let locks: Vec<u32> = desk.macs.iter().map(|m| m.desk_locks).collect();
    assert_eq!(locks, vec![0, 1, 1]);
    // Every Mac locked: nothing to share, the desk waits.
    assert!(desk.sharing.resume_pending());
    for id in [A, B, C] {
        desk.unlock(id);
    }
    assert!([A, B, C].iter().all(|id| full(&desk, *id)));

    // A lock macOS made after idle time stays on its Mac.
    desk.mac(B).shim.idle_seconds = 120.0;
    desk.lock(B);
    desk.step(2 * SEC_NS);
    assert!(!mac(&desk, A).locked() && !mac(&desk, C).locked());
}

// ---------------------------------------------------------------------------
// R139 items
// ---------------------------------------------------------------------------

const SEC_NS: u64 = 1_000_000_000;

/// R139 item 8 at the desk (R96): a key Mac-A holds on Mac-B is released
/// on Mac-B by every trigger the desk can produce, and the trigger is
/// counted by the side that released it.
#[test]
fn release_triggers_across_the_desk() {
    type Trigger = fn(&mut SimDesk);
    let cases: [(ReleaseTrigger, Trigger); 11] = [
        (ReleaseTrigger::Moved, |d| d.motion(A, 100.0, 0.0)),
        (ReleaseTrigger::Returned, |d| d.motion(A, -10.0, 0.0)),
        (ReleaseTrigger::TakenBack, |d| d.motion(B, 1.0, 0.0)),
        (ReleaseTrigger::DeskStopped, SimDesk::pause),
        (ReleaseTrigger::Suspended, |d| d.lock(B)),
        (ReleaseTrigger::SecureInput, |d| {
            d.mac(A).shim.secure_input = true;
            d.step(250 * MS);
        }),
        (ReleaseTrigger::PeerLost, |d| d.cut_link(B)),
        (ReleaseTrigger::KeepaliveExpired, |d| {
            // Mac-A's engine stalls: no keepalive reaches Mac-B.
            d.mac(A).stalled = true;
            d.step(1050 * MS);
        }),
        (ReleaseTrigger::DisplaysChanged, |d| {
            d.set_displays(
                B,
                vec![SimDisplay::new(
                    "d1",
                    Rect::new(0.0, 0.0, 90.0, 100.0),
                    100.0,
                    0.0,
                )],
            );
            d.step(20 * MS);
        }),
        (ReleaseTrigger::AdapterStopped, |d| {
            d.mac(A).shim.drain_error = Some(ShimError::Thread);
            d.step(20 * MS);
        }),
        (ReleaseTrigger::RemoteControlled, |d| {
            d.remote_replace(B);
        }),
    ];
    for (trigger, act) in cases {
        let mut desk = started(&[A, B, C]);
        cross_right(&mut desk, A, 2.0);
        assert_eq!(mac(&desk, A).source.target(), Some(B), "{trigger:?}");
        desk.hardware(
            A,
            Hardware::Key {
                vk: KEY,
                down: true,
            },
        );
        assert!(mac(&desk, B).shim.key_down(KEY), "{trigger:?}");
        act(&mut desk);
        let b = mac(&desk, B);
        assert!(
            !b.shim.key_down(KEY) && !b.shim.holds_injected(),
            "{trigger:?}"
        );
        assert!(released(&desk, A, B, trigger) > 0, "{trigger:?}");
    }
}

/// The emergency chord (R88–R90; R139 item 9 at the desk): ⌃⌥⇧X on the
/// sending Mac restores it locally in the shim, the modifiers it forwarded
/// are released on the target, X is never forwarded, sharing stops without
/// resume, dimming is restored and the restore is acknowledged.
#[test]
fn chord_restores_local_control_across_the_desk() {
    let mut desk = started(&[A, B]);
    cross_right(&mut desk, A, 2.0);
    for modifier in [vk::CONTROL, vk::OPTION, vk::SHIFT] {
        desk.hardware(
            A,
            Hardware::Modifier {
                vk: modifier,
                down: true,
            },
        );
    }
    assert!(mac(&desk, B).shim.key_down(vk::SHIFT));
    desk.take_calls(A);
    desk.take_calls(B);
    desk.hardware(
        A,
        Hardware::Key {
            vk: vk::ANSI_X,
            down: true,
        },
    );
    desk.hardware(
        A,
        Hardware::Key {
            vk: vk::ANSI_X,
            down: false,
        },
    );
    let a = desk.take_calls(A);
    assert!(a.contains(&SimCall::LocalRestore(1)), "{a:?}");
    assert!(a.contains(&SimCall::AckRestore(1)), "{a:?}");
    let b = desk.take_calls(B);
    assert!(
        !b.iter()
            .any(|c| matches!(c, SimCall::Key { vk, .. } if *vk == vk::ANSI_X))
    );
    for modifier in [vk::CONTROL, vk::OPTION, vk::SHIFT] {
        assert!(!mac(&desk, B).shim.key_down(modifier));
    }
    assert!(!mac(&desk, A).shim.latched() && !mac(&desk, A).shim.dissociated());
    desk.step(1200 * MS);
    assert!(!desk.sharing.wanted() && desk.sharing.active().is_none());
    assert_eq!(desk.dimming_restores, 1);
    assert_eq!(
        desk.reports(A),
        vec![Report::SharingStopped(PauseReason::Chord)]
    );
    assert_eq!(desk.mac(A).shim.status().unwrap().chord_hits, 1);
}

/// Secure Event Input (R133–R135, owner decision 9): on at the source, the
/// stream comes home and the edge is a wall; on at a target, injection
/// continues.
#[test]
fn secure_input_at_source_and_target() {
    let mut desk = started(&[A, B]);
    desk.mac(B).shim.secure_input = true;
    desk.step(250 * MS);
    cross_right(&mut desk, A, 2.0);
    desk.hardware(
        A,
        Hardware::Key {
            vk: KEY,
            down: true,
        },
    );
    assert!(mac(&desk, B).shim.key_down(KEY));
    desk.hardware(
        A,
        Hardware::Key {
            vk: KEY,
            down: false,
        },
    );

    desk.mac(A).shim.secure_input = true;
    desk.step(250 * MS);
    assert_eq!(mac(&desk, A).source.target(), Some(A));
    assert_eq!(desk.reports(A), vec![Report::SecureInputOn]);
    cross_right(&mut desk, A, 50.0);
    assert_eq!(mac(&desk, A).source.target(), Some(A));
    assert_eq!(mode(&desk, A), Mode::Native);
    desk.mac(A).shim.secure_input = false;
    desk.step(250 * MS);
    cross_right(&mut desk, A, 2.0);
    assert_eq!(mac(&desk, A).source.target(), Some(B));
}

/// R139 item 15 (R91–R95): nothing but cursor placement reaches a locked
/// Mac; Locked Use proceeds only once inhibit is acknowledged, after which
/// the Mac is not even placed; a stalled engine fails closed after 2 s; the
/// inhibit lasts until the console is relocked and the cover released.
#[test]
fn lock_and_locked_use_policy() {
    let mut desk = started(&[A, B]);
    desk.lock(B);
    desk.take_calls(B);
    cross_right(&mut desk, A, 3.0);
    assert_eq!(mode(&desk, A), Mode::Pointing);
    desk.hardware(
        A,
        Hardware::Key {
            vk: KEY,
            down: true,
        },
    );
    desk.hardware(
        A,
        Hardware::Key {
            vk: KEY,
            down: false,
        },
    );
    desk.motion(A, 10.0, 0.0);
    let calls = desk.take_calls(B);
    assert!(injections(&calls).is_empty(), "{calls:?}");
    let warps: Vec<LocalPoint> = calls
        .iter()
        .filter_map(|c| match c {
            SimCall::Warp(at, _) => Some(*at),
            _ => None,
        })
        .collect();
    assert_eq!(warps, vec![point(2.0, 50.0), point(12.0, 50.0)]);

    // Locked Use: inhibit first, then the request proceeds.
    desk.begin_locked_use(B);
    let calls = desk.take_calls(B);
    let inhibit = calls
        .iter()
        .position(|c| *c == SimCall::SetInhibit(true))
        .expect("inhibit");
    assert!(matches!(calls[inhibit - 1], SimCall::ReleaseAll { .. }));
    assert_eq!(desk.locked_use_poll(B), Some(LockedUseWait::Proceed));
    assert!(!mac(&desk, B).availability.accepts_placement());
    // Not placed while inhibited, and the shim refuses a warp too.
    cross_right(&mut desk, A, 3.0);
    desk.motion(A, 10.0, 0.0);
    assert!(
        !desk
            .take_calls(B)
            .iter()
            .any(|c| matches!(c, SimCall::Warp(..)) || c.is_injection())
    );
    assert_eq!(
        desk.mac(B).shim.warp(point(1.0, 1.0), false),
        Err(ShimError::Inhibited)
    );
    assert!(!desk.end_locked_use(B, false, true));
    assert!(!desk.end_locked_use(B, true, false));
    assert!(desk.end_locked_use(B, true, true));
    assert_eq!(desk.take_calls(B), vec![SimCall::SetInhibit(false)]);

    // A stalled engine cannot acknowledge: Locked Use fails closed.
    desk.mac(B).stalled = true;
    desk.begin_locked_use(B);
    desk.step(SEC_NS);
    assert_eq!(desk.locked_use_poll(B), Some(LockedUseWait::Waiting));
    desk.step(1100 * MS);
    assert_eq!(desk.locked_use_poll(B), Some(LockedUseWait::FailClosed));
    assert_eq!(desk.reports(B), vec![Report::LockedUseFailedClosed]);
    assert_eq!(desk.locked_use_poll(B), None);
}

/// R139 item 32 (R144): the modifiers and buttons injected on Mac-B are
/// recorded on change; after `musterd` is killed, the next start repairs
/// what is still down and not physically pressed, then empties the file.
#[test]
fn crash_recovery_file() {
    let mut desk = started(&[A, B]);
    cross_right(&mut desk, A, 2.0);
    assert_eq!(mac(&desk, B).crash_file_writes, 0);
    desk.hardware(
        A,
        Hardware::Modifier {
            vk: vk::SHIFT,
            down: true,
        },
    );
    assert_eq!(mac(&desk, B).crash_file_writes, 1);
    desk.hardware(
        A,
        Hardware::Key {
            vk: KEY,
            down: true,
        },
    );
    assert_eq!(mac(&desk, B).crash_file_writes, 1);
    desk.hardware(
        A,
        Hardware::Button {
            button: Button::Left,
            down: true,
        },
    );
    assert_eq!(mac(&desk, B).crash_file_writes, 2);
    let record = CrashRecord::decode(&mac(&desk, B).crash_file).unwrap();
    assert_eq!(
        record,
        CrashRecord {
            modifiers: Modifiers::EMPTY.with(crate::event::Modifier::LeftShift),
            buttons: 1 << Button::Left.number(),
        }
    );

    desk.crash(B);
    assert!(mac(&desk, B).shim.key_down(vk::SHIFT) && mac(&desk, B).shim.button_down(0));
    // Mac-B's own person holds the left button meanwhile.
    desk.mac(B).shim.hardware(Hardware::Button {
        button: Button::Left,
        down: true,
    });
    desk.take_calls(B);
    desk.relaunch(B);
    let repairs: Vec<SimCall> = desk
        .take_calls(B)
        .into_iter()
        .filter(|c| matches!(c, SimCall::RepairUp(..)))
        .collect();
    assert_eq!(repairs, vec![SimCall::RepairUp(RepairKind::Key, vk::SHIFT)]);
    assert!(!mac(&desk, B).shim.key_down(vk::SHIFT));
    assert!(mac(&desk, B).crash_file.is_empty());
    assert!(mac(&desk, B).readiness.is_ready());
}

/// R139 item 33 (R143): no readiness within 5 s is reported and keeps the
/// Mac out of the desk; each adapter failure destroys the handle, marks
/// the Mac unavailable, pauses preserving intent and is reported; only the
/// owner restarts it.
#[test]
fn readiness_deadline_and_failure() {
    let mut desk = started(&[A, B, C]);
    desk.mac(C).start_blocked = true;
    desk.restart_by_owner(C);
    assert!(!desk.armed(C));
    desk.step(4900 * MS);
    assert!(desk.reports(C).is_empty());
    desk.step(200 * MS);
    assert_eq!(desk.reports(C), vec![Report::InputCouldNotStart]);
    assert!(!desk.armed(C) && full(&desk, A) && full(&desk, B));
    desk.mac(C).start_blocked = false;
    let i = desk.index(C);
    desk.finish_start(i);
    desk.step(20 * MS);
    assert!(full(&desk, C));

    type Failure = fn(&mut SimDesk);
    let cases: [(AdapterFailure, Failure); 5] = [
        (AdapterFailure::Thread, |d| {
            d.mac(B).shim.drain_error = Some(ShimError::Thread);
            d.step(20 * MS);
        }),
        (AdapterFailure::TapThreadExited, |d| {
            d.mac(B).shim.t1_frozen = true;
            d.step(2100 * MS);
        }),
        (AdapterFailure::RecordGap, |d| {
            d.mac(B).shim.lose_records(3);
            d.motion(B, 1.0, 0.0);
            d.step(1100 * MS);
        }),
        (AdapterFailure::TapReenableFailed, |d| {
            // One interruption, then every retry fails (R87).
            d.mac(B).shim.tap_start_error = Some(ShimError::Tap);
            d.mac(B).shim.disable_tap(false, false);
            d.step(20 * MS);
            assert_eq!(d.reports(B).last(), Some(&Report::TapRetrying));
            d.step(9100 * MS);
        }),
        (AdapterFailure::Internal, |d| {
            d.mac(B).shim.drain_error = Some(ShimError::Internal);
            d.step(20 * MS);
        }),
    ];
    for (failure, act) in cases {
        assert!(full(&desk, B), "{failure:?}");
        let reports = desk.reports(B).len();
        act(&mut desk);
        let b = mac(&desk, B);
        assert!(!b.running() && !b.shim.alive(), "{failure:?}");
        assert_eq!(b.member().state, MacState::Unavailable, "{failure:?}");
        assert_eq!(
            desk.reports(B)[reports..].last(),
            Some(&Report::LocalControlRestored(failure)),
            "{failure:?}"
        );
        assert!(desk.sharing.wanted(), "{failure:?}");
        // Mac-A and Mac-C keep sharing without Mac-B.
        assert!(
            full(&desk, A) && full(&desk, C) && !desk.armed(B),
            "{failure:?}"
        );
        desk.step(10 * SEC_NS);
        assert!(!mac(&desk, B).running(), "{failure:?}");
        let b = desk.mac(B);
        b.shim.drain_error = None;
        b.shim.t1_frozen = false;
        b.shim.tap_start_error = None;
        desk.restart_by_owner(B);
        desk.step(20 * MS);
        assert!(full(&desk, B), "{failure:?}");
    }
}

/// R139 item 36 (R146, owner decision 10): a Remote host REPLACE on Mac-C
/// releases everything the desk visitor holds there and revokes its stream
/// before Remote binds; while Remote is bound, the desk skips Mac-C and
/// injects nothing there.
#[test]
fn remote_host_replace_revokes_visitor() {
    let mut desk = started(&[A, C, B]);
    cross_right(&mut desk, A, 2.0);
    desk.hardware(
        A,
        Hardware::Modifier {
            vk: vk::COMMAND,
            down: true,
        },
    );
    desk.hardware(
        A,
        Hardware::Key {
            vk: KEY,
            down: true,
        },
    );
    desk.hardware(
        A,
        Hardware::Button {
            button: Button::Left,
            down: true,
        },
    );
    assert!(mac(&desk, C).shim.holds_injected());
    desk.take_calls(C);
    assert_eq!(desk.remote_replace(C), Some(A));
    let calls = desk.take_calls(C);
    assert!(
        matches!(calls.first(), Some(SimCall::ReleaseAll { posted: 3, .. })),
        "{calls:?}"
    );
    assert!(!mac(&desk, C).shim.holds_injected());
    assert!(!mac(&desk, C).shim.key_down(KEY) && !mac(&desk, C).shim.button_down(0));
    let order: Vec<&SimEvent> = desk
        .events
        .iter()
        .filter(|e| matches!(e, SimEvent::Revoked { .. } | SimEvent::RemoteBound(_)))
        .collect();
    assert_eq!(
        order,
        vec![
            &SimEvent::Revoked {
                visitor: A,
                host: C,
                reason: RevokeReason::RemoteControlled,
            },
            &SimEvent::RemoteBound(C),
        ]
    );
    assert!(released(&desk, A, C, ReleaseTrigger::RemoteControlled) > 0);

    // While Remote is bound, Mac-C is not a destination.
    for (id, down) in [(KEY, false), (vk::COMMAND, false)] {
        desk.hardware(A, Hardware::Key { vk: id, down });
    }
    desk.hardware(
        A,
        Hardware::Button {
            button: Button::Left,
            down: false,
        },
    );
    assert!(full(&desk, A) && full(&desk, B) && !desk.armed(C));
    desk.take_calls(C);
    cross_right(&mut desk, A, 2.0);
    desk.hardware(
        A,
        Hardware::Key {
            vk: KEY,
            down: true,
        },
    );
    assert_eq!(mac(&desk, A).source.target(), Some(B));
    assert!(injections(&desk.take_calls(C)).is_empty());
    desk.remote_unbind(C);
    assert!(full(&desk, C));
}

/// R147: injected input declares user activity at most once per second on
/// the target, and the target's lock counts the person as present.
#[test]
fn injected_input_declares_user_activity() {
    let mut desk = started(&[A, B]);
    cross_right(&mut desk, A, 2.0);
    for _ in 0..3 {
        desk.motion(A, 1.0, 0.0);
    }
    assert_eq!(mac(&desk, B).declared_activity, 1);
    desk.step(SEC_NS);
    desk.motion(A, 1.0, 0.0);
    assert_eq!(mac(&desk, B).declared_activity, 2);
    // Mac-B's own idle time says 90 s, but a desk event was just injected:
    // a person is there, so its lock is one a person asked for.
    desk.mac(B).shim.idle_seconds = 90.0;
    desk.locks_together = true;
    desk.lock(B);
    desk.step(1100 * MS);
    assert!(mac(&desk, A).locked());
}

/// R83, R84: an engine that stops heartbeating while sending gets local
/// control back from the shim alone; the desk then resumes.
#[test]
fn stalled_engine_restores_local_control_in_the_shim() {
    let mut desk = started(&[A, B]);
    cross_right(&mut desk, A, 2.0);
    assert!(mac(&desk, A).shim.dissociated());
    assert_eq!(mac(&desk, A).shim.mode(), TapMode::Suppress);
    desk.mac(A).stalled = true;
    desk.step(1100 * MS);
    let a = mac(&desk, A);
    assert!(a.shim.latched() && !a.shim.dissociated() && !a.shim.hidden());
    assert_eq!(a.shim.mode(), TapMode::Pass);
    desk.mac(A).stalled = false;
    desk.step(20 * MS);
    assert!(!mac(&desk, A).shim.latched());
    assert!(full(&desk, A) && full(&desk, B));
    assert_eq!(
        desk.sharing.last_pause().map(|p| p.reason),
        Some(PauseReason::Interrupted(Interruption::Watchdog))
    );
}
