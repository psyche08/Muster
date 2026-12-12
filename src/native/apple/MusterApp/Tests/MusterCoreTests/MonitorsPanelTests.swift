// The panel's Displays section (ADR 0437 §7, menu-bar-ui §4.7 and §4.9):
// preview throttling, commits on release and on ±5 % steps, the thumb and
// the write states, and Disconnect… confirmed inline before it is sent.
#if os(macOS)
import XCTest
import MusterCore
@testable import MusterUI

final class PreviewThrottleTests: XCTestCase {
    func testHoldsTheNewestValueUntilTheIntervalPasses() {
        var throttle = PreviewThrottle(interval: 0.05)
        XCTAssertEqual(throttle.offer(10, at: 0), 10)
        XCTAssertNil(throttle.offer(12, at: 0.02))
        XCTAssertNil(throttle.offer(14, at: 0.03))
        XCTAssertEqual(throttle.held, 14)
        XCTAssertEqual(throttle.due ?? 0, 0.05, accuracy: 1e-9)
        XCTAssertNil(throttle.flush(at: 0.04))
        XCTAssertEqual(throttle.flush(at: 0.05), 14)
        XCTAssertNil(throttle.due)
        XCTAssertNil(throttle.offer(16, at: 0.07))
        throttle.reset()
        XCTAssertNil(throttle.held)
        XCTAssertEqual(throttle.offer(18, at: 0.08), 18)
    }
}

final class BrightnessControlTests: XCTestCase {
    private let continuous = PanelFixtures.monitorRow("uuid-built-in", title: "Built-in Retina Display")
    private let onRelease = PanelFixtures.monitorRow("uuid-studio", title: "Studio Display", apply: .onRelease, applied: 40)

    /// CONTINUOUS rows preview at least preview_interval_ms apart while
    /// dragging, then commit once where the pointer let go.
    func testContinuousPreviewsAreSpacedAndTheReleaseCommitsOnce() {
        var control = BrightnessControl()
        var sent: [(TimeInterval, Muster_App_SetLevel)] = []
        for tick in 0..<20 {
            let now = Double(tick) * 0.01
            if let preview = control.drag(continuous, to: UInt32(30 + tick), at: now) { sent.append((now, preview)) }
            if let held = control.flush(continuous, at: now) { sent.append((now, held)) }
        }
        XCTAssertGreaterThan(sent.count, 1)
        XCTAssertTrue(sent.allSatisfy { !$0.1.commit && $0.1.key == "monitors.uuid-built-in" })
        for (earlier, later) in zip(sent, sent.dropFirst()) {
            XCTAssertGreaterThanOrEqual(later.0 - earlier.0, 0.05 - 1e-9)
        }
        XCTAssertEqual(control.dragging, 49)
        let commit = control.release(continuous)
        XCTAssertEqual(commit, .with { $0.key = "monitors.uuid-built-in"; $0.percent = 49; $0.commit = true })
        XCTAssertNil(control.dragging)
        XCTAssertNil(control.release(continuous), "a release with no drag sends nothing")
    }

    /// ON_RELEASE rows move the thumb and send only the commit.
    func testOnReleaseSendsOnlyTheCommit() {
        var control = BrightnessControl()
        for tick in 0..<10 {
            XCTAssertNil(control.drag(onRelease, to: UInt32(50 + tick), at: Double(tick)))
            XCTAssertNil(control.flush(onRelease, at: Double(tick) + 0.5))
        }
        XCTAssertEqual(BrightnessControl.shown(onRelease, dragging: control.dragging), 59)
        XCTAssertEqual(control.release(onRelease), .with { $0.key = "monitors.uuid-studio"; $0.percent = 59; $0.commit = true })
    }

