// Settings › Displays (archived ADR 0438 §4): which sections show, what each row
// shows, what the brightness slider sends for each apply mode and when its
// thumb follows Rust again, the DDC/CI switch, and the disconnected
// displays' Reconnect and Forget.
#if os(macOS)
import AppKit
import MusterCore
import SwiftUI
import XCTest
@testable import MusterUI

final class DisplaysSettingsTests: XCTestCase {
    /// What a control sent, and the confirmations it showed.
    private final class Recorder {
        var sent: [Intent.OneOf_It] = []
        var shown: [SettingsConfirmation] = []
        lazy var actions = SettingsActions(send: { self.sent.append($0) }, present: { self.shown.append($0) })
    }

    private func action(_ id: String, _ label: String, role: Muster_App_ActionRole = .secondary,
                        confirm: Muster_App_Confirm? = nil, enabled: Bool = true) -> Muster_App_PanelAction {
        Muster_App_PanelAction.with {
            $0.id = id
            $0.label = label
            $0.role = role
            $0.enabled = enabled
            if let confirm { $0.confirm = confirm }
        }
    }

    /// A built-in display that previews while dragged.
    private func builtIn() -> Muster_App_MonitorRow {
        Muster_App_MonitorRow.with {
            $0.key = "monitors.built-in"
            $0.uuid = "built-in"
            $0.title = "Built-in Retina Display"
            $0.detail = "Built-in · 14-inch · Main · 1512 × 982 · 120 Hz"
            $0.builtIn = true
            $0.method = .displayServices
            $0.methodText = "Built-in brightness"
            $0.apply = .continuous
            $0.previewIntervalMs = 50
            $0.hasLevel_p = true
            $0.appliedPercent = 64
            $0.a11YLabel = "Built-in Retina Display brightness"
        }
    }

    /// An external DDC/CI display that applies on release.
    private func studio() -> Muster_App_MonitorRow {
        let disconnect = Muster_App_Confirm.with {
            $0.title = "Disconnect Studio Display?"
            $0.message = "It turns off as if unplugged until you reconnect it here or restart this Mac."
            $0.confirmLabel = "Disconnect"
            $0.cancelLabel = "Cancel"
        }
        return Muster_App_MonitorRow.with {
            $0.key = "monitors.studio"
            $0.uuid = "studio"
            $0.title = "Studio Display"
            $0.detail = "External · 27-inch · 2560 × 1440 · 60 Hz"
            $0.method = .ddc
            $0.methodText = "DDC/CI · Last read 3 min ago"
            $0.apply = .onRelease
            $0.hasLevel_p = true
            $0.appliedPercent = 40
            $0.write = .stale
            $0.ddcAvailable = true
            $0.ddcEnabled = true
            $0.actions = [
                action("refresh", "Refresh"),
                action("disconnect", "Disconnect…", role: .destructive, confirm: disconnect),
            ]
            $0.a11YLabel = "Studio Display brightness"
        }
    }

    /// The view app-core projects for this Mac with two displays, one
    /// disconnected display and a notice.
    private func displays() -> Muster_App_MonitorsView {
        Muster_App_MonitorsView.with {
            $0.supported = true
            $0.scopeLabel = "This Mac"
            $0.groups = [Muster_App_MonitorGroup.with {
                $0.key = "monitors.group.a"
                $0.deviceID = "a"
                $0.title = "This Mac"
                $0.thisMac = true
                $0.expanded = true
                $0.presence = .online
                $0.summary = "2 displays"
                $0.rows = [builtIn(), studio()]
            }]
            $0.disconnected = [Muster_App_DisconnectedMonitor.with {
                $0.key = "monitors.disconnected.lg"
                $0.uuid = "lg"
                $0.title = "LG UltraFine"
                $0.actions = [action("reconnect", "Reconnect", role: .primary), action("forget", "Forget")]
            }]
            $0.notice = "Flowbar also changes brightness on this Mac"
            $0.noticeTone = .attention
            $0.askBeforeDim = true
            $0.askBeforeDimLabel = "Ask before dimming"
        }
    }

    private func level(_ key: String, _ percent: UInt32, commit: Bool) -> Intent.OneOf_It {
        .monitors(Muster_App_MonitorsIntent.with {
            $0.op = .setLevel(Muster_App_SetLevel.with {
                $0.key = key
                $0.percent = percent
                $0.commit = commit
            })
        })
    }

