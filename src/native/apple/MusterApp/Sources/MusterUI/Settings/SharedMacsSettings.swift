#if os(macOS)
import MusterCore
import SwiftUI

/// Settings › Shared Macs (archived ADR 0438 §2): this Mac's one share switch, the
/// mini map with Arrange…, every added Mac with its one share right, the
/// Macs that can be added, the options and the permissions. It draws
/// `DeskView` as Rust projects it and sends what the person does; every
/// string but the section titles is Rust's.
struct SharedMacsSettings: View {
    let desk: Muster_App_DeskView
    let actions: SettingsActions

    /// The page's sections, in order.
    enum Part: Hashable {
        case thisMac
        case arrangement
        case members
        case candidates
        case options
        case release
        case permissions
    }

    /// Which sections show for a view (archived ADR 0438 §2). While the view is
    /// loading it carries only the switch's label, so the options and the
    /// release line wait for musterd's answer.
    static func sections(_ desk: Muster_App_DeskView) -> [Part] {
        var parts: [Part] = [.thisMac]
        if arrange(desk) != nil { parts.append(.arrangement) }
        if !desk.members.isEmpty { parts.append(.members) }
        if !desk.candidates.isEmpty { parts.append(.candidates) }
        if !desk.loading { parts.append(.options) }
        if !desk.loading && !desk.releaseLine.isEmpty { parts.append(.release) }
        if !desk.permissions.isEmpty { parts.append(.permissions) }
        return parts
    }

    /// Arrange… (archived ADR 0438 §5): `layout.arrange` while Rust projects a
    /// layout, nil otherwise. Pressing it sends `menu_action` on
    /// `layout.key`; Rust opens the draft and points Settings at Shared
    /// Macs, and the sheet shows over the page while the draft is open
    /// (`ArrangementPresentation`).
    static func arrange(_ desk: Muster_App_DeskView) -> Muster_App_PanelAction? {
        desk.hasLayout && desk.layout.hasArrange ? desk.layout.arrange : nil
    }

    /// The mini map shows while Rust projects a tile.
    static func drawsMap(_ desk: Muster_App_DeskView) -> Bool {
        desk.hasLayout && !desk.layout.tiles.isEmpty
    }

    /// What the chosen "Connect over" option says under the picker, such as
    /// "Prefers Thunderbolt"; "" for none.
    static func interfaceDetail(_ desk: Muster_App_DeskView) -> String {
        desk.interfaceOptions.first(where: { $0.value == desk.interface })?.detail ?? ""
    }

    var body: some View {
        ForEach(Self.sections(desk), id: \.self) { part in
            switch part {
            case .thisMac: thisMac
            case .arrangement: arrangement
            case .members: members
            case .candidates: candidates
            case .options: options
            case .release: release
            case .permissions: permissions
            }
        }
    }

    // MARK: This Mac

    private var thisMac: some View {
        Section {
            Toggle(isOn: Binding(get: { desk.enabled }, set: { actions.setEnabled($0) })) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(desk.switchLabel)
                    if !desk.switchCaption.isEmpty {
                        Text(desk.switchCaption).font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
            .toggleStyle(.switch)
            .disabled(desk.loading || !desk.switchEditable)
            .accessibilityIdentifier("settings-shared-macs-switch")
            if !desk.switchEditable && !desk.switchDisabledReason.isEmpty {
                Text(desk.switchDisabledReason).font(.caption).foregroundStyle(.secondary)
            }
            if desk.loading {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small).accessibilityHidden(true)
                    Text(desk.loadingText).foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("settings-shared-macs-loading")
            }
            if !desk.status.isEmpty {
                HStack(alignment: .firstTextBaseline) {
                    Text(desk.status).foregroundStyle(MusterTokens.foreground(desk.tone))
                        .accessibilityIdentifier("settings-shared-macs-status")
                    Spacer()
                    if desk.hasStatusFix {
                        SettingsActionButton(action: desk.statusFix, row: desk.key, actions: actions)
                    }
                }
            }
            if !desk.detail.isEmpty {
                Text(desk.detail).font(.caption).foregroundStyle(.secondary)
            }
            if !desk.releaseHint.isEmpty {
                Text(desk.releaseHint).font(.caption)
            }
            let now = [desk.hasTakeBack ? desk.takeBack : nil, desk.hasResume ? desk.resume : nil].compactMap { $0 }
            if !now.isEmpty {
                SettingsActionRow(actions: now, row: desk.key, sender: actions)
            }
            if !desk.notice.isEmpty {
                Text(desk.notice).foregroundStyle(MusterTokens.foreground(desk.noticeTone))
                    .accessibilityIdentifier("settings-shared-macs-notice")
            }
            if !desk.emptyText.isEmpty {
                HStack(alignment: .firstTextBaseline) {
                    Text(desk.emptyText).foregroundStyle(.secondary)
                    Spacer()
                    if desk.hasEmptyAction {
                        SettingsActionButton(action: desk.emptyAction, row: desk.key, actions: actions)
                    }
                }
            }
        } footer: {
            if !desk.concealedNote.isEmpty {
                Text(desk.concealedNote)
            }
        }
    }

