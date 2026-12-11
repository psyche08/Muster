// The menu bar panel (ADR 0437 §7, §8): its frame, its sections and their
// order, keyboard and VoiceOver order, the intents its buttons send, the
// inline confirmation, and Pause Sharing and Quit's nonce and 2 s bound.
#if os(macOS)
import AppKit
import Combine
import SwiftUI
import XCTest
import MusterCore
@testable import MusterUI

final class PanelFrameTests: XCTestCase {
    private let visible = CGRect(x: 0, y: 0, width: 1512, height: 944)
    private let button = CGRect(x: 1200, y: 944, width: 24, height: 24)

    func testOpensFourPointsUnderTheButtonCentredOnIt() {
        let frame = PanelFrame.frame(contentHeight: 400, button: button, visible: visible)
        XCTAssertEqual(frame.width, 360)
        XCTAssertEqual(frame.height, 400)
        XCTAssertEqual(frame.maxY, button.minY - 4)
        XCTAssertEqual(frame.midX, button.midX, accuracy: 0.5)
    }

    func testResizeKeepsTheTopEdge() {
        let open = PanelFrame.frame(contentHeight: 400, button: button, visible: visible)
        let grown = PanelFrame.frame(contentHeight: 520, button: button, visible: visible, current: open)
        XCTAssertEqual(grown.maxY, open.maxY)
        XCTAssertEqual(grown.height, 520)
        let shrunk = PanelFrame.frame(contentHeight: 180, button: button, visible: visible, current: grown)
        XCTAssertEqual(shrunk.maxY, open.maxY)
        XCTAssertEqual(shrunk.height, 180)
    }

    func testSubPointDifferenceDoesNotResize() {
        let open = PanelFrame.frame(contentHeight: 400, button: button, visible: visible)
        XCTAssertEqual(PanelFrame.frame(contentHeight: 400.3, button: button, visible: visible, current: open), open)
    }

    func testClampsToTheVisibleFrameWithEightPointMargins() {
        let right = CGRect(x: 1500, y: 950, width: 24, height: 24)
        XCTAssertEqual(PanelFrame.frame(contentHeight: 300, button: right, visible: visible).maxX, visible.maxX - 8)
        let left = CGRect(x: 2, y: 950, width: 24, height: 24)
        XCTAssertEqual(PanelFrame.frame(contentHeight: 300, button: left, visible: visible).minX, 8)
    }

    func testHeightIsCappedAtTheSmallerOfTheScreenAndSevenTwenty() {
        XCTAssertEqual(PanelFrame.frame(contentHeight: 2000, button: button, visible: visible).height, 720)
        let small = CGRect(x: 0, y: 0, width: 1280, height: 600)
        XCTAssertEqual(PanelFrame.frame(contentHeight: 2000, button: CGRect(x: 600, y: 610, width: 24, height: 24),
                                        visible: small).height, 504)
    }
}

@MainActor
final class MenuPanelLayoutTests: XCTestCase {
    /// The Shared Macs slot sits between Sessions and Displays once S17-5
    /// draws it; until then the panel leaves it out, so no separator stands
    /// around an empty slot.
    func testSectionsKeepTheirFixedOrder() {
        let body = PanelLayout.body(menuBar: PanelFixtures.menuBar(), desk: PanelFixtures.desk(),
                                    monitors: PanelFixtures.monitors())
        let sharing: [PanelSectionID] = SharedMacsSection.drawsContent ? [.sharedMacs] : []
        XCTAssertEqual(body, .sections([.attention, .sessions] + sharing + [.displays, .devices]))
        XCTAssertFalse(SharedMacsSection.drawsContent, "the S17-4 slot draws nothing")
    }

    /// Sections show by presence and `supported`; Sessions and Devices
    /// always, with Rust's empty text.
    func testSectionsFollowPresence() {
        XCTAssertEqual(PanelLayout.body(menuBar: PanelFixtures.menuBar(attention: [], sessions: []), desk: nil, monitors: nil),
                       .sections([.sessions, .devices]))
        var unsupported = PanelFixtures.desk()
        unsupported.supported = false
        XCTAssertEqual(PanelLayout.body(menuBar: PanelFixtures.menuBar(attention: []), desk: unsupported,
                                        monitors: PanelFixtures.monitors()),
                       .sections([.sessions, .displays, .devices]))
    }

    func testBeforeTheCoreAndWhileTheServiceStartsTheBodyIsStarting() {
        XCTAssertEqual(PanelLayout.body(menuBar: nil, desk: nil, monitors: nil), .starting)
        XCTAssertEqual(PanelLayout.body(menuBar: PanelFixtures.menuBar(service: .serviceStarting), desk: nil, monitors: nil),
                       .starting)
    }

