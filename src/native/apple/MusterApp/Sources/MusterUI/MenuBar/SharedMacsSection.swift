// The menu bar panel's Shared Macs section (ADR 0437 §7, menu-bar-ui §3.1,
// §4.2-§4.4, §4.10 and §11.1), drawn from Rust's DeskView alone: the header
// with this Mac's switch at its trailing edge, the status and Fix… line,
// Take Back and Resume, the permission rows, the mini map and the members.
// Rust orders, caps and words everything; Swift branches only on enums,
// presence and `enabled`, and never reads an action's id. A member row's
// switch presses Rust's `share_action`: turning a share on opens Rust's
// Confirm inline, turning it off is sent at once, and right-click offers
// "Stop Sharing with {mac}…" (ADR 0436 §2.7, §5). The panel draws the section
// between Sessions and Displays while `desk.supported` holds, with
// `SharedMacsSend(panel:focus:)`; its buttons are the panel's own
// `PanelActionButton`s, and `focusIDs` puts its controls in the panel's
// focus order.
#if os(macOS)
import MusterCore
import SwiftUI

struct SharedMacsSection: View {
    let view: Muster_App_DeskView
    /// The panel's focus; nil where no panel hosts the section (tests).
    var focus: FocusState<PanelFocusID?>.Binding?
    let send: SharedMacsSend

    // MARK: Structure

    /// One piece of the section, in the order it is drawn and read.
    enum Element: Equatable {
        /// "Shared Macs", scoped to this Mac, with "Share with other Macs"
        /// (`enabled`, `switch_label`) at its trailing edge.
        case header
        case caption(String)
        case concealedNote(String)
        /// The status line in its tone, with `status_fix` (Fix…) beside it.
        case status(String, Muster_App_Tone, fix: Muster_App_PanelAction?)
        case detail(String)
        case releaseHint(String)
        /// Take Back and Resume.
        case buttons([Muster_App_PanelAction])
        case empty(String, action: Muster_App_PanelAction?)
        case notice(String, Muster_App_Tone)
        case permission(Muster_App_PermissionRow)
        case map(Muster_App_DeskLayoutView)
        case member(Muster_App_DeskMemberRow)
        /// `members_more`, which opens Settings › Shared Macs through `manage`.
        case more(Muster_App_More, manage: Muster_App_PanelAction?)

        var id: String {
            switch self {
            case .header: "header"
            case .caption: "caption"
            case .concealedNote: "note"
            case .status: "status"
            case .detail: "detail"
            case .releaseHint: "release"
            case .buttons: "buttons"
            case .empty: "empty"
            case .notice: "notice"
            case .permission(let row): "permission/\(row.key)"
            case .map: "map"
            case .member(let row): "member/\(row.key)"
            case .more: "more"
            }
        }
    }

    /// The section's elements in order. While musterd has not answered,
    /// only the header and the notes (ADR 0436 §2.4).
    static func elements(_ view: Muster_App_DeskView) -> [Element] {
        var out: [Element] = [.header]
        if !view.switchCaption.isEmpty { out.append(.caption(view.switchCaption)) }
        if !view.concealedNote.isEmpty { out.append(.concealedNote(view.concealedNote)) }
        if view.loading { return out }
        if !view.status.isEmpty || view.hasStatusFix {
            out.append(.status(view.status, view.tone, fix: view.hasStatusFix ? view.statusFix : nil))
        }
        if !view.detail.isEmpty { out.append(.detail(view.detail)) }
        if !view.releaseHint.isEmpty { out.append(.releaseHint(view.releaseHint)) }
        let buttons = [view.hasTakeBack ? view.takeBack : nil, view.hasResume ? view.resume : nil].compactMap { $0 }
        if !buttons.isEmpty { out.append(.buttons(buttons)) }
        if !view.emptyText.isEmpty || view.hasEmptyAction {
            out.append(.empty(view.emptyText, action: view.hasEmptyAction ? view.emptyAction : nil))
        }
        if !view.notice.isEmpty { out.append(.notice(view.notice, view.noticeTone)) }
        out += view.permissions.map(Element.permission)
        if view.hasLayout, !view.layout.tiles.isEmpty { out.append(.map(view.layout)) }
        out += view.members.prefix(Int(view.panelMembers)).map(Element.member)
        if view.hasMembersMore, view.membersMore.count > 0 {
            out.append(.more(view.membersMore, manage: view.hasManage ? view.manage : nil))
        }
        return out
    }

