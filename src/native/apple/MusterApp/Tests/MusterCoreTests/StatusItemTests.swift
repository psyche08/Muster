// The status item's three pre-core states, Rust's mode, badge and label
// after, and its right-click menu (archived ADR 0437 §6).
#if os(macOS)
import AppKit
import Combine
import XCTest
import MusterCore
@testable import MusterUI

@MainActor
final class StatusItemTests: XCTestCase {
    private func menuBar(mode: Muster_App_MenuBarMode = .idle, badge: Muster_App_MenuBarBadge = .none,
                         service: Muster_App_ServiceState = .serviceReady, label: String = "Muster: all quiet") -> Muster_App_MenuBarView {
        var view = Muster_App_MenuBarView()
        view.supported = true
        view.mode = mode
        view.badge = badge
        view.service = service
        view.iconLabel = label
        return view
    }

    func testStartingIsADimmedPlainMarkThatOpensTheMinimalPanel() {
        let state = StatusItemState.resolve(started: false, gate: nil, startError: nil, menuBar: nil)
        XCTAssertEqual(state, StatusItemState(mode: .idle, badge: .none, dimmed: true,
                                              label: "Muster is starting", click: .minimalPanel))
        // A core whose first view has not arrived is still starting.
        XCTAssertEqual(StatusItemState.resolve(started: true, gate: nil, startError: nil, menuBar: nil), state)
    }

    /// The gate and a failed start each show a dimmed mark with the PROBLEM
    /// badge; a click opens the window that resolves them. The gate wins, as
    /// in the main window, since a failed Start stays on the gate.
    func testGateAndFailedStartRaiseTheMainWindow() {
        let gate = StatusItemState.resolve(started: false, gate: .start(needsAdmin: true, managed: true),
                                           startError: "fixture password cancelled", menuBar: nil)
        XCTAssertEqual(gate, StatusItemState(mode: .idle, badge: .problem, dimmed: true,
                                             label: "Muster's service needs setup", click: .raiseMain))
        let failed = StatusItemState.resolve(started: false, gate: nil, startError: "fixture service unavailable", menuBar: nil)
        XCTAssertEqual(failed, StatusItemState(mode: .idle, badge: .problem, dimmed: true,
                                               label: "Muster could not start", click: .raiseMain))
    }

    /// After the core, every field is Rust's; the mark dims while the
    /// service is not ready.
    func testMenuBarViewDrivesModeBadgeAndLabel() {
        let receiving = StatusItemState.resolve(started: true, gate: nil, startError: nil,
                                                menuBar: menuBar(mode: .receiving, badge: .needsYou, label: "Muster: Mac-B is using this Mac's keyboard and mouse"))
        XCTAssertEqual(receiving, StatusItemState(mode: .receiving, badge: .needsYou, dimmed: false,
                                                  label: "Muster: Mac-B is using this Mac's keyboard and mouse", click: .panel))
        for service in [Muster_App_ServiceState.serviceStarting, .serviceNeedsSetup, .serviceUnreachable] {
            let state = StatusItemState.resolve(started: true, gate: nil, startError: nil,
                                                menuBar: menuBar(badge: .problem, service: service))
            XCTAssertTrue(state.dimmed, "\(service)")
            XCTAssertEqual(state.badge, .problem)
        }
        XCTAssertEqual(StatusItemState.resolve(started: true, gate: nil, startError: nil, menuBar: menuBar(label: "")).label, "Muster")
    }

    func testDrawingAStateSetsTheGlyphTooltipAndLabel() {
        let button = NSButton(frame: NSRect(x: 0, y: 0, width: 22, height: 22))
        let state = StatusItemState(mode: .sending, badge: .working, dimmed: false, label: "Muster: Controlling Mac-B", click: .panel)
        StatusItemController.apply(state, to: button)
        XCTAssertTrue(button.image === StatusGlyphs.image(mode: .sending, badge: .working))
        XCTAssertEqual(button.toolTip, "Muster: Controlling Mac-B")
        XCTAssertEqual(button.accessibilityLabel(), "Muster: Controlling Mac-B")
    }

