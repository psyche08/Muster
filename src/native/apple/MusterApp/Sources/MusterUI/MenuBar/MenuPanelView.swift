// The menu bar panel's content (ADR 0437 §7, menu-bar-ui §3 and §6): a
// fixed header, one scroll view with the sections in their fixed order, and
// a fixed footer. Rust orders, caps and counts every list; the view draws
// them as they come and filters nothing.
#if os(macOS)
import AppKit
import MusterCore
import SwiftUI

public struct MenuPanelView: View {
    @ObservedObject var model: MenuPanelModel
    @FocusState private var focus: PanelFocusID?
    @State private var heights: [PanelPart: CGFloat] = [:]

    public init(model: MenuPanelModel) {
        self.model = model
    }

    public var body: some View {
        VStack(spacing: 0) {
            PanelHeader(summary: model.menuBar?.summary ?? "", focus: $focus)
                .measured(.header)
            PanelSeparator()
            ScrollViewReader { proxy in
                ScrollView(.vertical) {
                    PanelBodyView(content: model.body, focus: $focus)
                        .padding(.vertical, MusterSpace.l)
                        .measured(.body)
                }
                .scrollIndicators(.automatic)
                .id(model.openCount)
                .onChange(of: focus) { _, target in
                    if let target { proxy.scrollTo(target) }
                }
            }
            PanelSeparator()
            PanelFooter(focus: $focus)
                .measured(.footer)
        }
        .frame(width: PanelFrame.width)
        .frame(maxHeight: .infinity, alignment: .top)
        .background(MusterTokens.color(.panel))
        .clipShape(RoundedRectangle(cornerRadius: MusterRadius.l, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: MusterRadius.l, style: .continuous)
            .strokeBorder(MusterTokens.color(.separator)))
        .environmentObject(model)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Text(verbatim: "Muster"))
        .accessibilityIdentifier("panel")
        .onPreferenceChange(PanelHeightKey.self) { parts in
            heights.merge(parts) { $1 }
            model.setContentHeight(PanelPart.allCases.reduce(0) { $0 + (heights[$1] ?? 0) } + 2)
        }
        .onChange(of: model.focusRequest) { _, request in
            // A turn later, so a target the same change inserts (the inline
            // confirmation's Cancel) is in the hierarchy first.
            guard let request else { return }
            DispatchQueue.main.async { focus = request.target }
        }
        .onMoveCommand { direction in
            switch direction {
            case .up: focus = PanelLayout.move(from: focus, by: -1, in: model.focusOrder)
            case .down: focus = PanelLayout.move(from: focus, by: 1, in: model.focusOrder)
            default: break
            }
        }
    }
}

/// The parts whose heights add up to the panel's.
enum PanelPart: CaseIterable {
    case header, body, footer
}

private struct PanelHeightKey: PreferenceKey {
    static let defaultValue: [PanelPart: CGFloat] = [:]
    static func reduce(value: inout [PanelPart: CGFloat], nextValue: () -> [PanelPart: CGFloat]) {
        value.merge(nextValue()) { $1 }
    }
}

private extension View {
    /// Reports this view's natural height as one part of the panel's.
    func measured(_ part: PanelPart) -> some View {
        fixedSize(horizontal: false, vertical: true)
            .background(GeometryReader { geometry in
                Color.clear.preference(key: PanelHeightKey.self, value: [part: geometry.size.height])
            })
    }
}

// MARK: Header and footer

/// The mark, "Muster", Rust's summary and Open.
struct PanelHeader: View {
    let summary: String
    var focus: FocusState<PanelFocusID?>.Binding
    @EnvironmentObject private var model: MenuPanelModel