    /// Where the panel's inline confirmation can open under an element: the
    /// row key and the actions the element offers under it. The map offers
    /// Arrange… and each tile's menu, so a tile's Stop Sharing asks under
    /// the map.
    static func confirmationSlots(_ element: Element, in view: Muster_App_DeskView) -> [SharedMacsConfirmationSlot] {
        let slots: [SharedMacsConfirmationSlot]
        switch element {
        case .header:
            slots = [.init(rowKey: view.key, actions: view.hasSwitchAction ? [view.switchAction] : [])]
        case .status(_, _, let fix):
            slots = [.init(rowKey: view.key, actions: [fix].compactMap { $0 })]
        case .buttons(let actions):
            slots = [.init(rowKey: view.key, actions: actions)]
        case .empty(_, let action):
            slots = [.init(rowKey: view.key, actions: [action].compactMap { $0 })]
        case .permission(let row):
            slots = [.init(rowKey: row.key, actions: row.fixes)]
        case .map(let layout):
            slots = [.init(rowKey: layout.key, actions: layout.hasArrange ? [layout.arrange] : [])]
                + layout.tiles.map { .init(rowKey: $0.key, actions: $0.actions) }
        case .member(let row):
            slots = [.init(rowKey: row.key, actions: row.menuActions + (row.hasShareAction ? [row.shareAction] : []))]
        case .more(_, let manage):
            slots = [.init(rowKey: view.key, actions: [manage].compactMap { $0 })]
        case .caption, .concealedNote, .detail, .releaseHint, .notice:
            slots = []
        }
        return slots.filter { !$0.actions.isEmpty }
    }

    // MARK: Focus

    /// The section's focusable controls, top to bottom, for the panel's
    /// focus order (Tab, ↑ and ↓, VoiceOver): this Mac's switch first, then
    /// Fix…, Take Back and Resume, the permission fixes, the map while
    /// Arrange… is enabled, each member row and its switch, and Manage…. The open inline
    /// confirmation's Cancel and confirm buttons follow the element it
    /// opened under. Disabled buttons and a switch that cannot change take
    /// no focus, and a control is listed once.
    static func focusIDs(view: Muster_App_DeskView, pending: PanelPending?) -> [PanelFocusID] {
        var order: [PanelFocusID] = []
        var seen = Set<PanelFocusID>()
        for element in elements(view) {
            var ids = controls(element, in: view)
            if let pending, confirmationSlots(element, in: view).contains(where: { slot in
                slot.rowKey == pending.rowKey && slot.actions.contains { $0.id == pending.action.id }
            }) {
                ids += [.confirmCancel, .confirmAction]
            }
            for id in ids where seen.insert(id).inserted { order.append(id) }
        }
        return order
    }

    /// One element's focusable controls. A row's buttons are
    /// `.action(rowKey, id)` with the key they are sent with; the switch,
    /// the map and the member rows are `.sharedMacs(key)`, so an inline
    /// confirmation closing on that key gives focus back to them. A
    /// member's switch is `.memberShare(key)`, which stays put while Rust
    /// swaps its action.
    static func controls(_ element: Element, in view: Muster_App_DeskView) -> [PanelFocusID] {
        func buttons(_ actions: [Muster_App_PanelAction?], of rowKey: String) -> [PanelFocusID] {
            actions.compactMap { $0 }.filter(\.enabled).map { .action(rowKey, $0.id) }
        }
        switch element {
        case .header:
            return showsSwitch(view) && view.switchEditable ? [.sharedMacs(view.key)] : []
        case .status(_, _, let fix):
            return buttons([fix], of: view.key)
        case .buttons(let actions):
            return buttons(actions, of: view.key)
        case .empty(_, let action):
            return buttons([action], of: view.key)
        case .permission(let row):
            return permissionExpanded(row) ? buttons(row.fixes, of: row.key) : []
        case .map(let layout):
            return SharedMacsMiniMap.canArrange(layout) ? [.sharedMacs(layout.key)] : []
        case .member(let row):
            return [.sharedMacs(row.key)] + (memberSwitch(row)?.enabled == true ? [.memberShare(row.key)] : [])
        case .more(_, let manage):
            return buttons([manage], of: view.key)
        case .caption, .concealedNote, .detail, .releaseHint, .notice:
            return []
        }
    }

