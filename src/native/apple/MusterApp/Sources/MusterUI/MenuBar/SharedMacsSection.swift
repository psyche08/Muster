// The menu bar panel's Shared Macs section (ADR 0437 §7, menu-bar-ui §3.1,
// §4.2-§4.4, §4.10 and §11.1), drawn from Rust's DeskView alone: this
// Mac's switch with its status and Fix… line, Take Back and Resume, the
// permission rows, the mini map and the members. Rust orders, caps and words
// everything; Swift branches only on enums, presence and `enabled`, and
// never reads an action's id. The panel shell shows it while
// `desk.supported` holds.
#if os(macOS)
import MusterCore
import SwiftUI

struct SharedMacsSection: View {
    let view: Muster_App_DeskView
    let actions: SharedMacsActions
    @State private var pending: SharedMacsPending?

    /// `send` delivers an intent to the core; `present` does what a sent
    /// action's presentation asks, such as raising the main window and
    /// closing the panel for RAISE_MAIN_WINDOW.
    init(view: Muster_App_DeskView, send: @escaping (Intent) -> Void,
         present: @escaping (Muster_App_Presentation) -> Void = { _ in }) {
        self.view = view
        self.actions = SharedMacsActions(send: send, present: present)
    }

    // MARK: Structure

    /// One piece of the section, in the order it is drawn and read.
    enum Element: Equatable {
        /// "Shared Macs", the section header.
        case title
        /// "Share with other Macs" (`enabled`, `switch_label`).
        case thisMacSwitch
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

