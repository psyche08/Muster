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
        XCTAssertEqual(BrightnessControl.step(continuous, direction: 1),
                       .with { $0.key = "monitors.uuid-built-in"; $0.percent = 69; $0.commit = true })
        XCTAssertEqual(BrightnessControl.step(continuous, direction: -1)?.percent, 59)
        // The level in flight is where steps start.
        let pending = PanelFixtures.monitorRow("uuid-studio", title: "Studio Display", applied: 40, target: 55, write: .pending)
        XCTAssertEqual(BrightnessControl.step(pending, direction: 1)?.percent, 60)
        XCTAssertEqual(BrightnessControl.step(PanelFixtures.monitorRow("a", title: "A", applied: 98), direction: 1)?.percent, 100)
        XCTAssertNil(BrightnessControl.step(PanelFixtures.monitorRow("a", title: "A", applied: 100), direction: 1))
        XCTAssertNil(BrightnessControl.step(PanelFixtures.monitorRow("a", title: "A", applied: 0), direction: -1))
        let locked = PanelFixtures.monitorRow("a", title: "A", block: .locked, stateText: "Mac-C is locked")
        XCTAssertNil(BrightnessControl.step(locked, direction: 1))
        var control = BrightnessControl()
        XCTAssertNil(control.drag(locked, to: 20, at: 0))
        XCTAssertNil(control.dragging)
        var unknown = continuous
        unknown.hasLevel_p = false
        XCTAssertNil(BrightnessControl.step(unknown, direction: 1))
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

        // A block replaces the percent; the slider is disabled.
        let asleep = PanelFixtures.monitorRow("s", title: "S", block: .asleep, stateText: "Display is asleep")
        XCTAssertEqual(MonitorRowText.trailing(asleep, shown: 64, locale: en), "Display is asleep")
        XCTAssertNil(MonitorRowText.stateLine(asleep))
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
        let step = try XCTUnwrap(BrightnessControl.step(row, direction: 1))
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
