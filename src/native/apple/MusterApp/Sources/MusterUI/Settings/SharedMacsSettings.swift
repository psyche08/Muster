#if os(macOS)
import MusterCore
import SwiftUI

/// Settings › Shared Macs (ADR 0438 §2): this Mac's one share switch,
/// Arrange…, every added Mac with its one share right, the Macs that can be
/// added, the options and the permissions. It draws `DeskView` as Rust projects it and
/// sends what the person does; every string but the section titles is Rust's.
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

    /// Which sections show for a view (ADR 0438 §2). While the view is
    /// loading it carries only the switch's label, so the options and the
    /// release chord wait for musterd's answer.
    static func sections(_ desk: Muster_App_DeskView) -> [Part] {
        var parts: [Part] = [.thisMac]
        if arrange(desk) != nil { parts.append(.arrangement) }
        if !desk.members.isEmpty { parts.append(.members) }
        if !desk.candidates.isEmpty { parts.append(.candidates) }
        if !desk.loading { parts.append(.options) }
        if !desk.loading && !desk.releaseChord.isEmpty { parts.append(.release) }
        if !desk.permissions.isEmpty { parts.append(.permissions) }
        return parts
    }

    /// Arrange… (ADR 0438 §5): `layout.arrange` while Rust projects a
    /// layout, nil otherwise. Pressing it sends `menu_action` on
    /// `layout.key`; Rust opens the draft and points Settings at Shared
    /// Macs, and the sheet shows over the page while the draft is open
    /// (`ArrangementPresentation`).
    static func arrange(_ desk: Muster_App_DeskView) -> Muster_App_PanelAction? {
        desk.hasLayout && desk.layout.hasArrange ? desk.layout.arrange : nil
    }

    /// What the chosen "Connect over" option says under the picker, such as
    /// "Prefers Thunderbolt"; "" for none.
    static func interfaceDetail(_ desk: Muster_App_DeskView) -> String {
        desk.interfaceOptions.first(where: { $0.value == desk.interface })?.detail ?? ""
    }

    /// A permission's colour: a required grant that is missing is a
    /// failure, any other missing grant or a pending restart needs
    /// attention, and a granted one succeeded.
    static func tone(_ row: Muster_App_PermissionRow) -> Muster_App_Tone {
        switch row.state {
        case .granted: .success
        case .missing: row.required ? .failed : .attention
        case .restartRequired: .attention
        case .unknown, .UNRECOGNIZED: .plain
        }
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
                ProgressView().controlSize(.small)
                    .accessibilityIdentifier("settings-shared-macs-loading")
            }
            if !desk.status.isEmpty {
                HStack(alignment: .firstTextBaseline) {
                    Text(desk.status).foregroundStyle(SettingsTone.color(desk.tone))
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
                Text(desk.notice).foregroundStyle(SettingsTone.color(desk.noticeTone))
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

    /// Arrange…, trailing; S17's mini map joins it here (ADR 0438 §5).
    @ViewBuilder
    private var arrangement: some View {
        if let arrange = Self.arrange(desk) {
            Section {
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
            if !desk.interfaceOptions.isEmpty {
                Picker(selection: Binding(
                    get: { desk.interface },
                    set: { actions.setInterface($0, from: desk.interface) }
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

    private var release: some View {
        Section {
            Text("\(desk.releaseChord) returns your keyboard and mouse to this Mac")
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
/// switch and its actions (Remove from Shared Macs…).
private struct SharedMacMemberRow: View {
    let member: Muster_App_DeskMemberRow
    let actions: SettingsActions

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Circle().fill(presence).frame(width: 8, height: 8).accessibilityHidden(true)
                Text(member.name).font(.headline).lineLimit(1).truncationMode(.tail)
                    .help(member.name)
                Spacer()
                if !member.pathLabel.isEmpty {
                    Text(member.pathLabel).font(.caption).foregroundStyle(.secondary)
                }
            }
            if member.hasInbound {
                Text(member.inbound.text).font(.callout).foregroundStyle(SettingsTone.color(member.inbound.tone))
            }
            if member.hasOutbound {
                Text(member.outbound.text).font(.callout).foregroundStyle(SettingsTone.color(member.outbound.tone))
            }
            Toggle(member.shareLabel, isOn: Binding(get: { member.share }, set: { actions.setShare(member, on: $0) }))
                .toggleStyle(.switch)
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

    private var presence: Color {
        switch member.presence {
        case .online: .green
        case .reconnecting: .orange
        case .offline, .unknown, .UNRECOGNIZED: .secondary
        }
    }
}

/// One permission musterd needs: its state, what it is for, which program
/// to turn on in System Settings and how, and Rust's fixes.
private struct SharedMacsPermissionRow: View {
    let row: Muster_App_PermissionRow
    let actions: SettingsActions

    var body: some View {
        let color = SettingsTone.color(SharedMacsSettings.tone(row))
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