    // MARK: Arrangement

    /// The 160 pt mini map, the panel's view, then Arrange…, trailing
    /// (archived ADR 0438 §5). A click on the map, or Return on it, is Arrange…; a
    /// tile's context menu offers Rust's actions (Arrange… and Stop Sharing
    /// with the Mac), asked first through an alert when Rust confirms.
    @ViewBuilder
    private var arrangement: some View {
        if let arrange = Self.arrange(desk) {
            Section {
                if Self.drawsMap(desk) {
                    SharedMacsMiniMap(layout: desk.layout, press: { actions.press($0, row: $1) },
                                      height: SharedMacsMiniMap.settingsHeight)
                        .accessibilityIdentifier("settings-shared-macs-map")
                }
                HStack {
                    Spacer()
                    SettingsActionButton(action: arrange, row: desk.layout.key, actions: actions)
                        .accessibilityIdentifier("settings-shared-macs-arrange")
                }
            }
        }
    }

    // MARK: Added Macs

    private var members: some View {
        Section {
            ForEach(desk.members, id: \.key) { member in
                SharedMacMemberRow(member: member, actions: actions)
            }
        } header: {
            Text("Shared Macs")
        }
    }

    private var candidates: some View {
        Section {
            ForEach(desk.candidates, id: \.key) { candidate in
                HStack(alignment: .firstTextBaseline) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(candidate.name).lineLimit(1).truncationMode(.tail)
                            .help(candidate.name)
                        if !candidate.detail.isEmpty {
                            Text(candidate.detail).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    Spacer()
                    if candidate.hasAdd {
                        SettingsActionButton(action: candidate.add, row: candidate.key, actions: actions)
                    }
                }
                .padding(.vertical, 2)
            }
        } header: {
            Text("Add a Mac")
        }
    }

    // MARK: Options

