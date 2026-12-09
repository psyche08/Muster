// Portions of this file are ported from Flowbar
// `Tests/FlowbarTests/UniversalControlTests.swift`
// (`onlyALockThePersonAskedForLocksTheOtherMacs`,
// `lockingOneMacLocksTheOthersWithoutEchoOnlyWhenTheCoordinatorSaysSo`), MIT
// License, Copyright (c) 2026 Sheng. The full MIT notice is in
// docs/third-party/flowbar-MIT.txt (docs/DESK_INPUT_SPEC.md R4).

//! Pure policy tests (R139 items 22 (lock policy), 23, 24, 31, 32, 33) and
//! the policy halves of the ported Flowbar lock tests.

use super::*;
use crate::event::LocalPoint;
use crate::geometry::{Rect, Topology};
use crate::shim::{TapLocation, TapOption, capture_mask};
use crate::sim::{Hardware, SimClock, SimShim};
use crate::source::Mode;

const A: DeviceId = DeviceId([0xA; 32]);
const B: DeviceId = DeviceId([0xB; 32]);
const C: DeviceId = DeviceId([0xC; 32]);
const EPOCH: Epoch = Epoch([4; 16]);

fn display(uuid: &str, x: f64, width: f64) -> ShimDisplay {
    ShimDisplay {
        id: 1,
        uuid: uuid.into(),
        is_main: true,
        is_builtin: false,
        is_mirror_secondary: false,
        bounds: Rect::new(x, 0.0, width, 100.0),
    }
}

fn member(device: DeviceId, state: MacState) -> Member {
    Member {
        device,
        state,
        ready: true,
        connected: true,
        placement: true,
    }
}

// ---------------------------------------------------------------------------
// The engine loop (R83, R101; R139 item 24)
// ---------------------------------------------------------------------------

/// R139 item 24 (R83): the engine loop heartbeats at least every 200 ms
/// while it drains a saturated queue, on a simulated clock where every
/// clock read advances 2 ms, so one record takes 4 ms and a batch of 64
/// records takes longer than the heartbeat interval; the shim's watchdog
/// never expires.
#[test]
fn heartbeat_cadence() {
    let clock = SimClock::new();
    let mut shim = SimShim::new(clock.clone(), vec![display("a", 0.0, 100.0)]);
    shim.queue_capacity = 8192;
    let mask = shim
        .tap_start(TapLocation::Session, TapOption::Filter, capture_mask(26))
        .unwrap();
    assert_eq!(mask, capture_mask(26));
    let panels = usable_panels(&A, &shim.displays().unwrap());
    let mut streams = Streams::new(Topology::new(panels));
    let mut source = SourceEngine::new(A);
    source.arm(&mut shim, EPOCH, &streams);
    for i in 0..6000 {
        let dx = if i % 2 == 0 { 1.0 } else { -1.0 };
        shim.hardware(Hardware::Motion { dx, dy: 0.0 });
    }
    assert_eq!(shim.queued(), 6000);
    let mut cadence = Cadence::new();
    let mut buf = vec![ShimRecord::default(); DRAIN_BATCH];
    let mut out = Vec::new();
    let mut tick = clock.clone();
    tick.set_step(2 * MS);
    let mut records = 0;
    let mut pumps = Vec::new();
    while shim.queued() > 0 {
        let result = pump(
            &mut shim,
            &mut source,
            &mut streams,
            &mut cadence,
            &mut tick,
            &mut buf,
            &mut out,
        );
        assert_eq!(result.error, None);
        records += result.records;
        pumps.push(result);
        // The shim's watchdog runs between turns of the loop.
        shim.advance();
    }
    assert_eq!(records, 6000);
    // Full turns stop after eight batches; the last one empties the queue.
    assert!(pumps[0].saturated && pumps[0].batches == MAX_BATCHES_PER_PUMP);
    assert!(!pumps.last().unwrap().saturated);
    let beats = &shim.heartbeats;
    assert!(beats.len() > 100, "{}", beats.len());
    let longest = beats.windows(2).map(|w| w[1] - w[0]).max().unwrap();
    assert!(longest <= HEARTBEAT_INTERVAL_NS, "longest gap {longest}");
    assert_eq!(cadence.longest_gap_ns(), longest);
    assert_eq!(cadence.stalls(), 0);
    assert_eq!(shim.status().unwrap().watchdog_trips, 0);
    assert_eq!(source.counters().lost_records, 0);
    assert_eq!(source.counters().invalid_records, 0);
}