    /// Arrow keys and VoiceOver step 5 % from the thumb and commit each
    /// step; nothing at the ends or while blocked.
    func testStepsCommitFivePercent() {
        func step(_ row: Muster_App_MonitorRow, _ direction: Int) -> Muster_App_SetLevel? {
            var control = BrightnessControl()
            return control.step(row, direction: direction)
        }
        XCTAssertEqual(step(continuous, 1), .with { $0.key = "monitors.uuid-built-in"; $0.percent = 69; $0.commit = true })
        XCTAssertEqual(step(continuous, -1)?.percent, 59)
        // The level in flight is where steps start.
        let pending = PanelFixtures.monitorRow("uuid-studio", title: "Studio Display", applied: 40, target: 55, write: .pending)
        XCTAssertEqual(step(pending, 1)?.percent, 60)
        XCTAssertEqual(step(PanelFixtures.monitorRow("a", title: "A", applied: 98), 1)?.percent, 100)
        XCTAssertNil(step(PanelFixtures.monitorRow("a", title: "A", applied: 100), 1))
        XCTAssertNil(step(PanelFixtures.monitorRow("a", title: "A", applied: 0), -1))
        let locked = PanelFixtures.monitorRow("a", title: "A", block: .locked, stateText: "Mac-C is locked")
        XCTAssertNil(step(locked, 1))
        var control = BrightnessControl()
        XCTAssertNil(control.drag(locked, to: 20, at: 0))
        XCTAssertNil(control.dragging)
        var unknown = continuous
        unknown.hasLevel_p = false
        XCTAssertNil(step(unknown, 1))
    }

    /// Steps faster than Rust's round trip start from the last commit, not
    /// from the level Rust last pushed: three presses from 64 % end at 79 %.
    /// The last commit is dropped once Rust shows it.
    func testStepsWithoutAPushInBetweenKeepClimbing() {
        var control = BrightnessControl()
        XCTAssertEqual(control.step(continuous, direction: 1)?.percent, 69)
        XCTAssertEqual(control.step(continuous, direction: 1)?.percent, 74)
        XCTAssertEqual(control.step(continuous, direction: 1)?.percent, 79)
        XCTAssertEqual(control.shown(continuous), 79)
        // musterd reports the first commit as its target: still climbing.
        var first = continuous
        first.hasTarget_p = true
        first.targetPercent = 69
        first.write = .pending
        control.observe(first)
        XCTAssertEqual(control.sent, 79)
        XCTAssertEqual(control.shown(first), 79)
        // Then the last one: Rust's row speaks for itself again.
        var last = first
        last.targetPercent = 79
        control.observe(last)
        XCTAssertNil(control.sent)
        XCTAssertEqual(control.shown(last), 79)
        XCTAssertEqual(control.step(last, direction: -1)?.percent, 74)
    }

    /// After a release the thumb stays where it was let go until Rust's
    /// status catches up, and returns to the verified level on a failure.
    func testThumbStaysAtTheReleaseUntilRustShowsIt() {
        var control = BrightnessControl()
        _ = control.drag(onRelease, to: 70, at: 0)
        XCTAssertEqual(control.release(onRelease)?.percent, 70)
        XCTAssertEqual(control.shown(onRelease), 70, "not back at 40 %")
        var failed = onRelease
        failed.write = .failed
        control.observe(failed)
        XCTAssertNil(control.sent)
        XCTAssertEqual(control.shown(failed), 40)
        // Rust settling somewhere else with nothing in flight also ends it.
        _ = control.drag(onRelease, to: 70, at: 0)
        _ = control.release(onRelease)
        var settled = onRelease
        settled.appliedPercent = 75
        control.observe(settled)
        XCTAssertEqual(control.shown(settled), 75)
        // A push that changes nothing Rust says about the level keeps it.
        _ = control.drag(onRelease, to: 70, at: 0)
        _ = control.release(settled)
        var unrelated = settled
        unrelated.title = "Studio Display (2)"
        control.observe(unrelated)
        XCTAssertEqual(control.shown(unrelated), 70)
    }