    // MARK: Speech

    /// What VoiceOver reads for an element, in order.
    static func accessibilityLabels(_ element: Element, in view: Muster_App_DeskView) -> [String] {
        switch element {
        // While loading, what the header shows: Rust's loading text.
        case .header: [heading, showsSwitch(view) ? view.switchLabel : view.loadingText]
        case .caption(let text), .concealedNote(let text), .detail(let text), .releaseHint(let text),
             .notice(let text, _):
            [text]
        case .status(let text, _, let fix): [text].filter { !$0.isEmpty } + [fix?.label].compactMap { $0 }
        case .buttons(let actions): actions.map(\.label)
        case .empty(let text, let action): [text].filter { !$0.isEmpty } + [action?.label].compactMap { $0 }
        case .permission(let row): permissionLabels(row)
        case .map(let layout): SharedMacsMiniMap.accessibilityLabels(layout)
        case .member(let row): [memberLabel(row)] + (memberSwitch(row) != nil ? [row.shareLabel] : [])
        case .more(let more, _): [more.label]
        }
    }

    /// The whole section's reading order.
    static func accessibilityOrder(_ view: Muster_App_DeskView) -> [String] {
        elements(view).flatMap { accessibilityLabels($0, in: view) }
    }

    /// The section heading as spoken: its title and its scope (menu-bar-ui
    /// §11.1), "Shared Macs, This Mac".
    static var heading: String {
        [String(localized: "Shared Macs"), String(localized: "This Mac")].joined(separator: ", ")
    }

    /// Whether the header draws this Mac's switch. While musterd has not
    /// answered, the view makes no claim about `enabled` (ADR 0436 §2.4), so
    /// Rust's `loading_text` shows with a progress indicator instead of an
    /// Off switch.
    static func showsSwitch(_ view: Muster_App_DeskView) -> Bool {
        !view.loading
    }

    /// A member row reads its name, its one access line and its presence,
    /// in Rust's words.
    static func memberLabel(_ row: Muster_App_DeskMemberRow) -> String {
        let summary = row.hasSummary ? row.summary.text : String()
        return [row.name, summary, row.presenceText].filter { !$0.isEmpty }.joined(separator: ", ")
    }

    /// The member's "Share with {mac}" switch: Rust's `share_action`, which
    /// the switch presses whichever way it flips. Rust words it, decides
    /// whether it asks first and whether it is enabled; nil while Rust sends
    /// none.
    static func memberSwitch(_ row: Muster_App_DeskMemberRow) -> Muster_App_PanelAction? {
        row.hasShareAction ? row.shareAction : nil
    }

    /// A member's right-click menu: Rust's `menu_actions`, a disabled one
    /// shown disabled.
    static func memberMenu(_ row: Muster_App_DeskMemberRow) -> [Muster_App_PanelAction] {
        row.menuActions
    }

    /// A member's accessibility actions: only the enabled ones.
    static func memberAccessibilityActions(_ row: Muster_App_DeskMemberRow) -> [Muster_App_PanelAction] {
        row.menuActions.filter(\.enabled)
    }

    /// A permission is shown whole until it is granted; a granted one keeps
    /// only its title and state.
    static func permissionExpanded(_ row: Muster_App_PermissionRow) -> Bool {
        row.state != .granted
    }

    static func permissionLabels(_ row: Muster_App_PermissionRow) -> [String] {
        var labels = [[row.title, row.stateText].filter { !$0.isEmpty }.joined(separator: ", ")]
        guard permissionExpanded(row) else { return labels }
        labels += [row.neededFor, row.holderName, row.holderPath, row.instruction].filter { !$0.isEmpty }
        labels += row.fixes.map(\.label)
        return labels
    }