        /// Where an inline confirmation asked by this element shows.
        var id: String {
            switch self {
            case .title: "title"
            case .thisMacSwitch: "switch"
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

    /// The section's elements in order. While musterd has not answered, only
    /// the switch and its notes (ADR 0436 §2.4).
    static func elements(_ view: Muster_App_DeskView) -> [Element] {
        var out: [Element] = [.title, .thisMacSwitch]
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

    /// What VoiceOver reads for an element, element by element, in order.
    static func accessibilityLabels(_ element: Element) -> [String] {
        switch element {
        case .title: [String(localized: "Shared Macs")]
        case .thisMacSwitch: []
        case .caption(let text), .concealedNote(let text), .detail(let text), .releaseHint(let text),
             .notice(let text, _):
            [text]
        case .status(let text, _, let fix): [text].filter { !$0.isEmpty } + [fix?.label].compactMap { $0 }
        case .buttons(let actions): actions.map(\.label)
        case .empty(let text, let action): [text].filter { !$0.isEmpty } + [action?.label].compactMap { $0 }
        case .permission(let row): permissionLabels(row)
        case .map(let layout): SharedMacsMiniMap.accessibilityLabels(layout)
        case .member(let row): [memberLabel(row), row.shareLabel]
        case .more(let more, _): [more.label]
        }
    }

    /// The whole section's reading order.
    static func accessibilityOrder(_ view: Muster_App_DeskView) -> [String] {
        elements(view).flatMap { element -> [String] in
            if case .thisMacSwitch = element { return [view.switchLabel] }
            return accessibilityLabels(element)
        }
    }

    /// A member row reads its name and its one access line.
    static func memberLabel(_ row: Muster_App_DeskMemberRow) -> String {
        let summary = row.hasSummary ? row.summary.text : String()
        return [row.name, summary].filter { !$0.isEmpty }.joined(separator: ", ")
    }

    /// A permission is shown whole until it is granted; a granted one keeps
    /// only its title and state.
    static func permissionExpanded(_ row: Muster_App_PermissionRow) -> Bool {
        row.state != .granted
    }

    /// A permission's tone: missing while sharing needs it is FAILED.
    static func permissionTone(_ row: Muster_App_PermissionRow) -> Muster_App_Tone {
        switch row.state {
        case .missing: row.required ? .failed : .attention
        case .restartRequired: .attention
        case .granted: .success
        case .unknown, .UNRECOGNIZED: .plain
        }
    }

    static func permissionLabels(_ row: Muster_App_PermissionRow) -> [String] {
        var labels = [[row.title, row.stateText].filter { !$0.isEmpty }.joined(separator: ", ")]
        guard permissionExpanded(row) else { return labels }
        labels += [row.neededFor, row.holderName, row.holderPath, row.instruction].filter { !$0.isEmpty }
        labels += row.fixes.map(\.label)
        return labels
    }

    // MARK: Drawing

    var body: some View {
        let elements = Self.elements(view)
        VStack(alignment: .leading, spacing: MusterSpace.s) {
            ForEach(elements, id: \.id) { element in
                draw(element)
                if let pending, pending.anchor == element.id {
                    SharedMacsConfirmView(
                        pending: pending,
                        cancel: { self.pending = nil },
                        confirm: {
                            self.pending = nil
                            actions.confirm(pending)
                        })
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onChange(of: elements.map(\.id)) { _, ids in
            // A row that left takes its question with it.
            if let anchor = pending?.anchor, !ids.contains(anchor) { pending = nil }
        }
    }

    @ViewBuilder
    private func draw(_ element: Element) -> some View {
        switch element {
        case .title:
            Text("Shared Macs")
                .chatFont(.caption.weight(.semibold))
                .foregroundStyle(MusterTokens.color(.textSecondary))
                .accessibilityAddTraits(.isHeader)
        case .thisMacSwitch:
            thisMacSwitch
        case .caption(let text):
            Text(text).chatFont(.caption).foregroundStyle(MusterTokens.color(.textSecondary))
        case .concealedNote(let text):
            Text(text).chatFont(.caption).foregroundStyle(MusterTokens.color(.textTertiary))
        case .status(let text, let tone, let fix):
            HStack(alignment: .firstTextBaseline, spacing: MusterSpace.s) {
                Image(systemName: Self.statusSymbol(tone))
                    .font(.system(size: MusterIcon.inline))
                    .foregroundStyle(sharedMacsToneColor(tone))
                    .accessibilityHidden(true)
                Text(text)
                    .chatFont(.secondary)
                    .foregroundStyle(sharedMacsToneColor(tone))
                    .frame(maxWidth: .infinity, alignment: .leading)
                if let fix {
                    SharedMacsButton(action: fix) { ask(fix, row: view.key, anchor: element.id) }
                }
            }
        case .detail(let text):
            Text(text).chatFont(.caption).foregroundStyle(MusterTokens.color(.textSecondary))
        case .releaseHint(let text):
            Text(text).chatFont(.caption).foregroundStyle(MusterTokens.color(.textSecondary))
        case .buttons(let buttons):
            SharedMacsButtonRow(actions: buttons) { ask($0, row: view.key, anchor: element.id) }
        case .empty(let text, let action):
            VStack(alignment: .leading, spacing: MusterSpace.xs) {
                if !text.isEmpty {
                    Text(text).chatFont(.caption).foregroundStyle(MusterTokens.color(.textTertiary))
                }
                if let action {
                    SharedMacsButton(action: action) { ask(action, row: view.key, anchor: element.id) }
                }
            }
        case .notice(let text, let tone):
            Text(text).chatFont(.caption).foregroundStyle(sharedMacsToneColor(tone))
        case .permission(let row):
            permission(row, anchor: element.id)
        case .map(let layout):
            SharedMacsMiniMap(layout: layout, press: { action, row in ask(action, row: row, anchor: element.id) })
        case .member(let row):
            member(row, anchor: element.id)
        case .more(let more, let manage):
            moreRow(more, manage: manage, anchor: element.id)
        }
    }

    private var thisMacSwitch: some View {
        Toggle(isOn: Binding(get: { view.enabled }, set: { actions.setEnabled($0) })) {
            Text(view.switchLabel)
                .chatFont(.control)
                .foregroundStyle(MusterTokens.color(.textPrimary))
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .toggleStyle(.switch)
        .controlSize(.small)
        .disabled(!view.switchEditable)
        .help(view.switchEditable ? String() : view.switchDisabledReason)
        .accessibilityHint(view.switchEditable ? String() : view.switchDisabledReason)
        .contextMenu {
            // Pause Sharing or Resume Sharing, as Rust words it.
            if view.hasSwitchAction {
                let action = view.switchAction
                Button(action.label) { ask(action, row: view.key, anchor: "switch") }
                    .disabled(!action.enabled)
            }
        }
    }

    private func permission(_ row: Muster_App_PermissionRow, anchor: String) -> some View {
        let tone = Self.permissionTone(row)
        return VStack(alignment: .leading, spacing: MusterSpace.xs) {
            HStack(alignment: .firstTextBaseline, spacing: MusterSpace.s) {
                Image(systemName: Self.statusSymbol(tone))
                    .font(.system(size: MusterIcon.inline))
                    .foregroundStyle(sharedMacsToneColor(tone))
                    .accessibilityHidden(true)
                Text(row.title).chatFont(.control).foregroundStyle(MusterTokens.color(.textPrimary))
                Spacer(minLength: MusterSpace.s)
                Text(row.stateText).chatFont(.caption).foregroundStyle(sharedMacsToneColor(tone))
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
                    SharedMacsButtonRow(actions: row.fixes) { ask($0, row: row.key, anchor: anchor) }
                        .padding(.leading, MusterIcon.inline + MusterSpace.s)
                }
            }
        }
    }

    private func member(_ row: Muster_App_DeskMemberRow, anchor: String) -> some View {
        let menu = row.menuActions
        return HStack(alignment: .center, spacing: MusterSpace.m) {
            Circle()
                .fill(MusterTokens.color(Self.presenceRole(row.presence)))
                .frame(width: MusterSpace.s, height: MusterSpace.s)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: MusterSpace.xxs) {
                Text(row.name).chatFont(.control).foregroundStyle(MusterTokens.color(.textPrimary))
                if row.hasSummary, !row.summary.text.isEmpty {
                    Text(row.summary.text).chatFont(.caption).foregroundStyle(sharedMacsToneColor(row.summary.tone))
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(Text(Self.memberLabel(row)))
            .accessibilityActions {
                ForEach(Array(menu.enumerated()), id: \.offset) { _, action in
                    Button(action.label) { ask(action, row: row.key, anchor: anchor) }
                }
            }
            Toggle(row.shareLabel, isOn: Binding(
                get: { row.share },
                set: { on in pending = actions.setShare(row, on: on, in: view, anchor: anchor) }))
                .toggleStyle(.switch)
                .controlSize(.mini)
                .labelsHidden()
                .help(row.shareLabel)
        }
        .frame(minHeight: 28)
        .contentShape(Rectangle())
        .contextMenu {
            ForEach(Array(menu.enumerated()), id: \.offset) { _, action in
                Button(action.label) { ask(action, row: row.key, anchor: anchor) }
                    .disabled(!action.enabled)
            }
        }
    }

    @ViewBuilder
    private func moreRow(_ more: Muster_App_More, manage: Muster_App_PanelAction?, anchor: String) -> some View {
        if let manage {
            Button { ask(manage, row: view.key, anchor: anchor) } label: {
                Text(more.label).chatFont(.caption).foregroundStyle(MusterTokens.color(.accent))
            }
            .buttonStyle(.plain)
            .disabled(!manage.enabled)
        } else {
            Text(more.label).chatFont(.caption).foregroundStyle(MusterTokens.color(.textSecondary))
        }
    }

    /// Presses a button: it sends, or its confirmation expands under `anchor`.
    private func ask(_ action: Muster_App_PanelAction, row: String, anchor: String) {
        pending = actions.press(action, row: row, anchor: anchor)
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

    /// The presence dot's colour.
    static func presenceRole(_ presence: Muster_App_Presence) -> MusterColorRole {
        switch presence {
        case .online: .success
        case .reconnecting: .attention
        case .offline, .unknown, .UNRECOGNIZED: .neutral
        }
    }
}
#endif