    /// The thumb: the target while one is pending, the verified level
    /// after a failure, the pointer while dragging.
    func testThumbFollowsTheWriteState() {
        let pending = PanelFixtures.monitorRow("s", title: "S", applied: 40, target: 55, write: .pending)
        XCTAssertEqual(BrightnessControl.shown(pending), 55)
        var failed = pending
        failed.write = .failed
        XCTAssertEqual(BrightnessControl.shown(failed), 40)
        XCTAssertEqual(BrightnessControl.shown(pending, dragging: 70), 70)
    }

    func testRowTextFollowsTheWriteStateAndBlocks() {
        let en = Locale(identifier: "en_US")
        XCTAssertEqual(MonitorRowText.trailing(continuous, shown: 64, locale: en), "64%")
        XCTAssertNil(MonitorRowText.stateLine(continuous))
        XCTAssertFalse(MonitorRowText.pending(continuous))
        XCTAssertEqual(MonitorRowText.accessibilityValue(continuous, shown: 64, locale: en), "64%")

        let pending = PanelFixtures.monitorRow("s", title: "S", applied: 40, target: 55, write: .pending)
        XCTAssertTrue(MonitorRowText.pending(pending))
        XCTAssertNil(MonitorRowText.stateLine(pending))

        let deferred = PanelFixtures.monitorRow("s", title: "S", write: .deferred, stateText: "Applies when the displays settle")
        XCTAssertEqual(MonitorRowText.stateLine(deferred), "Applies when the displays settle")
        XCTAssertEqual(MonitorRowText.accessibilityValue(deferred, shown: 64, locale: en), "64%, Applies when the displays settle")

        let failed = PanelFixtures.monitorRow("s", title: "S", write: .failed, stateText: "亮度未能更改",
                                              actions: [PanelFixtures.action("retry", "重试", role: .primary)])
        XCTAssertEqual(MonitorRowText.stateLine(failed), "亮度未能更改")
        XCTAssertEqual(failed.tone, .failed)
        // Pending shows a progress view; deferred and failed a glyph in
        // the row's tone.
        XCTAssertNil(MonitorRowText.stateGlyph(pending))
        XCTAssertNil(MonitorRowText.stateGlyph(continuous))
        XCTAssertEqual(MonitorRowText.stateGlyph(deferred), "clock")
        XCTAssertEqual(MonitorRowText.stateGlyph(failed), "exclamationmark.triangle.fill")
        // Return on a failed row presses its PRIMARY Try Again.
        XCTAssertEqual(PanelTone.returnAction(failed.actions)?.id, "retry")

        // A block replaces the percent; the slider is disabled.
        let asleep = PanelFixtures.monitorRow("s", title: "S", block: .asleep, stateText: "Display is asleep")
        XCTAssertEqual(MonitorRowText.trailing(asleep, shown: 64, locale: en), "Display is asleep")
        XCTAssertNil(MonitorRowText.stateLine(asleep))
        XCTAssertNil(MonitorRowText.stateGlyph(asleep))
        XCTAssertFalse(BrightnessControl.adjustable(asleep))
        XCTAssertEqual(MonitorRowText.accessibilityValue(asleep, shown: 64, locale: en), "Display is asleep")
    }
}

