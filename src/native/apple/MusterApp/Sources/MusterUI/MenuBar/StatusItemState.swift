// What the status item shows and what its clicks do, decided from the
// model alone (archived ADR 0437 §6, menu-bar-ui §2.1 and §2.3). Before the core
// exists there is no ViewModel, so Swift picks one of three states; after,
// every field comes from Rust's MenuBarView.
#if os(macOS)
import Foundation
import MusterCore

public struct StatusItemState: Equatable {
    /// What a left click does.
    public enum Click: Equatable {
        /// The panel (S17-4).
        case panel
        /// The panel's minimal pre-core form (S17-4).
        case minimalPanel
        /// The main window, which hosts the gate and the retry view.
        case raiseMain
    }

    public var mode: Muster_App_MenuBarMode
    public var badge: Muster_App_MenuBarBadge
    /// Drawn dimmed (`appearsDisabled`).
    public var dimmed: Bool
    /// The tooltip and the accessibility label.
    public var label: String
    public var click: Click

    /// In the order the main window checks: the gate, then a failed start,
    /// then a core without its first menu bar view, then Rust's view.
    public static func resolve(started: Bool, gate: DesktopGate?, startError: String?,
                               menuBar: Muster_App_MenuBarView?) -> StatusItemState {
        if gate != nil {
            return StatusItemState(mode: .idle, badge: .problem, dimmed: true,
                                   label: String(localized: "Muster's service needs setup"), click: .raiseMain)
        }
        if startError != nil {
            return StatusItemState(mode: .idle, badge: .problem, dimmed: true,
                                   label: String(localized: "Muster could not start"), click: .raiseMain)
        }
        guard started, let menuBar else {
            return StatusItemState(mode: .idle, badge: .none, dimmed: true,
                                   label: String(localized: "Muster is starting"), click: .minimalPanel)
        }
        return StatusItemState(mode: menuBar.mode, badge: menuBar.badge,
                               dimmed: menuBar.service != .serviceReady,
                               label: menuBar.iconLabel.isEmpty ? "Muster" : menuBar.iconLabel,
                               click: .panel)
    }
}

/// One entry of the status item's right-click menu.
public struct StatusMenuItem: Equatable {
    public enum Kind: Equatable {
        case openMuster
        case settings
        /// A Rust action, sent with the key of the view that carries it.
        case action(Muster_App_PanelAction, rowKey: String)
        case quit
        case separator
    }

    public var kind: Kind
    public var title: String
    public var enabled: Bool
    /// Why a disabled entry is disabled, from Rust.
    public var toolTip: String?
    public var keyEquivalent: String

    init(_ kind: Kind, title: String = "", enabled: Bool = true, toolTip: String? = nil, keyEquivalent: String = "") {
        self.kind = kind
        self.title = title
        self.enabled = enabled
        self.toolTip = toolTip
        self.keyEquivalent = keyEquivalent
    }
}

/// The right-click menu (archived ADR 0437 §6): Open Muster, Settings…, Rust's Pause
/// or Resume Sharing while sharing is supported, and Quit Muster.
public enum StatusMenu {
    public static func items(started: Bool, desk: Muster_App_DeskView?) -> [StatusMenuItem] {
        var items = [
            StatusMenuItem(.openMuster, title: String(localized: "Open Muster")),
            StatusMenuItem(.settings, title: String(localized: "Settings…"), enabled: started, keyEquivalent: ","),
        ]
        // A menu item sends at once; an action that asks first is confirmed
        // inline in the panel (archived ADR 0437 §7), so it is left out here.
        if let desk, desk.supported, desk.hasSwitchAction, !desk.switchAction.hasConfirm {
            let action = desk.switchAction
            items.append(StatusMenuItem(.separator))
            items.append(StatusMenuItem(.action(action, rowKey: desk.key), title: action.label, enabled: action.enabled,
                                        toolTip: action.enabled || action.disabledReason.isEmpty ? nil : action.disabledReason))
        }
        items.append(StatusMenuItem(.separator))
        items.append(StatusMenuItem(.quit, title: String(localized: "Quit Muster"), keyEquivalent: "q"))
        return items
    }
}
#endif