    // MARK: Handlers the view calls

    /// "Share with other Macs" turned on or off.
    @MainActor
    func switchToggled(_ on: Bool) {
        send.desk(.setEnabled(on))
    }

    /// Any button, menu item or accessibility action of the section, with
    /// the key of the message that carries it, through the panel's press.
    @MainActor
    func pressed(_ action: Muster_App_PanelAction, rowKey: String) {
        send.press(action, rowKey)
    }

    // MARK: Drawing

    var body: some View {
        VStack(alignment: .leading, spacing: MusterSpace.s) {
            ForEach(Self.elements(view), id: \.id) { element in
                draw(element)
                ForEach(Self.confirmationSlots(element, in: view), id: \.rowKey) { slot in
                    send.confirmation(slot.rowKey, slot.actions)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder
    private func draw(_ element: Element) -> some View {
        switch element {
        case .header:
            header
        case .caption(let text):
            Text(text).chatFont(.caption).foregroundStyle(MusterTokens.color(.textSecondary))
        case .concealedNote(let text):
            Text(text).chatFont(.caption).foregroundStyle(MusterTokens.color(.textTertiary))
        case .status(let text, let tone, let fix):
            HStack(alignment: .firstTextBaseline, spacing: MusterSpace.s) {
                Image(systemName: Self.statusSymbol(tone))
                    .font(.system(size: MusterIcon.inline))
                    .foregroundStyle(MusterTokens.foreground(tone))
                    .accessibilityHidden(true)
                Text(text)
                    .chatFont(.secondary)
                    .foregroundStyle(MusterTokens.foreground(tone))
                    .frame(maxWidth: .infinity, alignment: .leading)
                if let fix {
                    button(fix, rowKey: view.key)
                }
            }
        case .detail(let text):
            Text(text).chatFont(.caption).foregroundStyle(MusterTokens.color(.textSecondary))
        case .releaseHint(let text):
            Text(text).chatFont(.caption).foregroundStyle(MusterTokens.color(.textSecondary))
        case .buttons(let buttons):
            PanelActionRow(actions: buttons, rowKey: view.key, focus: focus) { pressed($0, rowKey: view.key) }
        case .empty(let text, let action):
            VStack(alignment: .leading, spacing: MusterSpace.xs) {
                if !text.isEmpty {
                    Text(text).chatFont(.caption).foregroundStyle(MusterTokens.color(.textTertiary))
                }
                if let action {
                    button(action, rowKey: view.key)
                }
            }
        case .notice(let text, let tone):
            Text(text).chatFont(.caption).foregroundStyle(MusterTokens.foreground(tone))
        case .permission(let row):
            permission(row)
        case .map(let layout):
            SharedMacsMiniMap(layout: layout, focus: focus, press: send.press)
        case .member(let row):
            member(row)
        case .more(let more, let manage):
            moreRow(more, manage: manage)
        }
    }

    /// One of Rust's buttons, in the panel's style and focus order.
    private func button(_ action: Muster_App_PanelAction, rowKey: String) -> some View {
        PanelActionButton(action: action, focusID: .action(rowKey, action.id), focus: focus) {
            pressed(action, rowKey: rowKey)
        }
    }

    /// The heading at the leading edge and this Mac's switch at the
    /// trailing edge; the switch moves under the heading when both do not
    /// fit on one line.
    private var header: some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .center, spacing: MusterSpace.m) {
                heading
                Spacer(minLength: MusterSpace.m)
                thisMacSwitch
            }
            VStack(alignment: .leading, spacing: MusterSpace.xs) {
                heading
                thisMacSwitch
            }
        }
    }

    private var heading: some View {
        HStack(alignment: .firstTextBaseline, spacing: MusterSpace.s) {
            Text("Shared Macs")
                .chatFont(.caption.weight(.semibold))
                .foregroundStyle(MusterTokens.color(.textSecondary))
            Text("This Mac")
                .chatFont(.badge)
                .foregroundStyle(MusterTokens.color(.textTertiary))
        }
        .lineLimit(1)
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(Self.heading))
        .accessibilityAddTraits(.isHeader)
    }