/// R101: a heartbeat gap of the watchdog timeout or more is counted as a
/// stall; R82, R73, R133: the periodic reads.
#[test]
fn cadence_counts_stalls_and_schedules_reads() {
    let clock = SimClock::new();
    let mut shim = SimShim::new(clock.clone(), vec![display("a", 0.0, 100.0)]);
    let mut cadence = Cadence::new();
    assert!(cadence.heartbeat_due(0));
    cadence.heartbeat(&mut shim, 0).unwrap();
    assert!(!cadence.heartbeat_due(99 * MS));
    assert!(cadence.heartbeat_due(100 * MS));
    cadence.heartbeat(&mut shim, 150 * MS).unwrap();
    cadence.heartbeat(&mut shim, 1650 * MS).unwrap();
    assert_eq!(cadence.stalls(), 1);
    assert_eq!(cadence.longest_gap_ns(), 1500 * MS);

    let mut cadence = Cadence::new();
    let all = Due {
        secure_input: true,
        status: true,
        displays: true,
    };
    assert_eq!(cadence.due(0, true), all);
    assert_eq!(
        cadence.due(200 * MS, true),
        Due {
            secure_input: true,
            ..Due::default()
        }
    );
    assert_eq!(cadence.due(399 * MS, true), Due::default());
    assert_eq!(cadence.due(SEC, true), all);
    // While nothing is shared, only status is read.
    assert_eq!(
        cadence.due(2 * SEC, false),
        Due {
            status: true,
            ..Due::default()
        }
    );
}

// ---------------------------------------------------------------------------
// Sharing (R87, R90; R139 item 23 at the desk)
// ---------------------------------------------------------------------------

/// R87, R90: interruptions pause preserving intent until the third within
/// 60 s; an interruption while paused changes nothing; the chord stops
/// sharing without resume and restores dimming; the owner's start counts
/// interruptions afresh.
#[test]
fn sharing_intent_interruptions_and_the_chord() {
    let members = [
        member(A, MacState::Available),
        member(B, MacState::Available),
    ];
    let mut sharing = Sharing::new();
    assert_eq!(
        sharing.start(&members, || EPOCH),
        vec![SharingCommand::Arm { epoch: EPOCH }]
    );
    let escape = |kind| Escape {
        kind,
        resumes: true,
    };
    let disarm = |trigger| vec![SharingCommand::Disarm { trigger }];
    assert_eq!(
        sharing.on_escape(&escape(EscapeKind::Watchdog), 0),
        disarm(ReleaseTrigger::Escape)
    );
    assert!(sharing.resume_pending());
    // Paused: another escape is not counted.
    assert!(
        sharing
            .on_escape(&escape(EscapeKind::TapDisabled { by_user: false }), SEC)
            .is_empty()
    );
    let next = Epoch([5; 16]);
    assert_eq!(
        sharing.resume_if_ready(&members, || next),
        vec![SharingCommand::Arm { epoch: next }]
    );
    // A lock disables the tap: not an interruption (R135).
    assert!(
        sharing
            .on_escape(&escape(EscapeKind::Locked), 2 * SEC)
            .is_empty()
    );
    sharing.on_escape(&escape(EscapeKind::Overflow), 3 * SEC);
    sharing.resume_if_ready(&members, || next);
    assert_eq!(
        sharing.on_escape(&escape(EscapeKind::Watchdog), 4 * SEC),
        disarm(ReleaseTrigger::Escape)
    );
    assert!(!sharing.wanted());
    assert_eq!(
        sharing.last_pause().map(|p| (p.reason, p.resumes)),
        Some((
            PauseReason::RepeatedInterruptions(Interruption::Watchdog),
            false
        ))
    );
    assert!(sharing.resume_if_ready(&members, || next).is_empty());

    // Started again: counted afresh.
    sharing.start(&members, || next);
    sharing.on_escape(&escape(EscapeKind::Watchdog), 5 * SEC);
    assert!(sharing.resume_pending());
    sharing.resume_if_ready(&members, || next);
    // The chord: stop, no resume, dimming restored.
    assert_eq!(
        sharing.on_escape(&escape(EscapeKind::Chord(0)), 6 * SEC),
        vec![
            SharingCommand::Disarm {
                trigger: ReleaseTrigger::Escape
            },
            SharingCommand::RestoreDimming
        ]
    );
    assert!(!sharing.wanted() && !sharing.resume_pending());
    // Adapter failures and tap retries are not interruptions here.
    sharing.start(&members, || next);
    for kind in [EscapeKind::TapReenableFailed, EscapeKind::TapThreadExited] {
        assert!(sharing.on_escape(&escape(kind), 7 * SEC).is_empty());
    }
    assert_eq!(
        sharing.adapter_failed(AdapterFailure::TapThreadExited, 8 * SEC),
        disarm(ReleaseTrigger::AdapterStopped)
    );
    assert!(sharing.resume_pending());
    assert!(sharing.pauses().count() <= PAUSE_HISTORY);
}