    private func levels(_ sends: [Muster_App_SetLevel?]) -> [Muster_App_SetLevel] { sends.compactMap { $0 } }

    // MARK: Sections

    func testSectionsInOrder() {
        XCTAssertEqual(DisplaysSettings.sections(displays()),
                       [.group("monitors.group.a"), .disconnected, .options, .notice])
    }

    /// While loading, Rust's loading text and no "Ask before dimming",
    /// which Rust labels only once the displays are listed.
    func testLoadingShowsOnlyTheIndicator() {
        let loading = Muster_App_MonitorsView.with {
            $0.supported = true
            $0.loading = true
            $0.loadingText = "Reading displays…"
        }
        XCTAssertEqual(DisplaysSettings.sections(loading), [.loading])
    }

    func testEmptyTextShowsOnceListed() {
        let empty = Muster_App_MonitorsView.with {
            $0.supported = true
            $0.emptyText = "Brightness can't be changed on these displays"
        }
        XCTAssertEqual(DisplaysSettings.sections(empty), [.notice])
    }

    // MARK: A display row

    func testRowPartsFollowRustsFields() {
        XCTAssertEqual(DisplaysSettingsRow.parts(builtIn()), [.detail, .brightness, .percent, .control])
        XCTAssertEqual(DisplaysSettingsRow.parts(studio()), [.detail, .brightness, .percent, .control, .ddc, .actions])
        var bare = builtIn()
        bare.detail = ""
        bare.methodText = ""
        XCTAssertEqual(DisplaysSettingsRow.parts(bare), [.brightness, .percent], "no empty detail or Control line")
    }

    func testDdcSwitchShowsOnlyWhileDdcIsAvailable() {
        var builtIn = builtIn()
        builtIn.ddcEnabled = true
        XCTAssertFalse(DisplaysSettingsRow.parts(builtIn).contains(.ddc), "a built-in display has no DDC/CI")
        var studio = studio()
        studio.ddcEnabled = false
        XCTAssertTrue(DisplaysSettingsRow.parts(studio).contains(.ddc), "the switch shows while it is off")
        studio.ddcAvailable = false
        XCTAssertFalse(DisplaysSettingsRow.parts(studio).contains(.ddc))
    }

    func testSliderShowsOnlyWithALevel() {
        var row = studio()
        row.hasLevel_p = false
        row.appliedPercent = 0
        let parts = DisplaysSettingsRow.parts(row)
        XCTAssertFalse(parts.contains(.brightness))
        XCTAssertFalse(parts.contains(.percent))
        XCTAssertEqual(parts, [.detail, .control, .ddc, .actions])
    }

    func testBlockedRowShowsItsStateInPlaceOfThePercent() {
        var row = builtIn()
        row.block = .covered
        row.stateText = "Covered by Muster"
        XCTAssertEqual(DisplaysSettingsRow.parts(row), [.detail, .brightness, .control, .state])
    }

    // MARK: The brightness slider

    func testContinuousRowPreviewsNoFasterThanItsIntervalThenCommitsOnRelease() {
        let row = builtIn()
        var slider = DisplayLevelSlider()
        let start = Date(timeIntervalSinceReferenceDate: 0)
        slider.begin()
        let sends = [
            slider.move(to: 60, row: row, now: start),
            slider.move(to: 58, row: row, now: start.addingTimeInterval(0.02)),
            slider.move(to: 55.4, row: row, now: start.addingTimeInterval(0.06)),
            slider.end(row: row),
        ]
        XCTAssertEqual(levels(sends).map(\.percent), [60, 55, 55])
        XCTAssertEqual(levels(sends).map(\.commit), [false, false, true])
        XCTAssertEqual(Set(levels(sends).map(\.key)), ["monitors.built-in"])
    }

    func testOnReleaseRowSendsNothingWhileDraggedAndOneCommit() {
        let row = studio()
        var slider = DisplayLevelSlider()
        slider.begin()
        XCTAssertNil(slider.move(to: 70, row: row))
        XCTAssertNil(slider.move(to: 75, row: row))
        XCTAssertEqual(slider.shown(row), 75, "the thumb follows the drag")
        let commit = slider.end(row: row)
        XCTAssertEqual(commit?.percent, 75)
        XCTAssertEqual(commit?.commit, true)
    }