    var body: some View {
        HStack(spacing: MusterSpace.m) {
            MusterMark(size: MusterIcon.glyphBox)
            VStack(alignment: .leading, spacing: 0) {
                Text(verbatim: "Muster")
                    .chatFont(.sessionTitle)
                    .foregroundStyle(MusterTokens.color(.textPrimary))
                if !summary.isEmpty {
                    Text(summary)
                        .chatFont(.secondary)
                        .foregroundStyle(MusterTokens.color(.textSecondary))
                        .lineLimit(2)
                }
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: MusterSpace.m)
            Button { model.openMain() } label: { Text("Open").lineLimit(1).fixedSize() }
                .buttonStyle(.bordered).controlSize(.small)
                .foregroundStyle(MusterTokens.color(.textPrimary))
                .accessibilityLabel(Text("Open Muster"))
                .help(Text("Open Muster"))
                .focusable()
                .focused(focus, equals: .open)
                .id(PanelFocusID.open)
        }
        .padding(.horizontal, MusterSpace.l)
        .padding(.vertical, MusterSpace.m + MusterSpace.xxs)
        .accessibilityIdentifier("panel.header")
    }
}

/// Settings…, Quit Muster (Rust's Pause Sharing and Quit while ⌥ is held)
/// and Rust's caption while sharing outlives the app.
struct PanelFooter: View {
    var focus: FocusState<PanelFocusID?>.Binding
    @EnvironmentObject private var model: MenuPanelModel

    var body: some View {
        VStack(alignment: .trailing, spacing: MusterSpace.xs) {
            HStack(spacing: MusterSpace.m) {
                Button { model.openSettings() } label: {
                    Label { Text("Settings…") } icon: { Image(systemName: "gearshape") }
                        .lineLimit(1).fixedSize()
                }
                .buttonStyle(.borderless)
                .foregroundStyle(MusterTokens.color(.textPrimary))
                .disabled(!model.settingsAvailable)
                .focusable()
                .focused(focus, equals: .settings)
                .id(PanelFocusID.settings)
                Spacer(minLength: MusterSpace.m)
                Button { model.quit() } label: { Text(model.quitTitle).lineLimit(1).fixedSize() }
                    .buttonStyle(.bordered).controlSize(.small)
                    .foregroundStyle(MusterTokens.color(.textPrimary))
                    .focusable()
                    .focused(focus, equals: .quit)
                    .id(PanelFocusID.quit)
                    .accessibilityIdentifier("panel.quit")
            }
            if let menuBar = model.menuBar, menuBar.quitKeepsSharing, !menuBar.quitCaption.isEmpty {
                Text(menuBar.quitCaption)
                    .chatFont(.caption)
                    .foregroundStyle(MusterTokens.color(.textSecondary))
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.horizontal, MusterSpace.l)
        .padding(.vertical, MusterSpace.m + MusterSpace.xxs)
        .accessibilityIdentifier("panel.footer")
    }
}

// MARK: Body

struct PanelBodyView: View {
    let content: PanelBody
    var focus: FocusState<PanelFocusID?>.Binding
    @EnvironmentObject private var model: MenuPanelModel

    var body: some View {
        switch content {
        case .starting:
            StartingRow()
        case .service(let card):
            ServiceCard(row: card, focus: focus)
        case .sections(let sections):
            VStack(alignment: .leading, spacing: MusterSpace.l) {
                ForEach(Array(sections.enumerated()), id: \.element) { index, section in
                    if index > 0 { PanelSeparator() }
                    sectionView(section)
                }
            }
        }
    }

    @ViewBuilder private func sectionView(_ section: PanelSectionID) -> some View {
        if let menuBar = model.menuBar {
            switch section {
            case .attention:
                AttentionSection(menuBar: menuBar, focus: focus)
            case .sessions:
                SessionsSection(menuBar: menuBar, focus: focus)
            case .sharedMacs:
                if let desk = model.desk {
                    // The section draws its own heading, with this Mac's
                    // switch at its trailing edge.
                    SharedMacsSection(view: desk, focus: focus, send: SharedMacsSend(panel: model.send, focus: focus))
                        .padding(.horizontal, MusterSpace.l)
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("panel.section.\(PanelSectionID.sharedMacs.rawValue)")
                }
            case .displays:
                if let monitors = model.monitors {
                    MonitorsPanelSection(view: monitors, focus: focus, send: model.send)
                }
            case .devices:
                DevicesSection(menuBar: menuBar, focus: focus)
            }
        }
    }
}

/// While the core starts, or the service does.
struct StartingRow: View {
    var body: some View {
        HStack(spacing: MusterSpace.m) {
            ProgressView().controlSize(.small)
            Text("Starting Muster…")
                .chatFont(.control)
                .foregroundStyle(MusterTokens.color(.textSecondary))
            Spacer(minLength: 0)
        }
        .padding(.horizontal, MusterSpace.l)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("panel.starting")
    }
}

/// NEEDS_SETUP and UNREACHABLE: Rust's service row instead of the body.
struct ServiceCard: View {
    let row: Muster_App_MenuAttentionRow
    var focus: FocusState<PanelFocusID?>.Binding