// ---------------------------------------------------------------------------
// Failures, liveness, retries, readiness (R81, R87, R103, R104, R143;
// R139 item 33, policy half)
// ---------------------------------------------------------------------------

/// R87: after `TAP_REENABLE_FAILED`, a retry after 3 s, at most three per
/// minute, then the failure.
#[test]
fn tap_retry_is_bounded() {
    let mut retry = TapRetry::default();
    assert_eq!(retry.failed(0), TapRetryPlan::RetryAt(3 * SEC));
    assert!(!retry.take_due(2 * SEC));
    assert!(retry.take_due(3 * SEC));
    assert_eq!(retry.failed(3 * SEC), TapRetryPlan::RetryAt(6 * SEC));
    assert!(retry.take_due(6 * SEC));
    assert_eq!(retry.failed(6 * SEC), TapRetryPlan::RetryAt(9 * SEC));
    assert!(retry.take_due(9 * SEC));
    assert_eq!(retry.failed(9 * SEC), TapRetryPlan::GiveUp);
    assert_eq!(retry.pending(), None);
    // A minute later the earlier attempts no longer count.
    let mut retry = TapRetry::default();
    retry.failed(0);
    assert!(retry.take_due(3 * SEC));
    retry.failed(3 * SEC);
    assert!(retry.take_due(6 * SEC));
    retry.failed(6 * SEC);
    assert!(retry.take_due(9 * SEC));
    assert_eq!(retry.failed(70 * SEC), TapRetryPlan::RetryAt(73 * SEC));
}

/// R81, R143: `t1_tick` stuck for 1 s while a tap runs is
/// `TAP_THREAD_EXITED`; lost records are reconciled only by `dropped_pass`.
#[test]
fn liveness_checks() {
    let mut liveness = Liveness::default();
    let mut status = ShimStatusReport {
        t1_tick: 7,
        ..ShimStatusReport::default()
    };
    assert_eq!(liveness.observe(&status, true, 0), None);
    assert_eq!(liveness.observe(&status, true, 900 * MS), None);
    status.t1_tick = 8;
    assert_eq!(liveness.observe(&status, true, 1500 * MS), None);
    assert_eq!(
        liveness.observe(&status, true, 2500 * MS),
        Some(AdapterFailure::TapThreadExited)
    );
    // Without a tap the tick is not watched.
    let mut liveness = Liveness::default();
    assert_eq!(liveness.observe(&status, false, 0), None);
    assert_eq!(liveness.observe(&status, false, 5 * SEC), None);
    liveness.lost(3);
    status.dropped_pass = 3;
    assert_eq!(liveness.observe(&status, false, 6 * SEC), None);
    liveness.lost(1);
    assert_eq!(
        liveness.observe(&status, false, 7 * SEC),
        Some(AdapterFailure::RecordGap)
    );
    assert_eq!(
        AdapterFailure::from_error(ShimError::Thread),
        Some(AdapterFailure::Thread)
    );
    assert_eq!(
        AdapterFailure::from_error(ShimError::Unknown(-99)),
        Some(AdapterFailure::Internal)
    );
    assert_eq!(AdapterFailure::from_error(ShimError::Locked), None);
    assert_eq!(
        AdapterFailure::from_escape(EscapeKind::TapThreadExited),
        Some(AdapterFailure::TapThreadExited)
    );
}

