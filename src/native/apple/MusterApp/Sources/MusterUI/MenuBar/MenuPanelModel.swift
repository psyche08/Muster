// What the menu bar panel shows and does, apart from AppKit and SwiftUI
// (ADR 0437 §7, menu-bar-ui §3 and §11). The views observe this model, never
// MusterModel: it republishes `menu_bar`, `desk` and `monitors` only when
// they change, so a chat push does not redraw the panel. Every decision it
// makes is about presentation (which section, which row has focus, which
// inline confirmation is open); what the rows say and do is Rust's.
#if os(macOS)
import Combine
import CoreGraphics
import Foundation
import MusterCore

/// The panel's sections between the header and the footer, in the fixed
/// order of menu-bar-ui §3.1.
public enum PanelSectionID: String, CaseIterable, Sendable {
    case attention, sessions, sharedMacs, displays, devices
}

/// What fills the panel between the header and the footer.
public enum PanelBody: Equatable {
    /// Before the core's first MenuBarView, and while the service starts.
    case starting
    /// NEEDS_SETUP or UNREACHABLE: Rust's ATTENTION_SERVICE row replaces the
    /// body, so setup stays in the main window.
    case service(Muster_App_MenuAttentionRow)
    /// The sections to draw, in order.
    case sections([PanelSectionID])
}

/// A row or control the keyboard can reach, in visual order.
public enum PanelFocusID: Hashable, Sendable {
    case open
    case attention(String)
    case attentionMore
    case session(String)
    case sessionsMore
    /// A control of the Shared Macs section that is not one of Rust's
    /// buttons, by the key of what it draws: this Mac's switch (the
    /// DeskView's key), the mini map (the layout's) or a member row.
    case sharedMacs(String)
    /// A member's "Share with {mac}" switch, by the member's key: Rust
    /// swaps the action under it when it flips, and focus stays on it.
    case memberShare(String)
    case monitor(String)
    case disconnected(String)
    case device(String)
    case devicesMore
    /// One of Rust's buttons drawn in a row: the row's key and the action's
    /// id, both as Rust sent them.
    case action(String, String)
    /// A row's "…" menu, by the row's key.
    case moreActions(String)
    /// The open inline confirmation's Cancel and confirm buttons.
    case confirmCancel, confirmAction
    case settings
    case quit

    /// The key of the row this id stands for, on rows that carry actions.
    public var rowKey: String? {
        switch self {
        case .attention(let key), .session(let key), .sharedMacs(let key), .monitor(let key), .disconnected(let key):
            key
        default:
            nil
        }
    }
}

/// The panel's own keyboard shortcuts (menu-bar-ui §11.2).
public enum PanelCommand: Equatable, Sendable {
    case openMain, settings, quit, pauseAndQuit
}

public enum PanelLayout {
    /// The body for Rust's views: the minimal panel before the core, the
    /// service card while the service is not ready, else the sections that
    /// have something to draw. Rust orders, caps and counts every list;
    /// this only picks sections, by presence and `supported`.
    public static func body(menuBar: Muster_App_MenuBarView?, desk: Muster_App_DeskView?,
                            monitors: Muster_App_MonitorsView?) -> PanelBody {
        guard let menuBar else { return .starting }
        switch menuBar.service {
        case .serviceStarting:
            return .starting
        case .serviceNeedsSetup, .serviceUnreachable:
            if let card = menuBar.attention.first(where: { $0.kind == .attentionService }) {
                return .service(card)
            }
        case .serviceReady, .UNRECOGNIZED:
            break
        }
        var sections: [PanelSectionID] = []
        if !menuBar.attention.isEmpty { sections.append(.attention) }
        sections.append(.sessions)
        if desk?.supported == true { sections.append(.sharedMacs) }
        if monitors?.supported == true { sections.append(.displays) }
        sections.append(.devices)
        return .sections(sections)
    }