@MainActor
final class MonitorsPanelModelTests: XCTestCase {
    /// Disconnect… asks first, inline in its row; the confirmation survives
    /// a displays push while Rust still offers it, and only Confirm sends.
    func testDisconnectIsConfirmedInline() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        model.update(menuBar: PanelFixtures.menuBar(), desk: nil, monitors: PanelFixtures.monitors())
        model.press(PanelFixtures.disconnect, rowKey: "monitors.uuid-studio")
        XCTAssertEqual(recorder.events, [])
        var pushed = PanelFixtures.monitors()
        pushed.groups[0].rows[1].appliedPercent = 55
        model.update(menuBar: PanelFixtures.menuBar(), desk: nil, monitors: pushed)
        XCTAssertEqual(model.pending?.rowKey, "monitors.uuid-studio")
        let text = InlineConfirmText(PanelFixtures.disconnect)
        XCTAssertEqual(text.title, "Disconnect Studio Display?")
        XCTAssertEqual(text.confirmAction.label, "Disconnect")
        XCTAssertEqual(PanelActionStyle(text.confirmAction.role), .destructive)
        model.confirmPending()
        XCTAssertEqual(recorder.events, [.menuAction("monitors.uuid-studio", "disconnect")])
        // A display that went away takes its confirmation with it.
        model.press(PanelFixtures.disconnect, rowKey: "monitors.uuid-studio")
        var gone = PanelFixtures.monitors()
        gone.groups[0].rows.removeLast()
        model.update(menuBar: PanelFixtures.menuBar(), desk: nil, monitors: gone)
        XCTAssertNil(model.pending)
    }

    /// The section is Rust's lists and text in order, and its controls are
    /// the rows' sliders, Rust's actions and the "…" menus: there is no Dim
    /// all or Restore (S13), and nothing Swift adds besides.
    func testDisplaysSectionDrawsRustsListsAndNoDimAllOrRestore() {
        var view = PanelFixtures.monitors()
        view.notice = "Mac-C's displays are not shown until it is shared"
        view.noticeTone = .attention
        view.emptyText = ""
        XCTAssertEqual(MonitorsPanelSection.elements(view), [
            .group(view.groups[0]), .disconnectedTitle, .disconnected(view.disconnected[0]),
            .notice("Mac-C's displays are not shown until it is shared", .attention),
        ])
        var loading = Muster_App_MonitorsView.with {
            $0.supported = true
            $0.loading = true
            $0.loadingText = "Reading displays…"
            $0.emptyText = "No displays"
        }
        XCTAssertEqual(MonitorsPanelSection.elements(loading), [.loading("Reading displays…"), .empty("No displays")])
        loading.loading = false
        XCTAssertEqual(MonitorsPanelSection.elements(loading), [.empty("No displays")])

        let menuBar = PanelFixtures.menuBar(attention: [], sessions: [])
        let order = PanelLayout.focusOrder(body: PanelLayout.body(menuBar: menuBar, desk: nil, monitors: view),
                                           menuBar: menuBar, monitors: view)
        let rustActions = Set((view.groups.flatMap(\.rows).flatMap(\.actions) + view.disconnected.flatMap(\.actions)).map(\.id))
        for id in order {
            switch id {
            case .monitor, .moreActions, .disconnected, .open, .device, .devicesMore, .sessionsMore, .settings, .quit:
                break
            case .action(_, let actionID):
                XCTAssertTrue(rustActions.contains(actionID), actionID)
            default:
                XCTFail("unexpected control \(id)")
            }
        }
    }

    func testReconnectAndForgetAreSentWithTheDisconnectedKey() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        let row = PanelFixtures.monitors().disconnected[0]
        for action in row.actions { model.press(action, rowKey: row.key) }
        XCTAssertEqual(recorder.events, [.menuAction("monitors.disconnected.uuid-lg", "reconnect"),
                                         .menuAction("monitors.disconnected.uuid-lg", "forget")])
    }

    /// Slider values go out as MonitorsIntent.set_level through the
    /// section's sender.
    func testLevelsAreSentAsMonitorsIntents() throws {
        let recorder = PanelRecorder()
        let model = recorder.model()
        let row = PanelFixtures.monitors().groups[0].rows[0]
        var control = BrightnessControl()
        let step = try XCTUnwrap(control.step(row, direction: 1))
        model.send.monitors(.setLevel(step))
        XCTAssertEqual(recorder.events, [.monitors(.setLevel(.with { $0.key = "monitors.uuid-built-in"; $0.percent = 69; $0.commit = true }))])
    }

    /// The disabled Disconnect… of the last display sends nothing and
    /// shows Rust's reason.
    func testTheLastDisplayCannotBeDisconnected() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        var last = PanelFixtures.disconnect
        last.enabled = false
        last.disabledReason = "Keep at least one display connected"
        model.press(last, rowKey: "monitors.uuid-built-in")
        XCTAssertNil(model.pending)
        XCTAssertEqual(recorder.events, [])
    }
}
#endif