/// R103, R104: capabilities from the measured mask.
#[test]
fn capabilities_come_from_the_measured_mask() {
    let mut permissions = InputPermissions {
        accessibility: Access::Granted,
        input_monitoring: Access::Granted,
        listen_event: Access::Granted,
        post_event: Access::Granted,
        hid_post: Access::Granted,
    };
    let full = InputCapabilities::measure(&permissions, Some(&Ok(capture_mask(26))));
    assert!(full.capture_keyboard && full.capture_pointer && full.suppress && full.inject);
    assert!(!full.restart_required && full.can_send());
    // macOS cleared the key bits although a grant is reported: restart.
    let cleared = capture_mask(26) & !(1 << 10 | 1 << 11 | 1 << 12);
    let keys_gone = InputCapabilities::measure(&permissions, Some(&Ok(cleared)));
    assert!(!keys_gone.capture_keyboard && keys_gone.capture_pointer);
    assert!(keys_gone.restart_required && keys_gone.can_send());
    // The tap could not be created although Accessibility is granted.
    let failed = InputCapabilities::measure(&permissions, Some(&Err(ShimError::Tap)));
    assert!(!failed.suppress && failed.restart_required && !failed.can_send());
    // A receive-only Mac without Post Event.
    permissions.post_event = Access::Denied;
    let receive = InputCapabilities::measure(&permissions, None);
    assert_eq!(receive, InputCapabilities::default());
}

/// R139 item 33, policy half (R143): 5 s to readiness; a failure is
/// reported once with destroy, unavailable and a pause that preserves
/// intent; only the owner restarts a failed adapter.
#[test]
fn readiness_deadline_and_failure_policy() {
    let mut readiness = Readiness::default();
    assert_eq!(readiness.fail(AdapterFailure::Internal), None);
    assert!(readiness.start(0));
    assert!(!readiness.is_ready());
    assert_eq!(readiness.poll(4999 * MS), None);
    assert_eq!(readiness.poll(5 * SEC), Some(Report::InputCouldNotStart));
    assert_eq!(readiness.poll(6 * SEC), None);
    assert_eq!(readiness.state(), ReadinessState::TimedOut);
    let capabilities = InputCapabilities {
        capture_pointer: true,
        ..InputCapabilities::default()
    };
    assert!(readiness.ready(capabilities));
    assert_eq!(readiness.capabilities(), Some(capabilities));
    let actions = readiness.fail(AdapterFailure::Thread).unwrap();
    assert!(actions.destroy && actions.mark_unavailable && actions.pause_preserving_intent);
    assert_eq!(
        actions.report,
        Report::LocalControlRestored(AdapterFailure::Thread)
    );
    assert_eq!(readiness.fail(AdapterFailure::Internal), None);
    assert!(!readiness.start(7 * SEC));
    readiness.restart_by_owner(8 * SEC);
    assert_eq!(
        readiness.state(),
        ReadinessState::Preparing { since_ns: 8 * SEC }
    );
    readiness.stop();
    assert!(!readiness.ready(capabilities));
}

// ---------------------------------------------------------------------------
// Availability (R91–R94, R134, R146; R139 item 31, policy half)
// ---------------------------------------------------------------------------

/// R139 item 31, policy half (R91–R93): asleep, displays asleep, session
/// resigned or no displays: not a destination, no placement, gates closed;
/// locked only: pointer-only with placement; Locked Use: locked for every
/// purpose but no placement; Secure Input never closes a gate (R134).
#[test]
fn availability_states_and_gates() {
    let unlocked = ConsoleSample::UNLOCKED;
    let locked = ConsoleSample {
        screen_locked: true,
        ..ConsoleSample::UNLOCKED
    };
    let mut a = Availability::default();
    assert_eq!(a.state(), MacState::Available);
    assert_eq!(a.gates(&unlocked), Gates::OPEN);
    for suspension in [
        Suspension::Sleep,
        Suspension::Session,
        Suspension::Screens,
        Suspension::Displays,
    ] {
        let mut s = Availability::default();
        assert!(s.set(suspension, true));
        assert_eq!(s.state(), MacState::Unavailable, "{suspension:?}");
        assert!(!s.accepts_placement());
        assert_ne!(s.gates(&unlocked), Gates::OPEN, "{suspension:?}");
        // With the lock as well, still unavailable: no placement.
        s.set(Suspension::Lock, true);
        assert_eq!(s.state(), MacState::Unavailable);
        assert!(!s.accepts_placement());
    }
    assert!(a.set(Suspension::Lock, true));
    // Duplicate notifications change nothing.
    assert!(!a.set(Suspension::Lock, true));
    assert_eq!(a.state(), MacState::PointerOnly);
    assert!(a.accepts_placement());
    assert!(!a.gates(&locked).console_unlocked);
    assert!(!a.gates(&unlocked).console_unlocked);
    assert!(a.set(Suspension::Lock, false));
    // Locked Use: the console reads unlocked, the Mac counts as locked.
    assert!(a.set_locked_use(true));
    assert_eq!(a.state(), MacState::PointerOnly);
    assert!(!a.accepts_placement());
    let gates = a.gates(&unlocked);
    assert!(!gates.console_unlocked && !gates.no_locked_use);
    a.set_locked_use(false);
    // A bound Remote session or a failed adapter: unavailable.
    assert!(a.set_remote_bound(true));
    assert_eq!(a.state(), MacState::Unavailable);
    a.set_remote_bound(false);
    assert!(a.set_failed(true));
    assert_eq!(a.state(), MacState::Unavailable);
    a.set_failed(false);
    assert_eq!(a.state(), MacState::Available);
}