    /// Every focusable row and control, top to bottom: the order of Tab,
    /// of ↑ and ↓, and of VoiceOver. A row's enabled buttons and its "…"
    /// menu follow it, then the inline confirmation it carries; a collapsed
    /// group's rows are left out.
    public static func focusOrder(body: PanelBody, menuBar: Muster_App_MenuBarView?,
                                  desk: Muster_App_DeskView? = nil, monitors: Muster_App_MonitorsView?,
                                  pending: PanelPending? = nil) -> [PanelFocusID] {
        func buttons(_ actions: [Muster_App_PanelAction], of rowKey: String) -> [PanelFocusID] {
            actions.filter(\.enabled).map { .action(rowKey, $0.id) }
        }
        func confirm(_ rowKey: String) -> [PanelFocusID] {
            pending?.rowKey == rowKey ? [.confirmCancel, .confirmAction] : []
        }
        func attention(_ row: Muster_App_MenuAttentionRow) -> [PanelFocusID] {
            [.attention(row.key)] + buttons(row.actions, of: row.key) + confirm(row.key)
        }
        var order: [PanelFocusID] = [.open]
        switch body {
        case .starting:
            break
        case .service(let card):
            order += attention(card)
        case .sections(let sections):
            guard let menuBar else { break }
            for section in sections {
                switch section {
                case .attention:
                    order += menuBar.attention.flatMap(attention)
                    if menuBar.hasAttentionMore { order.append(.attentionMore) }
                case .sessions:
                    for row in menuBar.sessions {
                        order.append(.session(row.key))
                        if !row.actions.isEmpty { order.append(.moreActions(row.key)) }
                        order += confirm(row.key)
                    }
                    if menuBar.hasSessionsMore { order.append(.sessionsMore) }
                case .sharedMacs:
                    if let desk { order += SharedMacsSection.focusIDs(view: desk, pending: pending) }
                case .displays:
                    for group in monitors?.groups ?? [] where group.expanded {
                        for row in group.rows {
                            order.append(.monitor(row.key))
                            if row.actions.contains(where: { $0.role != .primary }) { order.append(.moreActions(row.key)) }
                            order += buttons(row.actions.filter { $0.role == .primary }, of: row.key) + confirm(row.key)
                        }
                    }
                    for row in monitors?.disconnected ?? [] {
                        order += [.disconnected(row.key)] + buttons(row.actions, of: row.key) + confirm(row.key)
                    }
                case .devices:
                    order += menuBar.devices.map { .device($0.deviceID) }
                    if menuBar.hasDevicesMore { order.append(.devicesMore) }
                }
            }
        }
        return order + [.settings, .quit]
    }

    /// Where focus lands when the panel opens: when Rust asks for the first
    /// attention row, its PRIMARY action (the row itself when it has none),
    /// otherwise the first session, otherwise the sharing switch, otherwise
    /// Open.
    public static func initialFocus(menuBar: Muster_App_MenuBarView?, order: [PanelFocusID]) -> PanelFocusID {
        if menuBar?.focus == .firstAttention,
           let first = order.first(where: { if case .attention = $0 { true } else { false } }) {
            if let key = first.rowKey, let row = menuBar?.attention.first(where: { $0.key == key }),
               let primary = PanelTone.returnAction(row.actions), order.contains(.action(key, primary.id)) {
                return .action(key, primary.id)
            }
            return first
        }
        if let session = order.first(where: { if case .session = $0 { true } else { false } }) {
            return session
        }
        if let sharing = order.first(where: { if case .sharedMacs = $0 { true } else { false } }) {
            return sharing
        }
        return .open
    }

    /// The row that carries `rowKey`, where focus goes back when its
    /// confirmation closes.
    public static func carrier(of rowKey: String, in order: [PanelFocusID]) -> PanelFocusID? {
        order.first { $0.rowKey == rowKey }
    }

    /// Where focus goes back when the confirmation of `action`, opened
    /// under `rowKey`, closes (ADR 0437 §7): a member's switch for the
    /// action the switch presses, the map for a tile's action, otherwise
    /// the row that carries the key, otherwise the button itself. Nil while
    /// none of them takes focus.
    public static func returnFocus(rowKey: String, action: Muster_App_PanelAction, desk: Muster_App_DeskView?,
                                   in order: [PanelFocusID]) -> PanelFocusID? {
        var targets: [PanelFocusID] = []
        if let desk {
            if desk.members.contains(where: { $0.key == rowKey && $0.hasShareAction && $0.shareAction.id == action.id }) {
                targets.append(.memberShare(rowKey))
            }
            if desk.hasLayout, desk.layout.tiles.contains(where: { $0.key == rowKey }) {
                targets.append(.sharedMacs(desk.layout.key))
            }
        }
        targets += [carrier(of: rowKey, in: order), .action(rowKey, action.id)].compactMap { $0 }
        return targets.first(where: order.contains)
    }