    /// NEEDS_SETUP and UNREACHABLE: Rust's service row replaces the body.
    func testServiceCardReplacesTheBody() {
        let card = Muster_App_MenuAttentionRow.with {
            $0.key = "menu.service"
            $0.kind = .attentionService
            $0.tone = .failed
            $0.title = "Can't reach Muster's service"
            $0.actions = [PanelFixtures.action("open_muster", "Open Muster", role: .primary, presentation: .raiseMainWindow)]
        }
        for service in [Muster_App_ServiceState.serviceNeedsSetup, .serviceUnreachable] {
            let menuBar = PanelFixtures.menuBar(attention: [card, PanelFixtures.invite], service: service)
            XCTAssertEqual(PanelLayout.body(menuBar: menuBar, desk: PanelFixtures.desk(), monitors: nil), .service(card))
        }
    }

    /// Tab, ↑ and ↓, and VoiceOver go top to bottom: Open, then each
    /// section's rows in Rust's order, each followed by its enabled buttons
    /// and its "…" menu, then Settings… and Quit.
    func testFocusOrderFollowsTheVisualOrder() {
        let menuBar = PanelFixtures.menuBar()
        let monitors = PanelFixtures.monitors()
        let body = PanelLayout.body(menuBar: menuBar, desk: PanelFixtures.desk(), monitors: monitors)
        let lg = "monitors.disconnected.uuid-lg"
        XCTAssertEqual(PanelLayout.focusOrder(body: body, menuBar: menuBar, desk: PanelFixtures.desk(), monitors: monitors), [
            .open,
            .attention("desk.invite.mac-c"), .action("desk.invite.mac-c", "allow"), .action("desk.invite.mac-c", "decline"),
            .attention("desk.permission.accessibility"), .action("desk.permission.accessibility", "request"),
            .action("desk.permission.accessibility", "open_muster_settings"),
            .attentionMore,
            .session("mac-b/codex/s2"), .session("mac-b/codex/s1"), .sessionsMore,
            .monitor("monitors.uuid-built-in"), .monitor("monitors.uuid-studio"), .moreActions("monitors.uuid-studio"),
            .disconnected(lg), .action(lg, "reconnect"), .action(lg, "forget"),
            .device("mac-a"), .device("mac-b"),
            .settings, .quit,
        ])
        XCTAssertEqual(PanelLayout.focusOrder(body: .starting, menuBar: nil, monitors: nil), [.open, .settings, .quit])
    }

    /// An open confirmation's Cancel and confirm buttons come right after
    /// the row that carries it, whether it opened from a row button or a
    /// "…" menu; disabled buttons and a collapsed group's rows are left out.
    func testFocusOrderReachesTheConfirmationAndSkipsWhatCannotTakeFocus() throws {
        let menuBar = PanelFixtures.menuBar(attention: [PanelFixtures.invite])
        var monitors = PanelFixtures.monitors()
        monitors.groups[0].rows[0].actions = [PanelFixtures.action("retry", "Try Again", role: .primary),
                                              PanelFixtures.action("disconnect", "Disconnect…", enabled: false)]
        let body = PanelLayout.body(menuBar: menuBar, desk: nil, monitors: monitors)
        let invite = PanelPending(rowKey: "desk.invite.mac-c", action: PanelFixtures.invite.actions[0])
        let withInvite = PanelLayout.focusOrder(body: body, menuBar: menuBar, monitors: monitors, pending: invite)
        XCTAssertEqual(Array(withInvite.prefix(6)), [
            .open, .attention("desk.invite.mac-c"), .action("desk.invite.mac-c", "allow"),
            .action("desk.invite.mac-c", "decline"), .confirmCancel, .confirmAction,
        ])
        let disconnect = PanelPending(rowKey: "monitors.uuid-studio", action: PanelFixtures.disconnect)
        let withDisconnect = PanelLayout.focusOrder(body: body, menuBar: menuBar, monitors: monitors, pending: disconnect)
        let studio = try XCTUnwrap(withDisconnect.firstIndex(of: .monitor("monitors.uuid-studio")))
        XCTAssertEqual(Array(withDisconnect[studio...].prefix(4)),
                       [.monitor("monitors.uuid-studio"), .moreActions("monitors.uuid-studio"), .confirmCancel, .confirmAction])
        // The built-in row: its PRIMARY Try Again inline, its disabled
        // Disconnect… behind "…" (the menu itself stays reachable).
        let builtIn = try XCTUnwrap(withDisconnect.firstIndex(of: .monitor("monitors.uuid-built-in")))
        XCTAssertEqual(Array(withDisconnect[builtIn...].prefix(3)), [
            .monitor("monitors.uuid-built-in"), .moreActions("monitors.uuid-built-in"),
            .action("monitors.uuid-built-in", "retry"),
        ])
        XCTAssertEqual(withDisconnect.filter { $0 == .confirmCancel }.count, 1)
        XCTAssertEqual(PanelLayout.carrier(of: "monitors.uuid-studio", in: withDisconnect), .monitor("monitors.uuid-studio"))
        XCTAssertNil(PanelLayout.carrier(of: "monitors.uuid-gone", in: withDisconnect))
        // A collapsed group's rows take no focus.
        monitors.groups[0].expanded = false
        let collapsed = PanelLayout.focusOrder(body: body, menuBar: menuBar, monitors: monitors)
        XCTAssertFalse(collapsed.contains { if case .monitor = $0 { true } else { false } })
        XCTAssertFalse(collapsed.contains(.moreActions("monitors.uuid-studio")))
        XCTAssertTrue(collapsed.contains(.disconnected("monitors.disconnected.uuid-lg")))
    }