    @ViewBuilder
    private var thisMacSwitch: some View {
        if Self.showsSwitch(view) {
            Toggle(isOn: Binding(get: { view.enabled }, set: { switchToggled($0) })) {
                Text(view.switchLabel)
                    .chatFont(.control)
                    .foregroundStyle(MusterTokens.color(.textPrimary))
                    .lineLimit(1)
                    .fixedSize()
            }
            .toggleStyle(.switch)
            .controlSize(.small)
            .disabled(!view.switchEditable)
            .focusable(view.switchEditable)
            .panelFocus(focus, .sharedMacs(view.key))
            .onKeyPress(keys: [.return, .space]) { _ in
                guard view.switchEditable else { return .ignored }
                switchToggled(!view.enabled)
                return .handled
            }
            .help(view.switchEditable ? String() : view.switchDisabledReason)
            .accessibilityHint(view.switchEditable ? String() : view.switchDisabledReason)
            .contextMenu {
                // Pause Sharing or Resume Sharing, as Rust words it.
                if view.hasSwitchAction {
                    let action = view.switchAction
                    Button(action.label) { pressed(action, rowKey: view.key) }
                        .disabled(!action.enabled)
                }
            }
        } else {
            // Rust's "Checking sharing…" until musterd answers.
            HStack(spacing: MusterSpace.s) {
                Text(view.loadingText)
                    .chatFont(.control)
                    .foregroundStyle(MusterTokens.color(.textSecondary))
                    .lineLimit(1)
                    .fixedSize()
                ProgressView()
                    .controlSize(.mini)
                    .accessibilityHidden(true)
            }
        }
    }