/// Flowbar `canStart` and owner decision 12: at least one available Mac
/// and two participants; two locked Macs have no destination. Members set
/// the destinations of arbitration (R91–R93).
#[test]
fn destinations_follow_the_members() {
    let available = member(A, MacState::Available);
    let locked = member(B, MacState::PointerOnly);
    let asleep = member(C, MacState::Unavailable);
    assert!(!can_share(&[available]));
    assert!(can_share(&[available, locked]));
    assert!(!can_share(&[locked, member(A, MacState::PointerOnly)]));
    assert!(!can_share(&[available, asleep]));
    let not_ready = Member {
        ready: false,
        ..member(C, MacState::Available)
    };
    let gone = Member {
        connected: false,
        ..member(C, MacState::Available)
    };
    assert!(!can_share(&[available, not_ready]));
    assert!(!can_share(&[available, gone]));

    let panels = |device: DeviceId, x: f64| crate::geometry::Panel {
        id: Panel::id_for(&device, "1"),
        device,
        name: String::new(),
        local: Rect::new(0.0, 0.0, 100.0, 100.0),
        frame: Rect::new(x, 0.0, 100.0, 100.0),
    };
    let mut streams = Streams::new(Topology::new(vec![
        panels(A, 0.0),
        panels(B, 100.0),
        panels(C, 200.0),
    ]));
    let no_placement = Member {
        placement: false,
        ..member(C, MacState::PointerOnly)
    };
    apply_members(&mut streams, &[available, locked, no_placement]);
    assert_eq!(streams.offline, BTreeSet::from([B, C]));
    assert_eq!(streams.pointer_sources, BTreeSet::from([B, C]));
    assert_eq!(streams.cursor_targets, BTreeSet::from([B]));
    apply_members(&mut streams, &[available, locked, asleep]);
    assert_eq!(streams.pointer_sources, BTreeSet::from([B]));
    assert_eq!(streams.offline, BTreeSet::from([B, C]));

    // R92, R94: a Mac in Locked Use withdraws placement; it is a
    // pointer-only source but never a cursor target.
    let mut locked_only = Availability::default();
    locked_only.set(Suspension::Lock, true);
    assert!(Member::new(C, &locked_only, true, true, true).placement);
    assert!(!Member::new(C, &locked_only, true, true, false).placement);
    let mut in_locked_use = locked_only;
    in_locked_use.set_locked_use(true);
    let locked_use = Member::new(C, &in_locked_use, true, true, true);
    assert_eq!(locked_use.state, MacState::PointerOnly);
    assert!(!locked_use.placement);
    let mut console_unlocked = Availability::default();
    console_unlocked.set_locked_use(true);
    assert!(!Member::new(C, &console_unlocked, true, true, true).placement);
    apply_members(&mut streams, &[available, locked, locked_use]);
    assert_eq!(streams.pointer_sources, BTreeSet::from([B, C]));
    assert_eq!(streams.cursor_targets, BTreeSet::from([B]));
}

/// R72, R73: a change of the usable display set is reported once.
#[test]
fn display_watch_reports_changes() {
    let mut watch = DisplayWatch::default();
    let one = vec![display("a", 0.0, 100.0)];
    assert_eq!(watch.observe(&A, &one).map(<[Panel]>::len), Some(1));
    assert_eq!(watch.observe(&A, &one), None);
    let mut mirrored = one.clone();
    mirrored.push(ShimDisplay {
        is_mirror_secondary: true,
        ..display("b", 100.0, 100.0)
    });
    assert_eq!(watch.observe(&A, &mirrored), None);
    let resized = vec![display("a", 0.0, 80.0)];
    assert!(watch.observe(&A, &resized).is_some());
    assert!(watch.observe(&A, &[]).is_some_and(<[Panel]>::is_empty));
    assert!(watch.panels().is_empty());
}