    /// The neighbour ↑ (`by: -1`) or ↓ (`by: 1`) moves to; it stops at the
    /// ends.
    public static func move(from current: PanelFocusID?, by step: Int, in order: [PanelFocusID]) -> PanelFocusID? {
        guard !order.isEmpty else { return nil }
        guard let current, let index = order.firstIndex(of: current) else {
            return step < 0 ? order.last : order.first
        }
        return order[max(0, min(order.count - 1, index + step))]
    }

    /// ⌘O, ⌘, and ⌘Q; ⌥⌘Q pauses sharing first while Rust offers it.
    public static func command(key: String, command: Bool, option: Bool, control: Bool,
                               pauseAvailable: Bool) -> PanelCommand? {
        guard command, !control else { return nil }
        switch key.lowercased() {
        case "o": return .openMain
        case ",": return .settings
        case "q": return option && pauseAvailable ? .pauseAndQuit : .quit
        default: return nil
        }
    }
}

/// What the panel asks of the app. The controller builds it over the core
/// and the window presenter; tests record it.
public struct PanelHost {
    /// Intent.menu_action{row_key, action_id}, both sent back unread.
    public var menuAction: @MainActor (_ rowKey: String, _ actionID: String) -> Void
    public var desk: @MainActor (Muster_App_DeskIntent.OneOf_Op) -> Void
    public var monitors: @MainActor (Muster_App_MonitorsIntent.OneOf_Op) -> Void
    public var selectDevice: @MainActor (String) -> Void
    /// Intent.open_agents{device_id}; the "N more" rows send "*".
    public var openAgents: @MainActor (_ deviceID: String) -> Void
    public var showMain: @MainActor () -> Void
    public var showSettings: @MainActor () -> Void
    /// Closes the panel; the controller sets it.
    public var close: @MainActor () -> Void
    /// A VoiceOver announcement.
    public var announce: @MainActor (String) -> Void
}

/// The inline confirmation that is open: the action asked first, with the
/// key of the message that carries it.
public struct PanelPending: Equatable {
    public var rowKey: String
    public var action: Muster_App_PanelAction
    /// Where focus goes back when it closes, chosen when it opened
    /// (`PanelLayout.returnFocus`), so a tile or a switch that Rust swaps
    /// meanwhile still gets focus back.
    public var returnFocus: PanelFocusID? = nil
}

/// A focus change the view applies once.
public struct PanelFocusRequest: Equatable {
    public var serial: UInt64
    public var target: PanelFocusID
}

/// What a section's views send: buttons through `press` (which confirms
/// inline first when Rust asks), values through the typed intents. The
/// Shared Macs and Displays sections take one.
public struct PanelSend {
    public var press: @MainActor (_ action: Muster_App_PanelAction, _ rowKey: String) -> Void
    public var desk: @MainActor (Muster_App_DeskIntent.OneOf_Op) -> Void
    public var monitors: @MainActor (Muster_App_MonitorsIntent.OneOf_Op) -> Void
}

@MainActor
public final class MenuPanelModel: ObservableObject {
    @Published public private(set) var menuBar: Muster_App_MenuBarView?
    @Published public private(set) var desk: Muster_App_DeskView?
    @Published public private(set) var monitors: Muster_App_MonitorsView?
    /// ⌥ is held while the panel is open: Quit becomes Pause Sharing and
    /// Quit while Rust offers it.
    @Published public private(set) var optionHeld = false
    @Published public private(set) var pending: PanelPending?
    @Published public private(set) var focusRequest: PanelFocusRequest?
    /// Grows with each open, so the scroll position starts at the top.
    @Published public private(set) var openCount = 0
    /// The content's own height, header and footer included.
    @Published public private(set) var contentHeight: CGFloat = 0
    /// The panel is open.
    public private(set) var isOpen = false

    var host: PanelHost
    public let pauseAndQuit: PauseAndQuit
    private var appliedFocusID: UInt64?
    private var appliedAnnounceID: UInt64?
    private var focusSerial: UInt64 = 0

    init(host: PanelHost, quit: PauseAndQuit.Host? = nil) {
        self.host = host
        let desk = host.desk
        pauseAndQuit = PauseAndQuit(host: quit ?? .app(send: { desk(.pauseForQuit($0)) }))
    }

    // MARK: State in