    /// The model's start drives the item: starting, then the gate.
    func testItemFollowsTheModelIntoTheGate() async throws {
        let model = MusterModel(keys: SoftwareKeys())
        var states: [StatusItemState] = []
        let subscription = StatusItemController.states(of: model).sink { states.append($0) }
        defer { subscription.cancel() }
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let config = MusterConfig.desktop(dir: dir, socket: dir.appendingPathComponent("missing.sock"))
        let desktop = DesktopLaunch(managed: true, check: { .start(needsAdmin: false, automatic: false) }, prepare: {})
        model.startOnce { model.start(config: config, desktop: desktop) }
        for _ in 0..<400 where model.gate == nil { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertEqual(states.first?.label, "Muster is starting")
        XCTAssertEqual(states.last?.label, "Muster's service needs setup")
        XCTAssertEqual(states.last?.click, .raiseMain)
        XCTAssertEqual(states.count, Set(states.map(\.label)).count, "no repeated state")
    }

    // MARK: The right-click menu

    func testMenuBeforeTheCoreOffersOpenAndQuit() {
        let items = StatusMenu.items(started: false, desk: nil)
        XCTAssertEqual(items.map(\.kind), [.openMuster, .settings, .separator, .quit])
        XCTAssertEqual(items.map(\.title), ["Open Muster", "Settings…", "", "Quit Muster"])
        XCTAssertFalse(items[1].enabled, "Settings needs the core")
        XCTAssertEqual(items[3].keyEquivalent, "q")
    }

    /// Pause or Resume Sharing is Rust's switch action, sent with the
    /// sharing view's key; Swift reads its label and state, never its id.
    func testMenuCarriesRustsSwitchActionWhileSharingIsSupported() {
        var desk = Muster_App_DeskView()
        desk.supported = true
        desk.key = "desk"
        var action = Muster_App_PanelAction()
        action.id = "pause_sharing"
        action.label = "Pause Sharing"
        action.enabled = true
        desk.switchAction = action
        let items = StatusMenu.items(started: true, desk: desk)
        XCTAssertEqual(items.map(\.kind), [.openMuster, .settings, .separator, .action(action, rowKey: "desk"), .separator, .quit])
        XCTAssertEqual(items[3].title, "Pause Sharing")
        XCTAssertTrue(items[1].enabled)
        XCTAssertNil(items[3].toolTip)

        action.label = "Resume Sharing"
        action.enabled = false
        action.disabledReason = "Off while Universal Control is connected in Flowbar"
        desk.switchAction = action
        let held = StatusMenu.items(started: true, desk: desk)[3]
        XCTAssertFalse(held.enabled)
        XCTAssertEqual(held.toolTip, "Off while Universal Control is connected in Flowbar")
    }

    func testMenuLeavesSharingOutWhenItIsNotSupportedOrHasNoAction() {
        var desk = Muster_App_DeskView()
        desk.supported = true
        desk.key = "desk"
        XCTAssertEqual(StatusMenu.items(started: true, desk: desk).count, 4, "no switch action while loading")
        desk.supported = false
        desk.switchAction = Muster_App_PanelAction()
        XCTAssertEqual(StatusMenu.items(started: true, desk: desk).count, 4)
    }

    /// A menu item sends at once, so an action that asks first stays in the
    /// panel, which confirms inline.
    func testMenuLeavesOutAnActionThatAsksFirst() {
        var desk = Muster_App_DeskView()
        desk.supported = true
        desk.key = "desk"
        var action = Muster_App_PanelAction()
        action.id = "pause_sharing"
        action.label = "Pause Sharing"
        action.enabled = true
        action.confirm = Muster_App_Confirm()
        desk.switchAction = action
        XCTAssertEqual(StatusMenu.items(started: true, desk: desk).map(\.kind), [.openMuster, .settings, .separator, .quit])
    }
}
#endif