    private var options: some View {
        Section {
            Toggle(isOn: Binding(get: { desk.allowRelay }, set: { actions.setAllowRelay($0) })) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Allow sharing over relay connections")
                    Text("Slower, and the relay can see keystroke timing.")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
            .toggleStyle(.switch)
            .accessibilityIdentifier("settings-shared-macs-relay")
            if !desk.lockSources.isEmpty {
                Picker(desk.lockLabel, selection: Binding(
                    get: { desk.lockSource }, set: { actions.setLockSource($0) }
                )) {
                    ForEach(desk.lockSources, id: \.value) { choice in
                        Text(choice.label).tag(choice.value)
                    }
                }
                .accessibilityIdentifier("settings-shared-macs-lock-source")
            }
            if !desk.interfaceOptions.isEmpty {
                Picker(selection: Binding(
                    get: { desk.interface },
                    set: { actions.setInterface($0) }
                )) {
                    ForEach(desk.interfaceOptions, id: \.value) { choice in
                        Text(choice.label).tag(choice.value)
                    }
                } label: {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Connect over")
                        let detail = Self.interfaceDetail(desk)
                        if !detail.isEmpty {
                            Text(detail).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }
                .accessibilityIdentifier("settings-shared-macs-interface")
            }
        } header: {
            Text("Options")
        }
    }

    /// Rust's sentence around the chord (`release_line`), never a Swift one.
    private var release: some View {
        Section {
            Text(desk.releaseLine)
        } header: {
            Text("Release")
        }
    }

    // MARK: Permissions

    private var permissions: some View {
        Section {
            ForEach(desk.permissions, id: \.key) { row in
                SharedMacsPermissionRow(row: row, actions: actions)
            }
        } header: {
            Text("Permissions")
        }
    }
}

/// One added Mac: its presence, both directions of access, its one share
/// switch and its actions (Remove from Shared Macs…). The switch presses
/// Rust's `share_action`, so turning a share on asks first in an alert.
private struct SharedMacMemberRow: View {
    let member: Muster_App_DeskMemberRow
    let actions: SettingsActions

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Circle().fill(MusterTokens.color(SharedMacsSection.presenceRole(member.presence)))
                    .frame(width: 8, height: 8)
                    .help(member.presenceText)
                    .accessibilityLabel(Text(member.presenceText))
                    .accessibilityHidden(member.presenceText.isEmpty)
                Text(member.name).font(.headline).lineLimit(1).truncationMode(.tail)
                    .help(member.name)
                Spacer()
                if !member.pathLabel.isEmpty {
                    Text(member.pathLabel).font(.caption).foregroundStyle(.secondary)
                }
            }
            if member.hasInbound {
                Text(member.inbound.text).font(.callout).foregroundStyle(MusterTokens.foreground(member.inbound.tone))
            }
            if member.hasOutbound {
                Text(member.outbound.text).font(.callout).foregroundStyle(MusterTokens.foreground(member.outbound.tone))
            }
            Toggle(member.shareLabel, isOn: Binding(get: { member.share }, set: { _ in actions.flipShare(member) }))
                .toggleStyle(.switch)
                .disabled(!member.hasShareAction || !member.shareAction.enabled)
                .accessibilityIdentifier("settings-\(member.key)-share")
            if !member.actions.isEmpty {
                HStack {
                    Spacer()
                    SettingsActionRow(actions: member.actions, row: member.key, sender: actions)
                }
            }
        }
        .padding(.vertical, 4)
    }
}

/// One permission musterd needs: its state, what it is for, which program
/// to turn on in System Settings and how, and Rust's fixes.
private struct SharedMacsPermissionRow: View {
    let row: Muster_App_PermissionRow
    let actions: SettingsActions

    var body: some View {
        // Rust's tone, so a permission reads the same as in the panel.
        let color = MusterTokens.foreground(row.tone)
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Image(systemName: symbol).foregroundStyle(color).accessibilityHidden(true)
                Text(row.title).font(.headline)
                Spacer()
                Text(row.stateText).foregroundStyle(color)
            }
            if !row.neededFor.isEmpty {
                Text(row.neededFor).font(.caption).foregroundStyle(.secondary)
            }
            if row.state != .granted {
                if !row.holderName.isEmpty {
                    Text(row.holderName).font(.callout)
                }
                if !row.holderPath.isEmpty {
                    Text(row.holderPath).font(.caption.monospaced()).textSelection(.enabled)
                }
                if !row.instruction.isEmpty {
                    Text(row.instruction).font(.caption).foregroundStyle(.secondary)
                }
            }
            if !row.fixes.isEmpty {
                SettingsActionRow(actions: row.fixes, row: row.key, sender: actions)
            }
        }
        .padding(.vertical, 4)
        .accessibilityIdentifier("settings-\(row.key)")
    }

    private var symbol: String {
        switch row.state {
        case .granted: "checkmark.circle.fill"
        case .missing: "exclamationmark.circle.fill"
        case .restartRequired: "arrow.clockwise.circle.fill"
        case .unknown, .UNRECOGNIZED: "questionmark.circle"
        }
    }
}
#endif