    /// Rust's views as the model changes; nil before the core's first one.
    /// Equal values are not republished.
    public func update(menuBar: Muster_App_MenuBarView?, desk: Muster_App_DeskView?, monitors: Muster_App_MonitorsView?) {
        if self.menuBar != menuBar { self.menuBar = menuBar }
        if self.desk != desk { self.desk = desk }
        if self.monitors != monitors { self.monitors = monitors }
        if let desk { pauseAndQuit.observe(pausedForQuit: desk.pausedForQuit) }
        if let pending { follow(pending) }
        if let menuBar {
            applyFocus(menuBar)
            if menuBar.announceID != 0, menuBar.announceID != appliedAnnounceID {
                appliedAnnounceID = menuBar.announceID
                if !menuBar.announce.isEmpty { host.announce(menuBar.announce) }
            }
        }
    }

    public var body: PanelBody { PanelLayout.body(menuBar: menuBar, desk: desk, monitors: monitors) }

    public var focusOrder: [PanelFocusID] {
        PanelLayout.focusOrder(body: body, menuBar: menuBar, desk: desk, monitors: monitors, pending: pending)
    }

    /// Settings… and ⌘, work once the core exists, like the right-click
    /// menu's Settings….
    public var settingsAvailable: Bool { menuBar != nil }

    /// The Option variant of Quit, or nil while Rust offers none.
    public var pauseAndQuitLabel: String? {
        guard let label = menuBar?.pauseAndQuitLabel, !label.isEmpty else { return nil }
        return label
    }

    /// What the footer's Quit button says now.
    public var quitTitle: String {
        if optionHeld, let label = pauseAndQuitLabel { return label }
        return String(localized: "Quit Muster")
    }

    func setOptionHeld(_ held: Bool) {
        if optionHeld != held { optionHeld = held }
    }

    func setContentHeight(_ height: CGFloat) {
        if abs(contentHeight - height) >= 0.5 { contentHeight = height }
    }

    // MARK: Open and close

    func opened() {
        isOpen = true
        openCount += 1
        pending = nil
        // Before the core there is no focus_id to wait for.
        if menuBar == nil { request(.open) }
    }

    func closed() {
        isOpen = false
        pending = nil
        setOptionHeld(false)
    }

    /// Rust's `focus` once per `focus_id`, while the panel is open.
    private func applyFocus(_ menuBar: Muster_App_MenuBarView) {
        guard isOpen, menuBar.focusID != appliedFocusID else { return }
        appliedFocusID = menuBar.focusID
        request(PanelLayout.initialFocus(menuBar: menuBar, order: focusOrder))
    }

    private func request(_ target: PanelFocusID) {
        focusSerial += 1
        focusRequest = PanelFocusRequest(serial: focusSerial, target: target)
    }

    // MARK: Actions out

    /// What the sections' views send.
    public var send: PanelSend {
        PanelSend(press: { [weak self] in self?.press($0, rowKey: $1) },
                  desk: { [weak self] in self?.host.desk($0) },
                  monitors: { [weak self] in self?.host.monitors($0) })
    }

    /// A button: an action that asks first opens its inline confirmation,
    /// with focus on its Cancel; any other is sent at once. A disabled
    /// action does nothing.
    public func press(_ action: Muster_App_PanelAction, rowKey: String) {
        guard action.enabled else { return }
        if action.hasConfirm {
            let back = PanelLayout.returnFocus(rowKey: rowKey, action: action, desk: desk, in: focusOrder)
            pending = PanelPending(rowKey: rowKey, action: action, returnFocus: back)
            request(.confirmCancel)
        } else {
            perform(action, rowKey: rowKey)
        }
    }

    /// The open confirmation's confirm button.
    public func confirmPending() {
        guard let pending else { return }
        dismissPending()
        perform(pending.action, rowKey: pending.rowKey)
    }

    public func cancelPending() {
        dismissPending()
    }

    /// Esc: cancels an open confirmation first. Returns whether it did, so
    /// the window closes only when nothing else used the key.
    public func escape() -> Bool {
        guard pending != nil else { return false }
        dismissPending()
        return true
    }

    /// Closes the confirmation and puts focus back where it opened from:
    /// the control chosen when it opened while that is still drawn,
    /// otherwise what carries its key now.
    private func dismissPending() {
        guard let pending else { return }
        let order = focusOrder
        let target = pending.returnFocus.flatMap { order.contains($0) ? $0 : nil }
            ?? PanelLayout.returnFocus(rowKey: pending.rowKey, action: pending.action, desk: desk, in: order)
        self.pending = nil
        if let target { request(target) }
    }