    func testReleaseWithoutMovingSendsNothing() {
        let row = builtIn()
        var slider = DisplayLevelSlider()
        slider.begin()
        XCTAssertNil(slider.end(row: row))
        XCTAssertNil(slider.end(row: row), "a second release is not a drag")
    }

    func testChangeWithoutADragCommitsAtOnce() {
        let row = studio()
        var slider = DisplayLevelSlider()
        let commit = slider.move(to: 45, row: row)
        XCTAssertEqual(commit?.percent, 45)
        XCTAssertEqual(commit?.commit, true)
        XCTAssertNil(slider.move(to: 45, row: row), "the same value again sends nothing")
    }

    func testAccessibilityStepsFivePercentAndCommitsEachStep() {
        let row = builtIn()
        var slider = DisplayLevelSlider()
        let up = slider.step(up: true, row: row)
        XCTAssertEqual(up?.percent, 69)
        XCTAssertEqual(up?.commit, true)
        let down = slider.step(up: false, row: row)
        XCTAssertEqual(down?.percent, 64)

        var top = builtIn()
        top.appliedPercent = 98
        var atTop = DisplayLevelSlider()
        XCTAssertEqual(atTop.step(up: true, row: top)?.percent, 100)
        let old = top
        top.appliedPercent = 100
        atTop.settle(top, from: old)
        XCTAssertNil(atTop.held, "Rust echoed 100")
        XCTAssertNil(atTop.step(up: true, row: top), "already at the top")
    }

    func testThumbShowsTheTargetWhileOneIsWaiting() {
        var row = studio()
        let slider = DisplayLevelSlider()
        XCTAssertEqual(slider.shown(row), 40)
        row.hasTarget_p = true
        row.targetPercent = 75
        row.write = .pending
        XCTAssertEqual(slider.shown(row), 75)
    }

    /// A slider released at `percent` on `row`, waiting for Rust's echo.
    private func released(at percent: Double, on row: Muster_App_MonitorRow, now: Date = Date()) -> DisplayLevelSlider {
        var slider = DisplayLevelSlider()
        slider.begin()
        _ = slider.move(to: percent, row: row, now: now)
        XCTAssertEqual(slider.end(row: row, now: now)?.commit, true)
        return slider
    }

    func testThumbHoldsTheReleasedValueUntilRustEchoesIt() {
        let row = builtIn()
        var slider = released(at: 30, on: row)
        XCTAssertEqual(slider.shown(row), 30, "no jump back before Rust's echo")
        var echo = row
        echo.hasTarget_p = true
        echo.targetPercent = 30
        echo.write = .pending
        slider.settle(echo, from: row)
        XCTAssertNil(slider.held, "the thumb follows Rust again")
        XCTAssertEqual(slider.shown(echo), 30)
    }

    func testFailedWriteBringsTheThumbBackToTheVerifiedLevel() {
        let row = builtIn()
        var slider = released(at: 30, on: row)
        // A failed write clears the target and keeps the applied level.
        var failed = row
        failed.write = .failed
        failed.stateText = "Couldn't change the brightness"
        failed.tone = .failed
        slider.settle(failed, from: row)
        XCTAssertEqual(slider.shown(failed), 64)
    }

    /// musterd refuses the commit: app-core leaves the row as it was and
    /// sets a FAILED notice. The thumb goes back to the level Rust shows.
    func testRefusedCommitBringsTheThumbBack() {
        let row = studio()
        var slider = released(at: 75, on: row)
        XCTAssertEqual(slider.shown(row), 75)

        var refused = displays()
        refused.notice = "Couldn't change the brightness: Brightness can't be changed on this display"
        refused.noticeTone = .failed
        XCTAssertEqual(DisplaysSettings.refusal(refused), refused.notice)
        XCTAssertEqual(DisplaysSettings.refusal(displays()), "", "the Flowbar notice is not a refusal")

        slider.release()
        XCTAssertEqual(slider.shown(row), DisplayLevelSlider.percent(row))
        XCTAssertEqual(slider.shown(row), 40)
    }