    /// The first attention row when Rust asks; else the first session; else
    /// Open.
    func testInitialFocus() {
        let attention = PanelFixtures.menuBar()
        let order = PanelLayout.focusOrder(body: PanelLayout.body(menuBar: attention, desk: nil, monitors: nil),
                                           menuBar: attention, monitors: nil)
        XCTAssertEqual(PanelLayout.initialFocus(menuBar: attention, order: order), .action("desk.invite.mac-c", "allow"))
        // A first row without a PRIMARY action takes focus itself.
        let notice = Muster_App_MenuAttentionRow.with {
            $0.key = "desk.clipboard_notice"
            $0.kind = .attentionClipboardNotice
            $0.title = "The clipboard is now shared along with keyboard and mouse"
            $0.actions = [PanelFixtures.action("dismiss", "Dismiss")]
        }
        let noticeBar = PanelFixtures.menuBar(attention: [notice])
        let noticeOrder = PanelLayout.focusOrder(body: PanelLayout.body(menuBar: noticeBar, desk: nil, monitors: nil),
                                                 menuBar: noticeBar, monitors: nil)
        XCTAssertEqual(PanelLayout.initialFocus(menuBar: noticeBar, order: noticeOrder), .attention("desk.clipboard_notice"))
        let quiet = PanelFixtures.menuBar(attention: [], focus: .none)
        let quietOrder = PanelLayout.focusOrder(body: PanelLayout.body(menuBar: quiet, desk: nil, monitors: nil),
                                                menuBar: quiet, monitors: nil)
        XCTAssertEqual(PanelLayout.initialFocus(menuBar: quiet, order: quietOrder), .session("mac-b/codex/s2"))
        let empty = PanelFixtures.menuBar(attention: [], sessions: [], focus: .none)
        XCTAssertEqual(PanelLayout.initialFocus(menuBar: empty, order: [.open, .device("mac-a"), .settings, .quit]), .open)
    }

    func testArrowKeysMoveBetweenRowsAndStopAtTheEnds() {
        let order: [PanelFocusID] = [.open, .session("a"), .device("b"), .settings, .quit]
        XCTAssertEqual(PanelLayout.move(from: .session("a"), by: 1, in: order), .device("b"))
        XCTAssertEqual(PanelLayout.move(from: .session("a"), by: -1, in: order), .open)
        XCTAssertEqual(PanelLayout.move(from: .open, by: -1, in: order), .open)
        XCTAssertEqual(PanelLayout.move(from: .quit, by: 1, in: order), .quit)
        XCTAssertEqual(PanelLayout.move(from: nil, by: 1, in: order), .open)
        XCTAssertEqual(PanelLayout.move(from: nil, by: -1, in: order), .quit)
    }

    func testShortcuts() {
        func command(_ key: String, option: Bool = false, control: Bool = false, pause: Bool = true) -> PanelCommand? {
            PanelLayout.command(key: key, command: true, option: option, control: control, pauseAvailable: pause)
        }
        XCTAssertEqual(command("o"), .openMain)
        XCTAssertEqual(command(","), .settings)
        XCTAssertEqual(command("q"), .quit)
        XCTAssertEqual(command("q", option: true), .pauseAndQuit)
        XCTAssertEqual(command("Q", option: true, pause: false), .quit)
        XCTAssertNil(command("q", control: true))
        XCTAssertNil(command("x"))
        XCTAssertNil(PanelLayout.command(key: "q", command: false, option: false, control: false, pauseAvailable: true))
    }
}