    /// Sends the action as Intent.menu_action with its carrier's key, then
    /// does what its presentation asks. "Don't ask again" is never offered
    /// here: S13's Dim all adds it, and grants never ask it (ADR 0436).
    private func perform(_ action: Muster_App_PanelAction, rowKey: String) {
        host.menuAction(rowKey, action.id)
        switch action.presentation {
        case .raiseMainWindow:
            host.close()
            host.showMain()
        case .none, .UNRECOGNIZED:
            break
        }
    }

    /// A session row: Rust opens the session for MenuAction{key, "open"}
    /// (the literal `app.proto` documents), then the window shows it.
    public func openSession(_ row: Muster_App_MenuSessionRow) {
        host.menuAction(row.key, "open")
        host.close()
        host.showMain()
    }

    public func openDevice(_ row: Muster_App_MenuDeviceRow) {
        host.selectDevice(row.deviceID)
        host.close()
        host.showMain()
    }

    /// The header's Open: raises the window on whatever it shows.
    public func openMain() {
        host.close()
        host.showMain()
    }

    /// An "N more in Muster" row: Agents for every device, then the window
    /// (menu-bar-ui §4.1).
    public func openMore() {
        host.openAgents("*")
        host.close()
        host.showMain()
    }

    public func openSettings() {
        guard settingsAvailable else { return }
        host.close()
        host.showSettings()
    }

    /// The footer's Quit: with ⌥ held and Rust's label present, pauses
    /// sharing first.
    public func quit() {
        if optionHeld, pauseAndQuitLabel != nil {
            pauseAndQuit.start()
        } else {
            pauseAndQuit.quitNow()
        }
    }

    public func run(_ command: PanelCommand) {
        switch command {
        case .openMain: openMain()
        case .settings: openSettings()
        case .quit: pauseAndQuit.quitNow()
        case .pauseAndQuit: pauseAndQuit.start()
        }
    }

    /// Keeps the open confirmation in step with Rust: its text follows the
    /// action as Rust sends it now, and it closes when the row, the action,
    /// its Confirm or its `enabled` goes.
    private func follow(_ pending: PanelPending) {
        let current = actions(for: pending.rowKey).first { $0.id == pending.action.id }
        guard let current, current.hasConfirm, current.enabled else {
            dismissPending()
            return
        }
        if current != pending.action { self.pending?.action = current }
    }

    /// The actions a row key carries now, wherever the panel draws them.
    func actions(for rowKey: String) -> [Muster_App_PanelAction] {
        var found: [Muster_App_PanelAction] = []
        if let menuBar {
            for row in menuBar.attention where row.key == rowKey { found += row.actions }
            for row in menuBar.sessions where row.key == rowKey { found += row.actions }
        }
        if let monitors {
            for group in monitors.groups {
                for row in group.rows where row.key == rowKey { found += row.actions }
            }
            for row in monitors.disconnected where row.key == rowKey { found += row.actions }
        }
        if let desk {
            found += DeskActions.all(in: desk, rowKey: rowKey)
        }
        return found
    }
}

/// Every PanelAction a DeskView carries under one row key, so a confirmation
/// in the Shared Macs section survives pushes while its action does.
enum DeskActions {
    static func all(in desk: Muster_App_DeskView, rowKey: String) -> [Muster_App_PanelAction] {
        var found: [Muster_App_PanelAction] = []
        if desk.key == rowKey {
            for (has, action) in [(desk.hasStatusFix, desk.statusFix), (desk.hasSwitchAction, desk.switchAction),
                                  (desk.hasTakeBack, desk.takeBack), (desk.hasResume, desk.resume),
                                  (desk.hasEmptyAction, desk.emptyAction), (desk.hasManage, desk.manage)] where has {
                found.append(action)
            }
        }
        for member in desk.members where member.key == rowKey {
            found += member.actions + member.menuActions
            if member.hasShareAction { found.append(member.shareAction) }
        }
        for candidate in desk.candidates where candidate.key == rowKey && candidate.hasAdd { found.append(candidate.add) }
        for permission in desk.permissions where permission.key == rowKey { found += permission.fixes }
        if desk.hasLayout {
            if desk.layout.key == rowKey, desk.layout.hasArrange { found.append(desk.layout.arrange) }
            for tile in desk.layout.tiles where tile.key == rowKey { found += tile.actions }
        }
        return found
    }
}

#endif