// ---------------------------------------------------------------------------
// Locked Use (R94), user activity (R147), Remote (R146)
// ---------------------------------------------------------------------------

/// R94: Locked Use proceeds only with an acknowledgement within 2 s; a late
/// one does not count.
#[test]
fn locked_use_waits_for_the_acknowledgement() {
    let mut request = LockedUseRequest::new(SEC);
    assert_eq!(request.poll(2 * SEC), LockedUseWait::Waiting);
    assert!(request.acknowledge(2 * SEC));
    assert_eq!(request.poll(10 * SEC), LockedUseWait::Proceed);
    let mut late = LockedUseRequest::new(SEC);
    assert_eq!(late.poll(3 * SEC), LockedUseWait::FailClosed);
    assert!(!late.acknowledge(3 * SEC));
    assert_eq!(late.poll(3 * SEC), LockedUseWait::FailClosed);
    assert!(InhibitAck::Recorded.acknowledges());
    assert!(!InhibitAck::Refused(ShimError::Internal).acknowledges());
    let mut inhibit = Inhibit::default();
    assert_eq!(inhibit.record(), InhibitAck::Recorded);
    assert!(inhibit.is_set() && inhibit.pending());
    // Not cleared until relocked and the cover released.
    assert!(!inhibit.clear::<SimShim>(None, true, false));
    assert!(!inhibit.clear::<SimShim>(None, false, true));
    assert!(inhibit.clear::<SimShim>(None, true, true));
    assert!(!inhibit.is_set());
}

/// R147: user activity is declared at most once per second while
/// injecting, and only when injection does not reset idle time; a person
/// counts as present from the Mac's own idle time or the last injected
/// event, whichever is more recent.
#[test]
fn user_activity_at_most_once_per_second() {
    let mut activity = UserActivity::new(true);
    assert!(activity.injected(0));
    assert!(!activity.injected(500 * MS));
    assert!(!activity.injected(999 * MS));
    assert!(activity.injected(SEC));
    assert_eq!(activity.declarations(), 2);
    let mut quiet = UserActivity::new(false);
    assert!(!quiet.injected(0));
    assert_eq!(quiet.declarations(), 0);
    // Idle 90 s by its own clock, but a desk event 2 s ago.
    assert_eq!(activity.person_idle_ns(90.0, 3 * SEC), 2 * SEC);
    assert_eq!(
        UserActivity::new(true).person_idle_ns(90.0, 3 * SEC),
        90 * SEC
    );
    assert_eq!(UserActivity::new(true).person_idle_ns(f64::NAN, 0), 0);
}

/// R146: the Remote viewer never captures while this Mac sends or points.
#[test]
fn viewer_may_capture_only_while_not_sending() {
    for mode in [Mode::Disarmed, Mode::Native, Mode::Receiving, Mode::Idle] {
        assert!(viewer_may_capture(mode), "{mode:?}");
    }
    for mode in [Mode::Sending, Mode::Pointing] {
        assert!(!viewer_may_capture(mode), "{mode:?}");
    }
}

// ---------------------------------------------------------------------------
// Crash recovery (R144; R139 item 32, record half)
// ---------------------------------------------------------------------------