@MainActor
final class MenuPanelModelTests: XCTestCase {
    func testAnActionWithoutConfirmIsSentWithItsRowKey() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        model.press(PanelFixtures.invite.actions[1], rowKey: PanelFixtures.invite.key)
        XCTAssertEqual(recorder.events, [.menuAction("desk.invite.mac-c", "decline")])
        XCTAssertNil(model.pending)
    }

    /// RAISE_MAIN_WINDOW closes the panel and raises the window after the
    /// action is sent; Swift never reads the id.
    func testRaiseMainWindowIsSentThenPresented() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        model.press(PanelFixtures.permission.actions[1], rowKey: PanelFixtures.permission.key)
        XCTAssertEqual(recorder.events, [.menuAction("desk.permission.accessibility", "open_muster_settings"), .close, .showMain])
        // The same id with no presentation is only sent.
        recorder.events = []
        var plain = PanelFixtures.permission.actions[1]
        plain.presentation = .none
        model.press(plain, rowKey: PanelFixtures.permission.key)
        XCTAssertEqual(recorder.events, [.menuAction("desk.permission.accessibility", "open_muster_settings")])
    }

    func testADisabledActionSendsNothing() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        model.press(PanelFixtures.action("disconnect", "Disconnect…", enabled: false), rowKey: "monitors.uuid-studio")
        XCTAssertEqual(recorder.events, [])
    }

    /// Allow… asks first: nothing is sent until Confirm; Cancel and Esc
    /// send nothing, and Esc cancels the confirmation before it closes the
    /// panel.
    func testInlineConfirmSendsOnlyWhenConfirmed() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        model.update(menuBar: PanelFixtures.menuBar(), desk: nil, monitors: nil)
        let allow = PanelFixtures.invite.actions[0]
        model.press(allow, rowKey: PanelFixtures.invite.key)
        XCTAssertEqual(model.pending, PanelPending(rowKey: "desk.invite.mac-c", action: allow))
        XCTAssertEqual(model.focusRequest?.target, .confirmCancel, "focus goes to Cancel")
        XCTAssertEqual(recorder.events, [])
        model.cancelPending()
        XCTAssertNil(model.pending)
        XCTAssertEqual(model.focusRequest?.target, .attention("desk.invite.mac-c"), "and back to the row")
        model.press(allow, rowKey: PanelFixtures.invite.key)
        XCTAssertTrue(model.escape())
        XCTAssertEqual(model.focusRequest?.target, .attention("desk.invite.mac-c"))
        XCTAssertFalse(model.escape(), "a second Esc closes the panel")
        XCTAssertEqual(recorder.events, [])
        model.press(allow, rowKey: PanelFixtures.invite.key)
        model.confirmPending()
        XCTAssertEqual(recorder.events, [.menuAction("desk.invite.mac-c", "allow")])
        XCTAssertNil(model.pending)
        XCTAssertEqual(model.focusRequest?.target, .attention("desk.invite.mac-c"))
    }

    /// The confirmation draws Rust's text; the confirm button keeps the
    /// action's role and asks nothing more. No "Don't ask again" is offered,
    /// even when a Confirm offers it: grants never do (ADR 0436), and S13
    /// adds it for Dim all.
    func testInlineConfirmTextIsRustsAndOffersNoDontAsk() {
        let allow = PanelFixtures.invite.actions[0]
        let text = InlineConfirmText(allow)
        XCTAssertEqual(text.title, "Share with Mac-C?")
        XCTAssertEqual(text.message, "Items a password manager marks as concealed are never shared")
        XCTAssertEqual(text.cancel, "Cancel")
        XCTAssertEqual(text.confirmAction.label, "Allow")
        XCTAssertEqual(text.confirmAction.role, .primary)
        XCTAssertFalse(text.confirmAction.hasConfirm)
        var bare = PanelFixtures.action("add", "Add…", confirm: PanelFixtures.confirm("Add Mac-B?", cancel: "", offerDontAsk: true))
        XCTAssertEqual(InlineConfirmText(bare).confirmAction.label, "Add…")
        XCTAssertEqual(InlineConfirmText(bare).cancel, "Cancel")
        let recorder = PanelRecorder()
        let model = recorder.model()
        bare.enabled = true
        model.press(bare, rowKey: "desk.candidate.mac-b")
        model.confirmPending()
        XCTAssertEqual(recorder.events, [.menuAction("desk.candidate.mac-b", "add")])
    }

    /// A confirmation stays open across pushes while Rust still offers its
    /// action, and closes when the row or the action goes.
    func testPendingFollowsRustsRows() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        model.update(menuBar: PanelFixtures.menuBar(), desk: nil, monitors: nil)
        model.press(PanelFixtures.invite.actions[0], rowKey: PanelFixtures.invite.key)
        model.update(menuBar: PanelFixtures.menuBar(focusID: 2), desk: nil, monitors: nil)
        XCTAssertNotNil(model.pending)
        model.update(menuBar: PanelFixtures.menuBar(attention: [PanelFixtures.permission]), desk: nil, monitors: nil)
        XCTAssertNil(model.pending)
    }

    /// The open confirmation draws the action as Rust sends it now, and
    /// closes when Rust disables it: Disconnect… of a display that became
    /// the last one is not left looking enabled.
    func testPendingFollowsRustsTextAndEnabled() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        model.update(menuBar: PanelFixtures.menuBar(), desk: nil, monitors: PanelFixtures.monitors())
        model.opened()
        model.press(PanelFixtures.disconnect, rowKey: "monitors.uuid-studio")
        var renamed = PanelFixtures.monitors()
        renamed.groups[0].rows[1].actions[0].confirm.title = "Disconnect Studio Display (2)?"
        model.update(menuBar: PanelFixtures.menuBar(), desk: nil, monitors: renamed)
        XCTAssertEqual(model.pending.map { InlineConfirmText($0.action).title }, "Disconnect Studio Display (2)?")
        var last = renamed
        last.groups[0].rows[1].actions[0].enabled = false
        last.groups[0].rows[1].actions[0].disabledReason = "Keep at least one display connected"
        model.update(menuBar: PanelFixtures.menuBar(), desk: nil, monitors: last)
        XCTAssertNil(model.pending)
        XCTAssertEqual(model.focusRequest?.target, .monitor("monitors.uuid-studio"))
        model.confirmPending()
        XCTAssertEqual(recorder.events, [], "nothing is sent for the disabled action")
    }

    func testRowsOpenTheMainWindow() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        model.openSession(PanelFixtures.working)
        XCTAssertEqual(recorder.events, [.menuAction("mac-b/codex/s1", "open"), .close, .showMain])
        recorder.events = []
        model.openDevice(PanelFixtures.devices[1])
        XCTAssertEqual(recorder.events, [.selectDevice("mac-b"), .close, .showMain])
        recorder.events = []
        model.update(menuBar: PanelFixtures.menuBar(), desk: nil, monitors: nil)
        model.openMain()
        model.openSettings()
        model.run(.openMain)
        model.run(.settings)
        XCTAssertEqual(recorder.events, [.close, .showMain, .close, .showSettings, .close, .showMain, .close, .showSettings])
    }

    /// "N more in Muster" opens Agents for every device before it raises
    /// the window; the header's Open only raises it.
    func testMoreRowsOpenAgentsForEveryDevice() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        model.openMore()
        XCTAssertEqual(recorder.events, [.openAgents("*"), .close, .showMain])
        recorder.events = []
        model.openMain()
        XCTAssertEqual(recorder.events, [.close, .showMain])
    }

    /// Before the core, Settings… is disabled and ⌘, does nothing, like the
    /// right-click menu's.
    func testSettingsWaitsForTheCore() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        XCTAssertFalse(model.settingsAvailable)
        model.run(.settings)
        model.openSettings()
        XCTAssertEqual(recorder.events, [])
        model.update(menuBar: PanelFixtures.menuBar(), desk: nil, monitors: nil)
        XCTAssertTrue(model.settingsAvailable)
        model.run(.settings)
        XCTAssertEqual(recorder.events, [.close, .showSettings])
    }

    /// Equal views are not republished, so a chat push redraws nothing.
    func testEqualViewsAreNotRepublished() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        var changes = 0
        let subscription = model.objectWillChange.sink { changes += 1 }
        defer { subscription.cancel() }
        model.update(menuBar: PanelFixtures.menuBar(), desk: PanelFixtures.desk(), monitors: PanelFixtures.monitors())
        let first = changes
        XCTAssertGreaterThan(first, 0)
        model.update(menuBar: PanelFixtures.menuBar(), desk: PanelFixtures.desk(), monitors: PanelFixtures.monitors())
        XCTAssertEqual(changes, first)
    }

    /// Rust's focus applies once per focus_id, and only while the panel is
    /// open; before the core, opening focuses Open.
    func testFocusAppliesOncePerID() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        model.opened()
        XCTAssertEqual(model.focusRequest?.target, .open)
        model.update(menuBar: PanelFixtures.menuBar(focusID: 3), desk: nil, monitors: nil)
        XCTAssertEqual(model.focusRequest?.target, .action("desk.invite.mac-c", "allow"))
        let serial = model.focusRequest?.serial
        model.update(menuBar: PanelFixtures.menuBar(attention: [PanelFixtures.permission], focusID: 3), desk: nil, monitors: nil)
        XCTAssertEqual(model.focusRequest?.serial, serial)
        model.closed()
        model.update(menuBar: PanelFixtures.menuBar(focusID: 4), desk: nil, monitors: nil)
        XCTAssertEqual(model.focusRequest?.serial, serial)
    }

    func testAnnouncementsArePostedOncePerID() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        var view = PanelFixtures.menuBar()
        view.announce = "Mac-A is using this Mac's keyboard and mouse"
        view.announceID = 7
        model.update(menuBar: view, desk: nil, monitors: nil)
        view.summary = "changed"
        model.update(menuBar: view, desk: nil, monitors: nil)
        XCTAssertEqual(recorder.events, [.announce("Mac-A is using this Mac's keyboard and mouse")])
    }
}