    /// A late answer to a preview and a stale reading's age change the row
    /// between the release and the echo; neither ends the hold.
    func testOtherRowChangesKeepTheChosenLevel() {
        let start = Date(timeIntervalSinceReferenceDate: 0)
        let row = builtIn()
        var slider = DisplayLevelSlider()
        slider.begin()
        XCTAssertEqual(slider.move(to: 40, row: row, now: start)?.commit, false)
        XCTAssertNil(slider.move(to: 30, row: row, now: start.addingTimeInterval(0.02)), "throttled")
        XCTAssertEqual(slider.end(row: row, now: start.addingTimeInterval(0.03))?.percent, 30)
        var preview = row
        preview.hasTarget_p = true
        preview.targetPercent = 40
        preview.write = .pending
        slider.settle(preview, from: row)
        XCTAssertEqual(slider.shown(preview), 30, "no jump to the preview's 40")
        var echo = preview
        echo.targetPercent = 30
        slider.settle(echo, from: preview)
        XCTAssertNil(slider.held)

        let stale = studio()
        var ddc = released(at: 75, on: stale)
        var later = stale
        later.methodText = "DDC/CI · Last read 4 min ago"
        ddc.settle(later, from: stale)
        XCTAssertEqual(ddc.shown(later), 75, "a reading's age is no echo")
    }

    func testRowThatStopsTakingInputEndsTheHold() {
        let row = builtIn()
        var slider = released(at: 30, on: row)
        var covered = row
        covered.block = .covered
        covered.stateText = "Covered by Muster"
        slider.settle(covered, from: row)
        XCTAssertNil(slider.held)
        XCTAssertEqual(slider.shown(covered), 64)
    }

    func testHoldEndsAtTheLatestAfterItsLimit() {
        let start = Date(timeIntervalSinceReferenceDate: 0)
        let row = studio()
        var slider = released(at: 75, on: row, now: start)
        XCTAssertEqual(slider.chosenAt, start)
        slider.expire(now: start.addingTimeInterval(DisplayLevelSlider.holdLimit - 0.1))
        XCTAssertEqual(slider.shown(row), 75)
        slider.expire(now: start.addingTimeInterval(DisplayLevelSlider.holdLimit))
        XCTAssertNil(slider.held)
        XCTAssertNil(slider.chosenAt)
        XCTAssertEqual(slider.shown(row), 40)

        var key = DisplayLevelSlider()
        _ = key.step(up: true, row: row, now: start)
        XCTAssertEqual(key.chosenAt, start, "a step starts the limit too")
    }

    func testRustsRowDoesNotMoveAThumbThePersonHolds() {
        let row = builtIn()
        var slider = DisplayLevelSlider()
        slider.begin()
        _ = slider.move(to: 20, row: row)
        XCTAssertNil(slider.chosenAt, "no limit while the person holds the thumb")
        var failed = row
        failed.write = .failed
        slider.settle(failed, from: row)
        slider.release()
        slider.expire(now: Date().addingTimeInterval(60))
        XCTAssertEqual(slider.shown(failed), 20)
    }

    func testBlockedRowSendsNothing() {
        var row = builtIn()
        row.block = .covered
        row.stateText = "Covered by Muster"
        XCTAssertFalse(DisplayLevelSlider.adjustable(row))
        var slider = DisplayLevelSlider()
        XCTAssertNil(slider.move(to: 10, row: row))
        XCTAssertNil(slider.step(up: true, row: row))
        slider.begin()
        XCTAssertNil(slider.move(to: 10, row: row))
        XCTAssertNil(slider.end(row: row))

        var noLevel = studio()
        noLevel.hasLevel_p = false
        XCTAssertFalse(DisplayLevelSlider.adjustable(noLevel))
    }

    func testABlockThatArrivesDuringADragDropsTheCommit() {
        var row = builtIn()
        var slider = DisplayLevelSlider()
        slider.begin()
        _ = slider.move(to: 30, row: row)
        row.block = .locked
        XCTAssertNil(slider.end(row: row))
        XCTAssertNil(slider.held, "the thumb follows Rust again")
        XCTAssertEqual(slider.shown(row), 64)
    }