/// R144: the record round-trips; an empty set is an empty file; an
/// unreadable file means "check everything"; the journal rewrites only on
/// change.
#[test]
fn crash_record_encoding_and_journal() {
    let record = CrashRecord {
        modifiers: Modifiers::EMPTY
            .with(Modifier::LeftShift)
            .with(Modifier::Fn),
        buttons: 0b101,
    };
    let bytes = record.encode();
    assert_eq!(bytes.len(), 10);
    assert_eq!(CrashRecord::decode(&bytes), Some(record));
    assert!(CrashRecord::EMPTY.encode().is_empty());
    assert_eq!(CrashRecord::decode(&[]), Some(CrashRecord::EMPTY));
    assert_eq!(CrashRecord::decode(b"garbage"), None);
    let mut bad = bytes.clone();
    bad[5] = 0xFF;
    assert_eq!(CrashRecord::decode(&bad), None);
    assert_eq!(CrashRecord::all().modifiers.iter().count(), 9);

    let mut journal = CrashJournal::default();
    assert_eq!(journal.observe(CrashRecord::EMPTY), None);
    assert_eq!(journal.observe(record), Some(bytes.clone()));
    assert_eq!(journal.observe(record), None);
    assert_eq!(journal.observe(CrashRecord::EMPTY), Some(Vec::new()));

    // Recovery repairs what is still down and not physically down, from an
    // unreadable file too. "Physically down" is what T1 saw (R122, R49
    // F4): a button the person pressed while the new handle's tap ran is
    // left alone.
    let crashed = |tap_first: bool| {
        let clock = SimClock::new();
        let mut shim = SimShim::new(clock, vec![display("a", 0.0, 100.0)]);
        shim.post_key(macos::vk::SHIFT, true, false, 0, 40).unwrap();
        shim.post_button(Button::Left, true, LocalPoint::default(), 1, 0)
            .unwrap();
        shim.crash();
        shim.create();
        if tap_first {
            shim.tap_start(TapLocation::Session, TapOption::Filter, capture_mask(26))
                .unwrap();
        }
        shim.hardware(Hardware::Button {
            button: Button::Left,
            down: true,
        });
        shim.take_calls();
        shim
    };
    let mut shim = crashed(true);
    let recovery = recover(&mut shim, None);
    assert_eq!(
        recovery,
        Recovery {
            keys: 1,
            buttons: 0,
            errors: 0
        }
    );
    assert_eq!(
        shim.take_calls(),
        vec![crate::sim::SimCall::RepairUp(
            RepairKind::Key,
            macos::vk::SHIFT
        )]
    );
    assert!(!shim.key_down(macos::vk::SHIFT));
    // Pressed before any tap ran, T1 does not know it: the button gets one
    // extra up, which R144 accepts as harmless.
    let mut shim = crashed(false);
    let recovery = recover(&mut shim, None);
    assert_eq!(
        recovery,
        Recovery {
            keys: 1,
            buttons: 1,
            errors: 0
        }
    );
    // Recovery never posts while inhibit is set (R65): each refused repair
    // is counted.
    let mut shim = crashed(true);
    shim.set_inhibit(true).unwrap();
    shim.take_calls();
    let recovery = recover(&mut shim, None);
    assert_eq!(
        recovery,
        Recovery {
            keys: 0,
            buttons: 0,
            errors: 1
        }
    );
    assert!(shim.take_calls().is_empty());
    assert!(shim.key_down(macos::vk::SHIFT));
}

// ---------------------------------------------------------------------------
// Locking together (ported Flowbar lock-policy tests; R139 item 22)
// ---------------------------------------------------------------------------

/// Flowbar `onlyALockThePersonAskedForLocksTheOtherMacs`, ported.
#[test]
fn only_a_lock_the_person_asked_for_locks_the_other_macs() {
    let mut policy = DeskLockPolicy::default();
    let s = |t: f64| (t * SEC as f64) as u64;
    assert!(policy.shares(s(100.0), s(0.5), false));
    // A screen saver or display sleep comes after at least a minute idle.
    assert!(!policy.shares(s(200.0), s(90.0), false));
    assert!(!policy.shares(s(300.0), s(1.0), true));
    // The lock that sleep makes can be seen just before or after it.
    policy.power_changed(s(400.0));
    assert!(!policy.shares(s(398.0), s(1.0), false));
    assert!(!policy.shares(s(403.0), s(1.0), false));
    assert!(policy.shares(s(410.0), s(1.0), false));
    // A lock the desk asked for is kept here, once.
    policy.desk_requested(s(500.0));
    assert!(!policy.shares(s(501.0), 0, false));
    assert!(policy.shares(s(502.0), 0, false));
    // Unlocking, or a request that never locked, does not hold back the
    // next.
    policy.desk_requested(s(600.0));
    policy.unlocked();
    assert!(policy.shares(s(601.0), 0, false));
    policy.desk_requested(s(700.0));
    assert!(policy.shares(s(711.0), 0, false));
}

/// Three Macs' lock policies, without a coordinator: each receiver decides
/// for itself.
struct LockDesk {
    macs: [LockTogether; 3],
    locked: [bool; 3],
    counts: [u32; 3],
    idle: [u64; 3],
    sleeping: [bool; 3],
    locks_together: bool,
    now: u64,
}