/// Pause Sharing and Quit: the nonce goes out, the app quits on its echo,
/// or after 2 s with a warning, and nothing else counts as the answer.
@MainActor
final class PauseAndQuitTests: XCTestCase {
    func testQuitWithoutOptionQuitsAtOnceAndPausesNothing() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        model.update(menuBar: PanelFixtures.menuBar(), desk: PanelFixtures.desk(), monitors: nil)
        XCTAssertEqual(model.quitTitle, "Quit Muster")
        model.quit()
        XCTAssertEqual(recorder.events, [.terminate])
    }

    func testOptionTurnsQuitIntoRustsLabelOnlyWhileOffered() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        model.update(menuBar: PanelFixtures.menuBar(), desk: PanelFixtures.desk(), monitors: nil)
        model.setOptionHeld(true)
        XCTAssertEqual(model.quitTitle, "Pause Sharing and Quit")
        model.update(menuBar: PanelFixtures.menuBar(pauseAndQuit: ""), desk: PanelFixtures.desk(), monitors: nil)
        XCTAssertEqual(model.quitTitle, "Quit Muster")
        model.quit()
        XCTAssertEqual(recorder.events, [.terminate], "with sharing off, ⌥ quits plainly")
    }

    func testTerminatesOnTheEchoOfItsOwnID() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        model.update(menuBar: PanelFixtures.menuBar(), desk: PanelFixtures.desk(), monitors: nil)
        model.setOptionHeld(true)
        model.quit()
        model.quit()
        XCTAssertEqual(recorder.events, [.desk(.pauseForQuit(42))], "one nonce, however often Quit is pressed")
        XCTAssertEqual(recorder.timers.map(\.0), [2])
        // Sharing off with no echo, or another id, is not the answer.
        var off = PanelFixtures.desk(pausedForQuit: 7)
        off.enabled = false
        model.update(menuBar: PanelFixtures.menuBar(), desk: off, monitors: nil)
        XCTAssertEqual(recorder.events, [.desk(.pauseForQuit(42))])
        model.update(menuBar: PanelFixtures.menuBar(), desk: PanelFixtures.desk(pausedForQuit: 42), monitors: nil)
        XCTAssertEqual(recorder.events, [.desk(.pauseForQuit(42)), .terminate])
        // The bound firing later does nothing more.
        recorder.fire()
        XCTAssertEqual(recorder.events, [.desk(.pauseForQuit(42)), .terminate])
    }

    func testTerminatesAfterTwoSecondsWithAWarning() {
        let recorder = PanelRecorder()
        let model = recorder.model()
        model.update(menuBar: PanelFixtures.menuBar(), desk: PanelFixtures.desk(), monitors: nil)
        model.run(.pauseAndQuit)
        XCTAssertEqual(recorder.events, [.desk(.pauseForQuit(42))])
        recorder.fire()
        XCTAssertEqual(recorder.events, [.desk(.pauseForQuit(42)), .warn, .terminate])
        model.update(menuBar: PanelFixtures.menuBar(), desk: PanelFixtures.desk(pausedForQuit: 42), monitors: nil)
        XCTAssertEqual(recorder.events.filter { $0 == .terminate }.count, 1)
    }

    /// The real bound: an unanswered pause quits after about 2 s.
    func testAppHostWaitsTwoSeconds() async throws {
        var sent: [UInt64] = []
        var terminated: Date?
        let base = PauseAndQuit.Host.app(send: { sent.append($0) })
        let quit = PauseAndQuit(host: PauseAndQuit.Host(send: base.send, terminate: { terminated = Date() },
                                                        warn: { _ in }, after: base.after, newID: base.newID))
        let start = Date()
        quit.start()
        XCTAssertEqual(sent.count, 1)
        XCTAssertNotEqual(sent.first, 0)
        for _ in 0..<60 where terminated == nil { try await Task.sleep(for: .milliseconds(50)) }
        let elapsed = try XCTUnwrap(terminated).timeIntervalSince(start)
        XCTAssertGreaterThanOrEqual(elapsed, 1.95)
        XCTAssertLessThan(elapsed, 2.8)
    }
}

