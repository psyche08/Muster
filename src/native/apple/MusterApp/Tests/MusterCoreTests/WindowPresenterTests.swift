// The main window is raised, never duplicated, and opened only when there is
// none; an action's presentation decides whether it is raised at all
// (archived ADR 0437 §2).
#if os(macOS)
import AppKit
import XCTest
import MusterCore
@testable import MusterUI

@MainActor
final class WindowPresenterTests: XCTestCase {
    private typealias Facts = WindowPresenter.WindowFacts

    func testRaisesTheMainSceneWindowShownOrMinimized() {
        XCTAssertEqual(WindowPresenter.mainWindow(among: [Facts(identifier: "main-AppWindow-1")]), 0)
        let minimized = Facts(identifier: "main-AppWindow-1", isVisible: false, isMiniaturized: true)
        XCTAssertEqual(WindowPresenter.mainWindow(among: [minimized]), 0)
    }

    /// A closed window, a panel, a sheet or another scene's window is never
    /// raised in the main window's place.
    func testSkipsWindowsThatAreNotTheMainWindow() {
        let candidates = [
            Facts(identifier: "main-AppWindow-1", isVisible: false),
            Facts(identifier: "main-AppWindow-2", isAuxiliary: true),
            Facts(identifier: "com_apple_SwiftUI_Settings_window"),
            Facts(identifier: ""),
        ]
        XCTAssertNil(WindowPresenter.mainWindow(among: candidates))
        XCTAssertEqual(WindowPresenter.mainWindow(among: candidates + [Facts(identifier: "main-AppWindow-3")]), 4)
    }

    /// A real window: SwiftUI names it after the scene id.
    func testFactsReadTheWindow() {
        let window = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: true)
        window.identifier = NSUserInterfaceItemIdentifier("main-AppWindow-1")
        XCTAssertEqual(Facts(window), Facts(identifier: "main-AppWindow-1", isVisible: false))
        let panel = NSPanel(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: true)
        XCTAssertTrue(Facts(panel).isAuxiliary)
    }

    private func makePresenter(windows: [NSWindow] = []) -> (WindowPresenter, () -> (opened: [String], activations: Int)) {
        let presenter = WindowPresenter(model: MusterModel(keys: SoftwareKeys()))
        var opened: [String] = []
        var activations = 0
        presenter.host = WindowPresenter.Host(windows: { windows }, unhide: {}, activate: { activations += 1 })
        presenter.opener = { opened.append($0) }
        return (presenter, { (opened, activations) })
    }

    /// With no window, the presenter opens the main scene once and
    /// activates the app.
    func testOpensTheMainWindowOnlyWhenThereIsNone() {
        let (presenter, record) = makePresenter()
        presenter.showMain()
        XCTAssertEqual(record().opened, ["main"])
        XCTAssertEqual(record().activations, 1)
    }

    /// Settings with no core yet still brings the window forward: it hosts
    /// the gate or the retry view.
    func testSettingsBeforeTheCoreStillShowsTheWindow() {
        let (presenter, record) = makePresenter()
        presenter.showSettings(.sharedMacs)
        XCTAssertEqual(record().opened, ["main"])
    }

    /// RAISE_MAIN_WINDOW raises; NONE leaves the windows alone. An action is
    /// never sent without a core.
    func testPresentationDecidesWhetherTheWindowRises() {
        let (presenter, record) = makePresenter()
        presenter.present(.none)
        XCTAssertEqual(record().activations, 0)
        presenter.present(.raiseMainWindow)
        XCTAssertEqual(record().activations, 1)
        var action = Muster_App_PanelAction()
        action.id = "manage"
        action.enabled = true
        action.presentation = .raiseMainWindow
        presenter.perform(action, rowKey: "desk")
        XCTAssertEqual(record().activations, 1, "no core: nothing sent, nothing raised")
    }

    /// The Settings pages get the same rule through the environment
    /// (`presentAction`): RAISE_MAIN_WINDOW raises, NONE does nothing.
    func testSettingsPresentActionIsThePresenters() {
        let (presenter, record) = makePresenter()
        let present = presenter.presentAction
        present(.none)
        XCTAssertEqual(record().activations, 0)
        present(.raiseMainWindow)
        XCTAssertEqual(record().opened, ["main"])
        XCTAssertEqual(record().activations, 1)
    }
}
#endif