impl LockDesk {
    fn new() -> LockDesk {
        LockDesk {
            macs: Default::default(),
            locked: [false; 3],
            counts: [0; 3],
            idle: [0; 3],
            sleeping: [false; 3],
            locks_together: false,
            now: 0,
        }
    }

    /// macOS reports that Mac `i` locked (Flowbar `screenDidLock`).
    fn screen_did_lock(&mut self, i: usize) {
        self.locked[i] = true;
        self.macs[i].screen_did_lock(self.now, self.idle[i]);
    }

    /// A person locks Mac `i`.
    fn lock(&mut self, i: usize) {
        self.screen_did_lock(i);
    }

    fn unlock_all(&mut self) {
        for i in 0..3 {
            self.locked[i] = false;
            self.macs[i].screen_did_unlock();
        }
    }

    /// Lets the share delay pass; each lock that spreads asks the other
    /// Macs. As in Flowbar's test, macOS's own lock notification on a Mac
    /// the desk locked is delivered by the test ([`LockDesk::screen_did_lock`]).
    fn settle(&mut self) {
        for _ in 0..3 {
            self.now += LOCK_SHARE_DELAY_NS;
            for i in 0..3 {
                let spread =
                    self.macs[i].poll(self.now, self.sleeping[i], self.locks_together, true);
                if spread != Some(true) {
                    continue;
                }
                for j in (0..3).filter(|j| *j != i) {
                    let by = [A, B, C][i];
                    if self.macs[j].lock_requested(
                        self.now,
                        by,
                        self.locked[j],
                        self.locks_together,
                    ) {
                        self.counts[j] += 1;
                        self.locked[j] = true;
                    }
                }
            }
        }
    }
}

/// Flowbar `lockingOneMacLocksTheOthersWithoutEchoOnlyWhenTheCoordinatorSaysSo`,
/// policy half: Muster has no coordinator, so the desk-wide setting is
/// checked by each receiver, and a lock spreads per receiver without echo.
#[test]
fn locking_one_mac_locks_the_others_without_echo() {
    let mut desk = LockDesk::new();
    // Off, which is the default, a lock stays on its Mac.
    desk.lock(1);
    desk.settle();
    assert_eq!(desk.counts, [0, 0, 0]);
    desk.unlock_all();
    desk.locks_together = true;

    // One Mac's lock locks the other two. Their locks, which the desk asked
    // for, do not come back.
    desk.lock(1);
    desk.settle();
    assert_eq!(desk.counts, [1, 0, 1]);
    desk.screen_did_lock(0);
    desk.screen_did_lock(2);
    desk.settle();
    assert_eq!(desk.counts, [1, 0, 1]);
    desk.unlock_all();

    // Another Mac's own lock locks both others.
    desk.lock(0);
    desk.settle();
    assert_eq!(desk.counts, [1, 1, 2]);
    desk.screen_did_lock(1);
    desk.screen_did_lock(2);
    desk.settle();
    assert_eq!(desk.counts, [1, 1, 2]);
    desk.unlock_all();

    // A Mac already locked is left as it is.
    desk.locked[2] = true;
    desk.lock(1);
    desk.settle();
    assert_eq!(desk.counts, [2, 1, 2]);
    assert!(
        desk.macs[2]
            .history()
            .any(|e| *e == LockEvent::AlreadyLocked(B))
    );
    desk.unlock_all();

    // macOS locking a Mac after idle time, or as it sleeps, locks nothing
    // else.
    desk.idle[2] = 120 * SEC;
    desk.lock(2);
    desk.settle();
    desk.idle[2] = 0;
    desk.unlock_all();
    desk.sleeping[2] = true;
    desk.macs[2].power_changed(desk.now);
    desk.lock(2);
    desk.settle();
    assert_eq!(desk.counts, [2, 1, 2]);
    let shared: Vec<bool> = desk.macs[2]
        .history()
        .filter_map(|e| match e {
            LockEvent::Locked { shared } => Some(*shared),
            _ => None,
        })
        .collect();
    assert_eq!(shared[shared.len() - 2..], [false, false]);

    // Turned off again, a lock stays on its Mac.
    desk.unlock_all();
    desk.sleeping[2] = false;
    desk.locks_together = false;
    desk.lock(1);
    desk.settle();
    assert_eq!(desk.counts, [2, 1, 2]);
    assert!(
        desk.macs
            .iter()
            .all(|m| m.history().count() <= LOCK_HISTORY)
    );
}