final class MenuPanelSpeechTests: XCTestCase {
    /// A WORKING row says Rust's token count and the clock that
    /// TurnProgressLabel hides from VoiceOver; a NEEDS_* row says neither.
    func testWorkingRowSaysItsProgress() {
        let now = Date(timeIntervalSince1970: 1_800_000_252)
        XCTAssertEqual(PanelSpeech.session(PanelFixtures.working, now: now),
                       "Fix the login race, Codex · Mac-B, Working, 3.4k tokens, 4:12")
        let approval = PanelSpeech.session(PanelFixtures.approval, now: now)
        XCTAssertEqual(approval, "Migrate roster store, Codex · Mac-B, Waiting for approval")
        XCTAssertFalse(approval.contains("tokens"))
    }

    func testTurnProgressOverloadMatchesTheBlockReading() {
        let now = Date(timeIntervalSince1970: 1_800_000_072)
        let block = Muster_App_ChatBlock.with { $0.title = "Working"; $0.progress = PanelFixtures.working.progress }
        XCTAssertEqual(TurnProgress.title(block, now: now), "Working · 3.4k tokens · 1:12")
        XCTAssertEqual(TurnProgress.title("Working", progress: block.progress, now: now), TurnProgress.title(block, now: now))
        XCTAssertEqual(TurnProgress.title("Working", progress: .with { $0.tokensLabel = "" }, now: now), "Working")
    }

    func testHeadingsAndRowsSpeakRustsText() {
        XCTAssertEqual(PanelSpeech.heading("Sessions", scope: "All devices"), "Sessions, All devices")
        XCTAssertEqual(PanelSpeech.heading("Needs attention", scope: ""), "Needs attention")
        XCTAssertEqual(PanelSpeech.attention(PanelFixtures.permission),
                       "辅助功能未对 musterd 开启, 共享这台 Mac 的键盘和鼠标需要它。, 这台 Mac")
        XCTAssertEqual(PanelSpeech.device(PanelFixtures.devices[1]), "Mac-B, 离线")
    }

