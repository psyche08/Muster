// Muster's one main window and Settings in it, raised from the menu bar,
// the app menu and any action whose presentation is RAISE_MAIN_WINDOW
// (archived ADR 0437 §2). Showing a window is OS lifecycle, not a Rust decision: Rust
// keeps the screen, and this only brings the window forward.
#if os(macOS)
import AppKit
import MusterCore
import SwiftUI

@MainActor
public final class WindowPresenter {
    /// The main window scene's id: `WindowGroup(id:)`.
    public static let mainWindowID = "main"

    /// What the presenter asks of AppKit; tests replace it.
    struct Host {
        var windows: @MainActor () -> [NSWindow]
        var unhide: @MainActor () -> Void
        var activate: @MainActor () -> Void

        static let app = Host(
            windows: { NSApp.windows },
            unhide: { if NSApp.isHidden { NSApp.unhide(nil) } },
            activate: { NSApp.activate() })
    }

    private weak var model: MusterModel?
    var host = Host.app
    /// SwiftUI's window opener, handed over by `WindowOpenerBridge`.
    var opener: ((String) -> Void)?

    public init(model: MusterModel) {
        self.model = model
    }

    /// Raises the main window, deminiaturizing it if needed; opens one only
    /// when there is none. Then activates the app.
    public func showMain() {
        host.unhide()
        let windows = host.windows()
        if let index = Self.mainWindow(among: windows.map(WindowFacts.init)) {
            let window = windows[index]
            if window.isMiniaturized { window.deminiaturize(nil) }
            window.makeKeyAndOrderFront(nil)
        } else if let opener {
            opener(Self.mainWindowID)
        } else {
            NSLog("muster: no main window to raise and no window opener yet")
        }
        host.activate()
    }

    /// Shows Settings in the main window. With a section it sends
    /// `Intent.open_settings`, the deep link Rust resolves (archived ADR 0436 §9);
    /// without one it keeps the page Settings last showed.
    public func showSettings(_ section: Muster_App_SettingsSection? = nil) {
        if let core = model?.core {
            if let section {
                core.openSettings(section)
            } else {
                core.navigate(to: .settings)
            }
        }
        showMain()
    }

    /// Sends a button's action as `Intent.menu_action` with the key of the
    /// message that carries it, then does what its presentation asks. The
    /// id goes back unread (archived ADR 0436 §2.5).
    public func perform(_ action: Muster_App_PanelAction, rowKey: String, dontAsk: Bool = false) {
        guard action.enabled, let core = model?.core else { return }
        core.menuAction(rowKey: rowKey, actionID: action.id, dontAsk: dontAsk)
        present(action.presentation)
    }

    /// What an action's presentation asks for once it was sent.
    public func present(_ presentation: Muster_App_Presentation) {
        switch presentation {
        case .raiseMainWindow: showMain()
        case .none, .UNRECOGNIZED: break
        }
    }

    /// `present(_:)` for the Settings pages' buttons
    /// (`EnvironmentValues.presentAction`). SwiftUI calls it from a button's
    /// action, on the main actor.
    public var presentAction: (Muster_App_Presentation) -> Void {
        { [weak self] presentation in
            MainActor.assumeIsolated { self?.present(presentation) }
        }
    }

    /// What `showMain` asks of a window.
    struct WindowFacts: Equatable {
        /// SwiftUI starts it with the scene's id.
        var identifier: String
        var isVisible: Bool
        var isMiniaturized: Bool
        /// A panel or a sheet, never the main window.
        var isAuxiliary: Bool

        init(identifier: String, isVisible: Bool = true, isMiniaturized: Bool = false, isAuxiliary: Bool = false) {
            self.identifier = identifier
            self.isVisible = isVisible
            self.isMiniaturized = isMiniaturized
            self.isAuxiliary = isAuxiliary
        }

        @MainActor
        init(_ window: NSWindow) {
            self.init(identifier: window.identifier?.rawValue ?? "", isVisible: window.isVisible,
                      isMiniaturized: window.isMiniaturized, isAuxiliary: window.isSheet || window is NSPanel)
        }
    }

    /// The index of the window `showMain` raises: the main scene's, shown
    /// or minimized, and never a panel or a sheet. A closed window is not
    /// one: SwiftUI opens a new one instead.
    static func mainWindow(among windows: [WindowFacts]) -> Int? {
        windows.firstIndex { window in
            window.identifier.hasPrefix(mainWindowID) && !window.isAuxiliary
                && (window.isVisible || window.isMiniaturized)
        }
    }
}

extension View {
    /// Hands the presenter to the main window's views, so a Settings button
    /// whose presentation is RAISE_MAIN_WINDOW raises the window as the
    /// panel's buttons do.
    public func windowPresenter(_ presenter: WindowPresenter) -> some View {
        environment(\.presentAction, presenter.presentAction)
    }
}

/// Removes File › New Window, so the app keeps one main window whose scene
/// phase reaches the core, and hands SwiftUI's window opener to the
/// presenter: commands exist while no window does.
public struct WindowOpenerBridge: Commands {
    @Environment(\.openWindow) private var openWindow
    private let presenter: WindowPresenter

    public init(presenter: WindowPresenter) {
        self.presenter = presenter
    }

    public var body: some Commands {
        let open = openWindow
        let _ = (presenter.opener = { open(id: $0) })
        CommandGroup(replacing: .newItem) {}
    }
}
#endif