    var body: some View {
        AttentionRowView(row: row, focus: focus)
            .padding(.horizontal, MusterSpace.l)
            .accessibilityIdentifier("panel.service")
    }
}

// MARK: Needs attention

struct AttentionSection: View {
    let menuBar: Muster_App_MenuBarView
    var focus: FocusState<PanelFocusID?>.Binding
    @EnvironmentObject private var model: MenuPanelModel

    var body: some View {
        PanelSection(title: String(localized: "Needs attention"), id: .attention) {
            ForEach(menuBar.attention, id: \.key) { row in
                AttentionRowView(row: row, focus: focus)
            }
            if menuBar.hasAttentionMore {
                MoreRow(more: menuBar.attentionMore, target: .attentionMore, focus: focus) { model.openMore() }
            }
        }
    }
}

/// Glyph, title, detail in its tone, scope label and Rust's buttons.
struct AttentionRowView: View {
    let row: Muster_App_MenuAttentionRow
    var focus: FocusState<PanelFocusID?>.Binding
    @EnvironmentObject private var model: MenuPanelModel

    var body: some View {
        HStack(alignment: .top, spacing: MusterSpace.m) {
            PanelGlyph(symbol: PanelGlyphs.attention(row.kind), role: MusterTokens.tone(row.tone).foreground)
            VStack(alignment: .leading, spacing: MusterSpace.xs) {
                VStack(alignment: .leading, spacing: MusterSpace.xxs) {
                    HStack(alignment: .firstTextBaseline, spacing: MusterSpace.m) {
                        Text(row.title)
                            .chatFont(.control)
                            .foregroundStyle(MusterTokens.color(.textPrimary))
                            .lineLimit(1).truncationMode(.tail)
                            .help(row.title)
                        Spacer(minLength: MusterSpace.xs)
                        if !row.scopeLabel.isEmpty {
                            Text(row.scopeLabel)
                                .chatFont(.badge)
                                .foregroundStyle(MusterTokens.color(.textTertiary))
                                .lineLimit(1)
                        }
                    }
                    if !row.detail.isEmpty {
                        Text(row.detail)
                            .chatFont(.caption)
                            .foregroundStyle(MusterTokens.color(PanelTone.detail(row.tone)))
                            .lineLimit(2)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(PanelSpeech.attention(row))
                PanelActionButtons(actions: row.actions, rowKey: row.key, focus: focus)
            }
        }
        .padding(.vertical, MusterSpace.xxs)
        .focusable()
        .focused(focus, equals: .attention(row.key))
        .id(PanelFocusID.attention(row.key))
        .onKeyPress(.return) {
            guard let action = PanelTone.returnAction(row.actions) else { return .ignored }
            model.press(action, rowKey: row.key)
            return .handled
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("panel.attention.\(row.key)")
    }
}

// MARK: Sessions

struct SessionsSection: View {
    let menuBar: Muster_App_MenuBarView
    var focus: FocusState<PanelFocusID?>.Binding
    @EnvironmentObject private var model: MenuPanelModel

    var body: some View {
        PanelSection(title: String(localized: "Sessions"), scope: String(localized: "All devices"), id: .sessions) {
            ForEach(menuBar.sessions, id: \.key) { row in
                MenuSessionRowView(row: row, focus: focus)
            }
            if menuBar.hasSessionsMore {
                MoreRow(more: menuBar.sessionsMore, target: .sessionsMore, focus: focus) { model.openMore() }
            }
            ForEach(menuBar.offlineHosts, id: \.deviceID) { notice in
                HStack(spacing: MusterSpace.m) {
                    PanelGlyph(symbol: "wifi.slash", role: .neutral)
                    Text(notice.text)
                        .chatFont(.caption)
                        .foregroundStyle(MusterTokens.color(.textSecondary))
                        .lineLimit(2)
                }
                .accessibilityElement(children: .combine)
            }
            if menuBar.sessions.isEmpty, !menuBar.sessionsEmpty.isEmpty {
                Text(menuBar.sessionsEmpty)
                    .chatFont(.caption)
                    .foregroundStyle(MusterTokens.color(.textTertiary))
            }
        }
    }
}

/// A session: the whole row opens it in the main window. A WORKING row
/// shows its tokens and clock, and says them (ADR 0411).
struct MenuSessionRowView: View {
    let row: Muster_App_MenuSessionRow
    var focus: FocusState<PanelFocusID?>.Binding
    @EnvironmentObject private var model: MenuPanelModel

    var body: some View {
        VStack(alignment: .leading, spacing: MusterSpace.xs) {
            HStack(alignment: .top, spacing: MusterSpace.xs) {
                Button { model.openSession(row) } label: { content }
                    .buttonStyle(.plain)
                    .focusable()
                    .focused(focus, equals: .session(row.key))
                    .onKeyPress(.return) { model.openSession(row); return .handled }
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(PanelSpeech.session(row, now: Date()))
                    .accessibilityAddTraits(.isButton)
                    .accessibilityIdentifier("panel.session.\(row.key)")
                if !row.actions.isEmpty {
                    PanelActionMenu(actions: row.actions, rowKey: row.key, rowTitle: row.title, focus: focus)
                }
            }
            InlineConfirmSlot(actions: row.actions, rowKey: row.key, focus: focus)
        }
        .id(PanelFocusID.session(row.key))
    }

    private var content: some View {
        HStack(alignment: .top, spacing: MusterSpace.m) {
            PanelGlyph(symbol: PanelGlyphs.session(row.kind).symbol, role: PanelGlyphs.session(row.kind).role)
            VStack(alignment: .leading, spacing: MusterSpace.xxs) {
                HStack(alignment: .firstTextBaseline, spacing: 0) {
                    Text(row.title)
                        .chatFont(.control)
                        .foregroundStyle(MusterTokens.color(.textPrimary))
                        .lineLimit(1).truncationMode(.tail)
                        .help(row.title)
                    Spacer(minLength: MusterSpace.xs)
                    if row.hasProgress {
                        TurnProgressLabel(progress: row.progress)
                            .chatFont(.caption)
                            .foregroundStyle(MusterTokens.color(.textSecondary))
                    }
                }
                let second = [row.originLabel, row.hint].filter { !$0.isEmpty }.joined(separator: TurnProgress.separator)
                if !second.isEmpty {
                    Text(second)
                        .chatFont(.caption)
                        .foregroundStyle(MusterTokens.color(.textSecondary))
                        .lineLimit(1).truncationMode(.tail)
                }
            }
        }
        .contentShape(Rectangle())
    }
}

/// Rust's actions behind "…", for rows whose own click does something
/// else. A focusable button in the panel's focus order after its row that
/// pops up an AppKit menu, so Return, Space and VoiceOver open it with Full
/// Keyboard Access on or off. VoiceOver reads "More actions" with the row's
/// title. An action that asks first opens its confirmation in the row.
struct PanelActionMenu: View {
    let actions: [Muster_App_PanelAction]
    let rowKey: String
    /// The row's title, VoiceOver's value for the button.
    let rowTitle: String
    var focus: FocusState<PanelFocusID?>.Binding
    @EnvironmentObject private var model: MenuPanelModel
    @State private var anchor = PanelMenuAnchor()

    var body: some View {
        Button(action: open) {
            Image(systemName: "ellipsis")
                .frame(width: MusterIcon.minHit, height: MusterIcon.minHit)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .background(PanelMenuAnchorView(anchor: anchor))
        .fixedSize()
        .foregroundStyle(MusterTokens.color(.textSecondary))
        .focusable()
        .focused(focus, equals: .moreActions(rowKey))
        .onKeyPress(keys: [.return, .space]) { _ in
            open()
            return .handled
        }
        .id(PanelFocusID.moreActions(rowKey))
        .help(Text("More actions"))
        .accessibilityLabel(Text("More actions"))
        .accessibilityValue(rowTitle)
        .accessibilityIdentifier("panel.more.\(rowKey)")
    }

    private func open() {
        let rowKey = rowKey
        let model = model
        anchor.popUp(Self.menu(actions) { model.press($0, rowKey: rowKey) })
    }

    /// The menu: Rust's labels in Rust's order, disabled ones with their
    /// reason as the tooltip.
    static func menu(_ actions: [Muster_App_PanelAction],
                     press: @escaping @MainActor (Muster_App_PanelAction) -> Void) -> NSMenu {
        let menu = NSMenu()
        menu.autoenablesItems = false
        for action in actions {
            let item = PanelMenuItem(title: action.label) { press(action) }
            item.isEnabled = action.enabled
            item.toolTip = action.enabled ? nil : action.disabledReason
            menu.addItem(item)
        }
        return menu
    }
}

/// A menu item that runs a closure.
final class PanelMenuItem: NSMenuItem {
    private let run: @MainActor () -> Void

    init(title: String, run: @escaping @MainActor () -> Void) {
        self.run = run
        super.init(title: title, action: #selector(fire), keyEquivalent: "")
        target = self
    }

    @available(*, unavailable)
    required init(coder: NSCoder) {
        fatalError("init(coder:) is not used")
    }

    @objc private func fire() {
        MainActor.assumeIsolated { run() }
    }
}

/// The AppKit view a "…" menu pops up under.
@MainActor
final class PanelMenuAnchor {
    weak var view: NSView?

    func popUp(_ menu: NSMenu) {
        guard let view else { return }
        let below = view.isFlipped ? view.bounds.maxY + 2 : view.bounds.minY - 2
        menu.popUp(positioning: nil, at: NSPoint(x: view.bounds.minX, y: below), in: view)
    }
}

struct PanelMenuAnchorView: NSViewRepresentable {
    let anchor: PanelMenuAnchor

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        anchor.view = view
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {
        anchor.view = view
    }
}

// MARK: Devices

struct DevicesSection: View {
    let menuBar: Muster_App_MenuBarView
    var focus: FocusState<PanelFocusID?>.Binding
    @EnvironmentObject private var model: MenuPanelModel

    var body: some View {
        PanelSection(title: String(localized: "Devices"), scope: String(localized: "All devices"), id: .devices) {
            ForEach(menuBar.devices, id: \.deviceID) { row in
                Button { model.openDevice(row) } label: {
                    HStack(spacing: MusterSpace.m) {
                        PanelGlyph(symbol: PanelGlyphs.device(row.kind), role: PanelGlyphs.presence(row.presence))
                        Text(row.name)
                            .chatFont(.control)
                            .foregroundStyle(MusterTokens.color(.textPrimary))
                            .lineLimit(1).truncationMode(.tail)
                        Spacer(minLength: MusterSpace.m)
                        Text(row.presenceText)
                            .chatFont(.caption)
                            .foregroundStyle(MusterTokens.color(.textSecondary))
                            .lineLimit(1)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .focusable()
                .focused(focus, equals: .device(row.deviceID))
                .onKeyPress(.return) { model.openDevice(row); return .handled }
                .id(PanelFocusID.device(row.deviceID))
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(PanelSpeech.device(row))
                .accessibilityAddTraits(.isButton)
            }
            if menuBar.hasDevicesMore {
                MoreRow(more: menuBar.devicesMore, target: .devicesMore, focus: focus) { model.openMore() }
            }
        }
    }
}

/// "2 more in Muster": opens Agents for every device in the main window.
struct MoreRow: View {
    let more: Muster_App_More
    let target: PanelFocusID
    var focus: FocusState<PanelFocusID?>.Binding
    let open: () -> Void

    var body: some View {
        Button(action: open) {
            HStack {
                Text(more.label)
                    .chatFont(.caption)
                    .foregroundStyle(MusterTokens.color(.textSecondary))
                Spacer(minLength: MusterSpace.m)
                Image(systemName: "chevron.right")
                    .font(.system(size: MusterIcon.inline - 2))
                    .foregroundStyle(MusterTokens.color(.textTertiary))
                    .accessibilityHidden(true)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focusable()
        .focused(focus, equals: target)
        .onKeyPress(.return) { open(); return .handled }
        .id(target)
    }
}

// MARK: Glyphs and tones

/// SF Symbols by Rust's enums; never by text.
enum PanelGlyphs {
    static func attention(_ kind: Muster_App_AttentionKind) -> String {
        switch kind {
        case .attentionDeskInvite: "arrow.left.arrow.right"
        case .attentionPermission: "lock.shield"
        case .attentionDeskInterrupted, .attentionService: "exclamationmark.triangle"
        case .attentionDeskEnded: "stop.circle"
        case .attentionDimResult: "sun.min"
        case .attentionDisplayFailed, .attentionReconnectFailed: "display.trianglebadge.exclamationmark"
        case .attentionRelayBlocked: "point.3.connected.trianglepath.dotted"
        case .attentionNeedsUpdate: "arrow.down.circle"
        case .attentionClipboardNotice: "doc.on.clipboard"
        case .attentionUnspecified, .UNRECOGNIZED: "exclamationmark.circle"
        }
    }

    /// A session's glyph: a question for NEEDS_*, a static ring for WORKING
    /// (ADR 0411: nothing spins).
    static func session(_ kind: Muster_App_MenuSessionKind) -> (symbol: String, role: MusterColorRole) {
        switch kind {
        case .menuSessionNeedsApproval, .menuSessionSubagentNeedsYou: ("questionmark.circle", .attention)
        case .menuSessionFailedUnseen: ("exclamationmark.circle", .danger)
        case .menuSessionWorking: ("circle.dashed", .progress)
        case .menuSessionUnspecified, .UNRECOGNIZED: ("circle", .neutral)
        }
    }

    static func device(_ kind: Muster_App_DeviceKindCode) -> String {
        switch kind {
        case .deviceKindMac: "laptopcomputer"
        case .deviceKindWindows: "pc"
        case .deviceKindLinux: "server.rack"
        case .deviceKindPhone: "iphone"
        case .deviceKindTablet: "ipad"
        case .deviceKindOther, .UNRECOGNIZED: "desktopcomputer"
        }
    }

    static func presence(_ presence: Muster_App_Presence) -> MusterColorRole {
        switch presence {
        case .online: .success
        case .reconnecting: .attention
        case .offline, .unknown, .UNRECOGNIZED: .neutral
        }
    }
}

enum PanelTone {
    /// A detail line: in its tone's colour when FAILED or ATTENTION,
    /// otherwise secondary text (menu-bar-ui §3.1).
    static func detail(_ tone: Muster_App_Tone) -> MusterColorRole {
        switch tone {
        case .failed, .attention: MusterTokens.tone(tone).foreground
        case .plain, .progress, .success, .UNRECOGNIZED: .textSecondary
        }
    }

    /// What Return on a row presses: its enabled PRIMARY action, and
    /// nothing on a row without one (a clipboard notice's Dismiss is not
    /// pressed by accident).
    static func returnAction(_ actions: [Muster_App_PanelAction]) -> Muster_App_PanelAction? {
        actions.first { $0.role == .primary && $0.enabled }
    }
}
#endif