    /// A button's look depends only on its role, and every role's label
    /// keeps 4.5:1 on its fill.
    func testButtonStyleFollowsOnlyTheRole() {
        XCTAssertEqual(PanelActionStyle(.primary), .primary)
        XCTAssertEqual(PanelActionStyle(.secondary), .secondary)
        XCTAssertEqual(PanelActionStyle(.destructive), .destructive)
        XCTAssertEqual(MusterPrimaryButtonStyle.pair, MusterContrastPair(.onAccent, on: .accent))
        for role in Muster_App_ActionRole.allCases {
            XCTAssertTrue(MusterTokens.textPairs.contains(PanelActionStyle(role).pair), "\(role)")
        }
    }

    /// Return presses only an enabled PRIMARY action; a row without one
    /// (the clipboard notice's lone Dismiss) ignores it.
    func testReturnPressesOnlyThePrimaryAction() {
        XCTAssertEqual(PanelTone.returnAction(PanelFixtures.invite.actions)?.label, "Allow…")
        XCTAssertNil(PanelTone.returnAction([PanelFixtures.action("dismiss", "Dismiss")]))
        XCTAssertNil(PanelTone.returnAction([PanelFixtures.action("a", "A", role: .primary, enabled: false),
                                             PanelFixtures.action("b", "B")]))
    }

    /// The "…" menu: Rust's labels in order, a disabled action greyed with
    /// its reason, and an item pressing its own action.
    @MainActor
    func testActionMenuOffersRustsActions() {
        var pressed: [String] = []
        let actions = [PanelFixtures.disconnect, PanelFixtures.action("refresh", "Refresh", enabled: false)]
        let menu = PanelActionMenu.menu(actions) { pressed.append($0.id) }
        XCTAssertFalse(menu.autoenablesItems)
        XCTAssertEqual(menu.items.map(\.title), ["Disconnect…", "Refresh"])
        XCTAssertEqual(menu.items.map(\.isEnabled), [true, false])
        XCTAssertEqual(menu.items[1].toolTip, "Keep at least one display connected")
        XCTAssertNil(menu.items[0].toolTip)
        menu.performActionForItem(at: 0)
        XCTAssertEqual(pressed, ["disconnect"])
    }
}