    func testSliderSendsSetLevel() {
        let recorder = Recorder()
        var slider = DisplayLevelSlider()
        if let commit = slider.move(to: 50, row: studio()) { recorder.actions.setLevel(commit) }
        XCTAssertEqual(recorder.sent, [level("monitors.studio", 50, commit: true)])
    }

    // MARK: Switches and buttons

    func testDdcSwitchSendsSetDdc() {
        let recorder = Recorder()
        recorder.actions.setDdc(studio(), enabled: false)
        XCTAssertEqual(recorder.sent, [.monitors(Muster_App_MonitorsIntent.with {
            $0.op = .setDdc(Muster_App_SetDdc.with { $0.key = "monitors.studio"; $0.enabled = false })
        })])
    }

    /// "Ask before dimming" writes musterd's stored setting; nothing here
    /// dims (a later monitors slice, ADR 0017).
    func testAskBeforeDimSendsItsIntent() {
        let recorder = Recorder()
        recorder.actions.setAskBeforeDim(false)
        recorder.actions.setAskBeforeDim(true)
        XCTAssertEqual(recorder.sent, [
            .monitors(Muster_App_MonitorsIntent.with { $0.op = .setAskBeforeDim(false) }),
            .monitors(Muster_App_MonitorsIntent.with { $0.op = .setAskBeforeDim(true) }),
        ])
    }

    func testDisconnectAsksFirstAndSendsOnlyOnConfirm() throws {
        let recorder = Recorder()
        let row = studio()
        recorder.actions.press(row.actions[1], row: row.key)
        XCTAssertTrue(recorder.sent.isEmpty)
        let confirmation = try XCTUnwrap(recorder.shown.first)
        XCTAssertEqual(confirmation.title, "Disconnect Studio Display?")
        XCTAssertTrue(confirmation.destructive)
        recorder.actions.confirm(confirmation)
        XCTAssertEqual(recorder.sent, [.menuAction(Muster_App_MenuAction.with {
            $0.rowKey = "monitors.studio"
            $0.actionID = "disconnect"
        })])
    }

    func testLastDisplayDisconnectIsDisabled() {
        let recorder = Recorder()
        let last = action("disconnect", "Disconnect…", role: .destructive, enabled: false)
        recorder.actions.press(last, row: "monitors.built-in")
        XCTAssertTrue(recorder.sent.isEmpty)
        XCTAssertTrue(recorder.shown.isEmpty)
    }

    func testReconnectAndForgetSendTheDisconnectedRowsKey() {
        let recorder = Recorder()
        let display = displays().disconnected[0]
        for button in display.actions { recorder.actions.press(button, row: display.key) }
        XCTAssertTrue(recorder.shown.isEmpty, "neither asks first")
        XCTAssertEqual(recorder.sent, [
            .menuAction(Muster_App_MenuAction.with { $0.rowKey = "monitors.disconnected.lg"; $0.actionID = "reconnect" }),
            .menuAction(Muster_App_MenuAction.with { $0.rowKey = "monitors.disconnected.lg"; $0.actionID = "forget" }),
        ])
    }

    // MARK: Layout

    /// The page lays out at Settings width with every section, taller than
    /// the loading view, and laying it out sends nothing.
    @MainActor
    func testPageLaysOut() {
        func height(_ monitors: Muster_App_MonitorsView) -> CGFloat {
            let recorder = Recorder()
            let page = VStack(alignment: .leading) { DisplaysSettings(monitors: monitors, actions: recorder.actions) }
                .frame(width: 560)
            let host = NSHostingView(rootView: page)
            host.frame = NSRect(origin: .zero, size: host.fittingSize)
            let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = host
            host.layoutSubtreeIfNeeded()
            defer { window.close() }
            XCTAssertTrue(recorder.sent.isEmpty, "laying out sends nothing")
            XCTAssertTrue(recorder.shown.isEmpty, "laying out asks nothing")
            XCTAssertEqual(host.fittingSize.width, 560, accuracy: 1)
            return host.fittingSize.height
        }
        let waiting = height(Muster_App_MonitorsView.with { $0.supported = true; $0.loading = true })
        let full = height(displays())
        XCTAssertGreaterThan(waiting, 0)
        XCTAssertGreaterThan(full, waiting)
    }
}
#endif