    private func permission(_ row: Muster_App_PermissionRow) -> some View {
        let tone = row.tone
        return VStack(alignment: .leading, spacing: MusterSpace.xs) {
            HStack(alignment: .firstTextBaseline, spacing: MusterSpace.s) {
                Image(systemName: Self.statusSymbol(tone))
                    .font(.system(size: MusterIcon.inline))
                    .foregroundStyle(MusterTokens.foreground(tone))
                    .accessibilityHidden(true)
                Text(row.title).chatFont(.control).foregroundStyle(MusterTokens.color(.textPrimary))
                Spacer(minLength: MusterSpace.s)
                Text(row.stateText).chatFont(.caption).foregroundStyle(MusterTokens.foreground(tone))
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(Text(Self.permissionLabels(row)[0]))
            if Self.permissionExpanded(row) {
                VStack(alignment: .leading, spacing: MusterSpace.xxs) {
                    if !row.neededFor.isEmpty {
                        Text(row.neededFor).chatFont(.caption).foregroundStyle(MusterTokens.color(.textSecondary))
                    }
                    if !row.holderName.isEmpty {
                        Text(row.holderName).chatFont(.caption.weight(.semibold))
                            .foregroundStyle(MusterTokens.color(.textPrimary))
                    }
                    if !row.holderPath.isEmpty {
                        // The path to add with ＋ in System Settings; Copy is
                        // among the fixes below (the copy_text effect).
                        Text(row.holderPath)
                            .chatFont(.caption)
                            .foregroundStyle(MusterTokens.color(.textSecondary))
                            .lineLimit(2)
                            .truncationMode(.middle)
                            .textSelection(.enabled)
                    }
                    if !row.instruction.isEmpty {
                        Text(row.instruction).chatFont(.caption).foregroundStyle(MusterTokens.color(.textSecondary))
                    }
                }
                .padding(.leading, MusterIcon.inline + MusterSpace.s)
                if !row.fixes.isEmpty {
                    PanelActionRow(actions: row.fixes, rowKey: row.key, focus: focus) { pressed($0, rowKey: row.key) }
                        .padding(.leading, MusterIcon.inline + MusterSpace.s)
                }
            }
        }
    }

    /// Presence, name and summary, read as one element, then the member's
    /// switch as its own. Stop Sharing with {mac}… is on right-click and
    /// among the accessibility actions; both it and turning the switch on
    /// ask first, inline under the row.
    private func member(_ row: Muster_App_DeskMemberRow) -> some View {
        HStack(alignment: .center, spacing: MusterSpace.m) {
            HStack(alignment: .center, spacing: MusterSpace.m) {
                Circle()
                    .fill(MusterTokens.color(Self.presenceRole(row.presence)))
                    .frame(width: MusterSpace.s, height: MusterSpace.s)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: MusterSpace.xxs) {
                    Text(row.name).chatFont(.control).foregroundStyle(MusterTokens.color(.textPrimary))
                    if row.hasSummary, !row.summary.text.isEmpty {
                        Text(row.summary.text).chatFont(.caption)
                            .foregroundStyle(MusterTokens.foreground(row.summary.tone))
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(minHeight: 28)
            .contentShape(Rectangle())
            .focusable()
            .panelFocus(focus, .sharedMacs(row.key))
            .contextMenu {
                ForEach(Array(Self.memberMenu(row).enumerated()), id: \.offset) { _, action in
                    Button(action.label) { pressed(action, rowKey: row.key) }
                        .disabled(!action.enabled)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(Text(Self.memberLabel(row)))
            .accessibilityActions {
                ForEach(Array(Self.memberAccessibilityActions(row).enumerated()), id: \.offset) { _, action in
                    Button(action.label) { pressed(action, rowKey: row.key) }
                }
            }
            if let action = Self.memberSwitch(row) {
                memberShareSwitch(row, action: action)
            }
        }
    }

    /// "Share with {mac}", bound to `share`. Flipping it either way presses
    /// Rust's `share_action`, so turning a share on opens Rust's Confirm
    /// and never writes in one click.
    private func memberShareSwitch(_ row: Muster_App_DeskMemberRow, action: Muster_App_PanelAction) -> some View {
        Toggle(isOn: Binding(get: { row.share }, set: { _ in pressed(action, rowKey: row.key) })) {
            Text(row.shareLabel)
        }
        .labelsHidden()
        .toggleStyle(.switch)
        .controlSize(.mini)
        .disabled(!action.enabled)
        .focusable(action.enabled)
        .panelFocus(focus, .memberShare(row.key))
        .onKeyPress(keys: [.return, .space]) { _ in
            guard action.enabled else { return .ignored }
            pressed(action, rowKey: row.key)
            return .handled
        }
        .help(row.shareLabel)
        .accessibilityLabel(Text(row.shareLabel))
    }

    @ViewBuilder
    private func moreRow(_ more: Muster_App_More, manage: Muster_App_PanelAction?) -> some View {
        if let manage {
            Button { pressed(manage, rowKey: view.key) } label: {
                Text(more.label).chatFont(.caption).foregroundStyle(MusterTokens.color(.accent))
            }
            .buttonStyle(.plain)
            .disabled(!manage.enabled)
            .focusable(manage.enabled)
            .panelFocus(focus, .action(view.key, manage.id))
            .onKeyPress(keys: [.return, .space]) { _ in
                guard manage.enabled else { return .ignored }
                pressed(manage, rowKey: view.key)
                return .handled
            }
        } else {
            Text(more.label).chatFont(.caption).foregroundStyle(MusterTokens.color(.textSecondary))
        }
    }

    // MARK: Glyphs

    /// The status glyph of a tone; the text beside it says the same.
    static func statusSymbol(_ tone: Muster_App_Tone) -> String {
        switch tone {
        case .failed: "exclamationmark.triangle.fill"
        case .attention: "exclamationmark.circle.fill"
        case .progress: "arrow.left.arrow.right.circle.fill"
        case .success: "checkmark.circle.fill"
        case .plain, .UNRECOGNIZED: "circle.fill"
        }
    }

    /// The presence dot's colour; Rust's `presence_text` says the same.
    static func presenceRole(_ presence: Muster_App_Presence) -> MusterColorRole {
        switch presence {
        case .online: .success
        case .reconnecting: .attention
        case .offline, .unknown, .UNRECOGNIZED: .neutral
        }
    }
}
#endif