/// The panel window itself, in a logged-in WindowServer session.
@MainActor
final class MenuPanelControllerTests: XCTestCase {
    private func anchor() -> (NSWindow, NSView) {
        let window = NSWindow(contentRect: NSRect(x: 600, y: 600, width: 40, height: 24), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let button = NSView(frame: NSRect(x: 8, y: 0, width: 24, height: 24))
        window.contentView?.addSubview(button)
        return (window, button)
    }

    func testOpensANonActivatingPanelUnderTheButtonAndReportsIt() throws {
        let recorder = PanelRecorder()
        var reports: [Bool] = []
        let controller = MenuPanelController(panelModel: recorder.model(), report: { reports.append($0) })
        controller.panelModel.update(menuBar: PanelFixtures.menuBar(), desk: PanelFixtures.desk(), monitors: PanelFixtures.monitors())
        let (host, button) = anchor()
        defer { controller.close(); host.close() }
        controller.show(relativeTo: button)
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        let window = controller.window
        XCTAssertTrue(window.styleMask.contains(.nonactivatingPanel))
        XCTAssertTrue(window.styleMask.contains(.borderless))
        XCTAssertTrue(window.canBecomeKey)
        XCTAssertEqual(window.level, .statusBar)
        XCTAssertFalse(window.hidesOnDeactivate)
        XCTAssertTrue(window.collectionBehavior.contains(.canJoinAllSpaces))
        XCTAssertEqual(reports, [true])
        let buttonRect = host.convertToScreen(button.convert(button.bounds, to: nil))
        XCTAssertEqual(window.frame.maxY, buttonRect.minY - 4, accuracy: 1)
        XCTAssertEqual(window.frame.width, 360)
        // The window follows the content's own height, under the cap.
        XCTAssertGreaterThan(controller.panelModel.contentHeight, 100)
        XCTAssertEqual(window.frame.height, min(controller.panelModel.contentHeight,
                                                PanelFrame.maxHeight(visible: (host.screen ?? NSScreen.main!).visibleFrame)),
                       accuracy: 1)
        controller.close()
        XCTAssertFalse(controller.isOpen)
        XCTAssertEqual(reports, [true, false])
    }

    /// Esc cancels an open confirmation first, then closes the panel; an
    /// action that raises the main window closes it too.
    func testEscapeAndRaiseMainWindowClose() {
        let recorder = PanelRecorder()
        var reports: [Bool] = []
        let controller = MenuPanelController(panelModel: recorder.model(), report: { reports.append($0) })
        let model = controller.panelModel
        model.update(menuBar: PanelFixtures.menuBar(), desk: nil, monitors: nil)
        let (host, button) = anchor()
        defer { controller.close(); host.close() }
        controller.show(relativeTo: button)
        model.press(PanelFixtures.invite.actions[0], rowKey: PanelFixtures.invite.key)
        controller.window.cancelOperation(nil)
        XCTAssertTrue(controller.isOpen)
        XCTAssertNil(model.pending)
        controller.window.cancelOperation(nil)
        XCTAssertFalse(controller.isOpen)
        controller.show(relativeTo: button)
        model.press(PanelFixtures.permission.actions[1], rowKey: PanelFixtures.permission.key)
        XCTAssertEqual(recorder.events.suffix(2), [.menuAction("desk.permission.accessibility", "open_muster_settings"), .showMain])
        XCTAssertFalse(controller.isOpen)
        XCTAssertEqual(reports, [true, false, true, false])
    }

    /// An open panel follows its content: three attention rows down to one
    /// shrinks it, and back up grows it, each within 1 pt of the content
    /// and with the top edge where it was (the Flowbar regression).
    func testOpenPanelShrinksAndGrowsToItsContentKeepingTheTopEdge() {
        let recorder = PanelRecorder()
        let controller = MenuPanelController(panelModel: recorder.model(), report: { _ in })
        let model = controller.panelModel
        let three = [PanelFixtures.invite, PanelFixtures.permission,
                     Muster_App_MenuAttentionRow.with {
                         $0.key = "monitors.failed.uuid-studio"
                         $0.kind = .attentionDisplayFailed
                         $0.tone = .failed
                         $0.title = "Studio Display didn't change"
                         $0.detail = "Brightness stayed at 40%."
                         $0.actions = [PanelFixtures.action("retry", "Try Again", role: .primary)]
                     }]
        model.update(menuBar: PanelFixtures.menuBar(attention: three), desk: nil, monitors: nil)
        let (host, button) = anchor()
        defer { controller.close(); host.close() }
        controller.show(relativeTo: button)
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        let window = controller.window
        let top = window.frame.maxY
        let tall = window.frame.height
        XCTAssertLessThan(model.contentHeight, PanelFrame.maxHeight(visible: (host.screen ?? NSScreen.main!).visibleFrame),
                          "the content fits under the cap")
        XCTAssertEqual(tall, model.contentHeight, accuracy: 1)

        model.update(menuBar: PanelFixtures.menuBar(attention: [PanelFixtures.invite]), desk: nil, monitors: nil)
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        XCTAssertLessThan(window.frame.height, tall - 20, "the panel shrank")
        XCTAssertEqual(window.frame.height, model.contentHeight, accuracy: 1)
        XCTAssertEqual(window.frame.maxY, top, accuracy: 0.5)

        model.update(menuBar: PanelFixtures.menuBar(attention: three), desk: nil, monitors: nil)
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        XCTAssertEqual(window.frame.height, tall, accuracy: 1, "and grew back")
        XCTAssertEqual(window.frame.height, model.contentHeight, accuracy: 1)
        XCTAssertEqual(window.frame.maxY, top, accuracy: 0.5)
    }

    /// Hiding the app closes the panel through the controller, so the
    /// monitors go and app-core hears MenuPanel{open: false}.
    func testHidingTheAppClosesThePanel() {
        let recorder = PanelRecorder()
        var reports: [Bool] = []
        let controller = MenuPanelController(panelModel: recorder.model(), report: { reports.append($0) })
        controller.panelModel.update(menuBar: PanelFixtures.menuBar(), desk: nil, monitors: nil)
        let (host, button) = anchor()
        defer { controller.close(); host.close() }
        XCTAssertFalse(controller.window.canHide)
        controller.show(relativeTo: button)
        NotificationCenter.default.post(name: NSApplication.willHideNotification, object: NSApp)
        XCTAssertFalse(controller.isOpen)
        XCTAssertFalse(controller.panelModel.isOpen)
        XCTAssertEqual(reports, [true, false])
    }

    /// ⌘O, ⌘, and ⌘Q reach the panel as key equivalents.
    func testKeyEquivalents() throws {
        let recorder = PanelRecorder()
        let controller = MenuPanelController(panelModel: recorder.model(), report: { _ in })
        controller.panelModel.update(menuBar: PanelFixtures.menuBar(), desk: PanelFixtures.desk(), monitors: nil)
        func key(_ characters: String, _ flags: NSEvent.ModifierFlags) throws -> NSEvent {
            try XCTUnwrap(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0,
                                           windowNumber: 0, context: nil, characters: characters,
                                           charactersIgnoringModifiers: characters, isARepeat: false, keyCode: 0))
        }
        XCTAssertTrue(controller.window.performKeyEquivalent(with: try key(",", .command)))
        XCTAssertTrue(controller.window.performKeyEquivalent(with: try key("q", [.command, .option])))
        // The controller's own close replaced the recorded one.
        XCTAssertEqual(recorder.events, [.showSettings, .desk(.pauseForQuit(42))])
    }
}
#endif
