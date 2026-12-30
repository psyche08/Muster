// Onboarding, home, invite, join, device and settings: the network side.
#if canImport(SwiftUI)
import MusterCore
import SwiftUI
#if os(macOS)
import AppKit
import CoreGraphics
#endif

struct OnboardingView: View {
    let core: MusterCore
    let vm: ViewModel
    @State private var creating = false
    @State private var editingRelay = false
    @State private var networkName = "home"

    var body: some View {
        VStack(spacing: 24) {
            Spacer()
            MusterMark()
            Text("Muster").font(.largeTitle.bold())
            VStack(spacing: 4) {
                Text(vm.self_p.name).font(.headline)
                Text(vm.self_p.fingerprint).font(.system(.footnote, design: .monospaced)).foregroundStyle(.secondary)
            }
            VStack(spacing: 12) {
                Button {
                    core.join(invite: "", deviceName: vm.self_p.name, kind: vm.self_p.kind)
                } label: {
                    Label(vm.embedded ? "Scan an invite" : "Join with an invite", systemImage: vm.embedded ? "qrcode.viewfinder" : "doc.on.clipboard")
                        .frame(maxWidth: 280)
                }
                .buttonStyle(.borderedProminent)
                Button { creating = true } label: {
                    Label("Create a network", systemImage: "plus.circle").frame(maxWidth: 280)
                }
                .buttonStyle(.bordered)
                // Creating a network and inviting need a relay; joining takes the invite's.
                Button { editingRelay = true } label: {
                    Label(vm.self_p.relay.isEmpty ? "Relay: not set" : "Relay: \(vm.self_p.relay)", systemImage: "antenna.radiowaves.left.and.right")
                        .font(.footnote)
                }
                .buttonStyle(.borderless)
            }
            Spacer()
            if vm.join.phase != "idle" {
                Text(vm.join.message).font(.footnote).foregroundStyle(.secondary)
            }
        }
        .padding()
        .navigationTitle("Welcome")
        .sheet(isPresented: $creating) {
            NavigationStack {
                Form {
                    #if os(iOS)
                    MusterTextField(String(localized: "Network name"), text: $networkName)
                    #else
                    TextField("Network name", text: $networkName)
                    #endif
                }
                .groupedForm()
                .navigationTitle("New network")
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button("Cancel") { creating = false } }
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Create") { core.createNetwork(name: networkName); creating = false }
                            .disabled(networkName.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                }
            }
            #if os(macOS)
            .frame(minWidth: 360, minHeight: 160)
            #endif
        }
        .sheet(isPresented: $editingRelay) {
            NavigationStack {
                Form { RelaySection(core: core, vm: vm) }
                    .groupedForm()
                    .navigationTitle("Relay")
                    .toolbar {
                        ToolbarItem(placement: .confirmationAction) { Button("Done") { editingRelay = false } }
                    }
            }
            #if os(macOS)
            .frame(minWidth: 420, minHeight: 220)
            #endif
        }
    }
}

/// The relay this device registers with, in Settings and on the welcome screen.
struct RelaySection: View {
    let core: MusterCore
    let vm: ViewModel
    @State private var relay: String

    init(core: MusterCore, vm: ViewModel) {
        self.core = core
        self.vm = vm
        _relay = State(initialValue: vm.self_p.relay)
    }

    var body: some View {
        Section {
            #if os(iOS)
            MusterTextField("relay.example.com:9443", text: $relay, monospace: true)
            #else
            TextField("relay.example.com:9443", text: $relay)
                .autocorrectionDisabled()
                .font(.system(.body, design: .monospaced))
            #endif
            HStack {
                Text(vm.self_p.state.relay).foregroundStyle(.secondary)
                Spacer()
                Button("Use this relay") { core.setRelay(relay.trimmingCharacters(in: .whitespaces)) }
                    .disabled(relay.trimmingCharacters(in: .whitespaces).isEmpty || relay == vm.self_p.relay)
            }
        } header: {
            Text("Relay")
        } footer: {
            Text("Where this device registers so members can reach it from anywhere. TCP/TLS and UDP/QUIC share host:port and are selected automatically. Both verify the server certificate. Joining a network switches to the relay in its invite.")
        }
        .onChange(of: vm.self_p.relay) { _, new in relay = new }
    }
}

struct HomeView: View {
    let core: MusterCore
    let vm: ViewModel
    var body: some View {
        AgentsView(core: core, vm: vm)
        #if os(iOS)
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                SettingsButton(pending: !vm.pending.isEmpty) { core.navigate(to: .settings) }
            }
        }
        #endif
    }
}

extension Muster_V1_PendingJoin: Identifiable {
    public var id: String { deviceID }
}

/// The phone's way into Settings: a gear, with a dot while a join waits.
struct SettingsButton: View {
    let pending: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: "gearshape")
                .overlay(alignment: .topTrailing) {
                    if pending { Circle().fill(Color.red).frame(width: 8, height: 8).offset(x: 3, y: -3) }
                }
        }
        .accessibilityLabel(pending ? "Settings, a device is waiting to join" : "Settings")
    }
}

/// A device's release version and source commit as the core reports them.
func buildText(version: String, commit: String) -> String {
    [version, commit].filter { !$0.isEmpty }.joined(separator: " · ")
}

struct MemberRow: View {
    let member: Muster_V1_MemberView

    var body: some View {
        HStack {
            Image(systemName: member.kind == "phone" ? "iphone" : member.kind == "server" ? "server.rack" : "desktopcomputer")
                .foregroundStyle(member.connected || member.isSelf ? Color.accentColor : Color.secondary)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(member.name).font(.headline)
                    if member.isSelf { Text("this device").font(.caption).foregroundStyle(.secondary) }
                    if member.role == "admin" { Text("admin").font(.caption).padding(.horizontal, 6).background(Color.accentColor.opacity(0.15), in: Capsule()) }
                }
                Text(subtitle).font(.footnote).foregroundStyle(.secondary)
                if !build.isEmpty {
                    Text(build).font(.caption2.monospaced()).foregroundStyle(.secondary)
                }
            }
            Spacer()
            if !member.isSelf {
                Circle().fill(member.connected ? Color.green : Color.gray.opacity(0.4)).frame(width: 8, height: 8)
            }
        }
        .contentShape(Rectangle())
    }

    private var build: String { buildText(version: member.version, commit: member.commit) }

    private var subtitle: String {
        [member.vip, member.link].filter { !$0.isEmpty }.joined(separator: " · ")
    }
}

/// Edits a member's access as the core groups it: each module's device-level
/// switch, its providers (greyed while the switch is off), then the rest.
/// Sends back every scope left on; the core validates and signs.
struct AccessEditorSheet: View {
    let title: String
    let access: Muster_App_AccessView
    var memberRole: String? = nil
    let done: ([String], String, Bool) -> Void
    @State private var clearSavedPorts = false
    @State private var role = ""
    @State private var originalAccess: Muster_App_AccessView?
    @State private var originalRole: String?
    @Environment(\.dismiss) private var dismiss
    @State private var selected: Set<String> = []
    @State private var addedScopes: [String] = []
    @State private var drafts: [String: String] = [:]

    private var offered: [Muster_App_AccessItem] {
        access.sections.flatMap { ($0.hasToggle ? [$0.toggle] : []) + $0.items }
    }

    var body: some View {
        NavigationStack {
            Form {
                if memberRole != nil {
                    Picker("Network role", selection: $role) {
                        Text("Member").tag("member")
                        Text("Administrator").tag("admin")
                    }
                }
                ForEach(access.sections, id: \.id) { section in
                    Section {
                        if section.hasToggle {
                            toggle(section.toggle).font(.headline)
                        }
                        ForEach(section.items, id: \.scope) { item in
                            toggle(item)
                                .disabled(item.requiresToggle && !selected.contains(section.toggle.scope))
                                .padding(.leading, item.requiresToggle ? 16 : 0)
                        }
                        if section.id == "chats" || section.id == "agents" {
                            customScopeEditor(section.id, provider: true)
                                .disabled(!selected.contains(section.toggle.scope))
                        }
                        if section.id == "network" && access.hasSavedPortRules_p {
                            Toggle("Clear saved port rules", isOn: $clearSavedPorts)
                        }
                        if section.id == "network" && access.networkAdvanced {
                            customScopeEditor("net", provider: false)
                        }
                    } header: {
                        if !section.hasToggle { Text(section.title) }
                    } footer: {
                        if !section.footer.isEmpty { Text(section.footer) }
                    }
                }
            }
            .groupedForm()
            .navigationTitle(title)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        done((offered.map(\.scope) + addedScopes).filter { selected.contains($0) }, role == memberRole ? "" : role, clearSavedPorts)
                        dismiss()
                    }
                    .disabled(access != originalAccess || memberRole != originalRole)
                }
            }
            .safeAreaInset(edge: .bottom) {
                if originalAccess != nil && (access != originalAccess || memberRole != originalRole) {
                    Text("Permissions changed. Reopen the editor to review the current grants.")
                        .font(.footnote).padding()
                }
            }
            .onAppear {
                guard originalAccess == nil else { return }
                selected = Set(offered.filter(\.granted).map(\.scope))
                role = memberRole ?? ""
                originalRole = memberRole
                originalAccess = access
            }
        }
        #if os(macOS)
        .frame(minWidth: 420, minHeight: 520)
        #endif
    }

    @ViewBuilder
    private func customScopeEditor(_ prefix: String, provider: Bool) -> some View {
        ForEach(addedScopes.filter { $0.hasPrefix(prefix + ":") }, id: \.self) { scope in
            toggle(Muster_App_AccessItem.with { $0.scope = scope; $0.label = scope })
        }
        HStack {
            let draft = Binding(get: { drafts[prefix] ?? "" }, set: { drafts[prefix] = $0 })
            TextField(provider ? "Provider ID" : "tcp/443", text: draft)
                .autocorrectionDisabled()
            Button(provider ? "Add provider" : "Add port") {
                let value = draft.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines)
                let scope = prefix + ":" + value
                if !offered.contains(where: { $0.scope == scope }) && !addedScopes.contains(scope) {
                    addedScopes.append(scope)
                }
                selected.insert(scope)
                drafts[prefix] = ""
            }
            .disabled(draft.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
    }

    private func toggle(_ item: Muster_App_AccessItem) -> some View {
        Toggle(item.label, isOn: Binding(
            get: { selected.contains(item.scope) },
            set: { on in if on { selected.insert(item.scope) } else { selected.remove(item.scope) } }
        ))
    }
}

struct InviteView: View {
    let core: MusterCore
    let vm: ViewModel
    @State private var copied = false

    var body: some View {
        VStack(spacing: 20) {
            if vm.invite.text.isEmpty {
                ProgressView("Preparing the invite")
            } else {
                QRCodeImage(text: vm.invite.text)
                Text(vm.invite.text)
                    .font(.system(.caption2, design: .monospaced))
                    .textSelection(.enabled)
                    .lineLimit(4)
                    .frame(maxWidth: 360)
                TimelineView(.periodic(from: .now, by: 1)) { context in
                    let left = Int(Double(vm.invite.expiresUnix) - context.date.timeIntervalSince1970)
                    Text(left > 0 ? "Expires in \(left / 60):\(String(format: "%02d", left % 60))" : "Expired")
                        .font(.footnote).foregroundStyle(left > 0 ? Color.secondary : Color.red)
                }
                HStack {
                    Button {
                        copyToPasteboard(vm.invite.text)
                        copied = true
                    } label: { Label(copied ? "Copied" : "Copy", systemImage: "doc.on.doc") }
                    Button("New invite") { core.showInvite() }
                }
            }
            Text("Scan on the phone, or paste the text on a desktop. One invite admits one device; approve it here afterwards.")
                .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center).frame(maxWidth: 360)
        }
        .padding()
        .navigationTitle("Invite a device")
    }
}

func copyToPasteboard(_ text: String) {
    #if os(iOS)
    UIPasteboard.general.string = text
    #elseif os(macOS)
    NSPasteboard.general.clearContents()
    NSPasteboard.general.setString(text, forType: .string)
    #endif
}

struct JoinView: View {
    let core: MusterCore
    let vm: ViewModel

    var body: some View {
        VStack(spacing: 16) {
            if vm.join.phase == "failed" {
                Image(systemName: "xmark.octagon").font(.largeTitle).foregroundStyle(.red)
            } else if vm.join.phase == "joined" {
                Image(systemName: "checkmark.seal").font(.largeTitle).foregroundStyle(.green)
            } else {
                ProgressView()
            }
            Text(vm.join.message).multilineTextAlignment(.center)
            if vm.join.phase == "failed" {
                Button("Back") { core.back() }
            }
        }
        .padding()
        .navigationTitle("Joining")
    }
}

struct DeviceView: View {
    let core: MusterCore
    let vm: ViewModel
    @State private var renameTarget: String?
    @State private var renameText = ""
    @State private var editingScopes = false
    @State private var confirmRemove = false
    @State private var ssh = false

    private var member: Muster_V1_MemberView? {
        vm.network.members.first { $0.deviceID == vm.selectedDevice }
    }

    var body: some View {
        if let member {
            List {
                Section {
                    LabeledContent("Name", value: member.name)
                    if vm.deviceActions.canRename {
                        Button("Rename device…") {
                            renameText = member.name
                            renameTarget = member.deviceID
                        }
                    }
                    LabeledContent("Kind", value: member.kind)
                    LabeledContent("Role", value: member.role)
                    if !member.vip.isEmpty { LabeledContent("Virtual IP", value: member.vip) }
                    LabeledContent("Fingerprint") {
                        Text(member.fingerprint).font(.system(.body, design: .monospaced))
                    }
                    if !member.link.isEmpty {
                        LabeledContent("Link", value: member.link)
                    }
                    // From the link heartbeat; empty until the device reports it.
                    LabeledContent("Version", value: member.version.isEmpty ? String(localized: "not reported") : member.version)
                    LabeledContent("Commit") {
                        Text(member.commit.isEmpty ? String(localized: "not reported") : member.commit).font(.system(.body, design: .monospaced))
                    }
                }
                let lockedUse = vm.deviceLockedUse.first(where: { $0.deviceID == member.deviceID })
                let mask = vm.deviceBlackout.first(where: { $0.deviceID == member.deviceID })
                if lockedUse != nil || mask != nil {
                    Section(mask == nil ? "Locked Use" : "Locked Use · 强制遮罩") {
                        DeviceControlTiles(core: core, lockedUse: lockedUse, mask: mask)
                    }
                }
                if vm.selectedDeviceHasServices {
                    Section("Use") {
                        Button { core.openBrowser(device: member.deviceID) } label: { Label("Chrome browser", systemImage: "globe") }
                        Button { core.openAgents() } label: { Label("Agent sessions", systemImage: "bubble.left.and.text.bubble.right") }
                        Button { core.openTerminals() } label: { Label("Terminals", systemImage: "terminal") }
                        if vm.deviceActions.canCover {
                            Button { core.setCover(true, device: member.deviceID) } label: { Label("Cover its screen", systemImage: "rectangle.fill") }
                            Button { core.setCover(false, device: member.deviceID) } label: { Label("Uncover its screen", systemImage: "rectangle") }
                        }
                        if vm.deviceActions.canSsh {
                            Button { ssh = true } label: { Label("SSH", systemImage: "lock.shield") }
                        }
                    }
                }
                if vm.deviceActions.canShareDesktop || vm.deviceActions.desktopSessionOpen {
                    Section("Access to this Mac’s desktop") {
                        if vm.deviceActions.desktopSessionOpen {
                            Text(vm.deviceActions.desktopSessionText)
                            Button("Stop sharing") { core.stopSharingDesktop(with: member.deviceID) }
                        } else {
                            LabeledContent("Effective access", value: member.desktopAccess == .mouse ? String(localized: "View and control") : member.desktopAccess == .view ? String(localized: "View only") : String(localized: "Off"))
                            Text("Manage incoming desktop permissions in Settings → Access to this device.")
                        }
                    }
                }
                if vm.hasDeviceAccess && vm.deviceActions.showAccess {
                    Section("Access to other devices") {
                        ForEach(vm.deviceAccess.sections, id: \.id) { section in
                            LabeledContent(section.title, value: section.summary)
                        }
                        if vm.deviceActions.canEditAccess {
                            Button("Change…") { editingScopes = true }
                        }
                    }
                }
                if vm.deviceActions.hasPresenceEnrolled {
                    Section("Presence key") {
                        LabeledContent("Enrollment", value: vm.deviceActions.presenceEnrolled ? String(localized: "Enrolled") : String(localized: "Available to enroll"))
                        Button("Enroll current key") { core.setMemberPresence(member.deviceID, revoke: false) }
                        Button("Enroll and grant locked control") {
                            core.setMemberPresence(member.deviceID, revoke: false, grantLockedControl: true)
                        }
                        if vm.deviceActions.presenceEnrolled {
                            Button("Revoke enrollment", role: .destructive) {
                                core.setMemberPresence(member.deviceID, revoke: true)
                            }
                        }
                    }
                }
                if vm.deviceActions.canRemove {
                    Section {
                        Button("Remove from the network", role: .destructive) { confirmRemove = true }
                    }
                }
            }
            .navigationTitle(member.name)
            .alert("Rename device", isPresented: Binding(
                get: { renameTarget != nil },
                set: { if !$0 { renameTarget = nil } }
            ), presenting: renameTarget) { id in
                TextField("Device name", text: $renameText)
                Button("Save") { core.renameDevice(id, name: renameText) }
                Button("Cancel", role: .cancel) {}
            }
            .sheet(isPresented: $editingScopes) {
                AccessEditorSheet(title: String(localized: "Access for \(member.name)"), access: vm.deviceAccess, memberRole: member.role) { scopes, role, clearPorts in
                    core.setScopes(device: member.deviceID, scopes: scopes, role: role, clearSavedPortRules: clearPorts)
                }
            }
            .sheet(isPresented: $ssh) {
                SshSheet { user, port in core.openSsh(port: port, user: user, cols: 80, rows: 24) }
            }
            .confirmationDialog("Remove \(member.name)?", isPresented: $confirmRemove, titleVisibility: .visible) {
                Button("Remove", role: .destructive) { core.removeDevice(member.deviceID) }
            } message: {
                Text("Its links close within two seconds and it cannot rejoin without a new invite.")
            }
        } else {
            ContentUnavailableView("No such device", systemImage: "questionmark.circle")
        }
    }
}

struct SshSheet: View {
    let open: (String, UInt32) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var user = NSUserName()
    @State private var port = "22"

    var body: some View {
        NavigationStack {
            Form {
                #if os(iOS)
                MusterTextField(String(localized: "User"), text: $user, monospace: true)
                MusterTextField(String(localized: "Port"), text: $port, monospace: true)
                #else
                TextField("User", text: $user).autocorrectionDisabled()
                TextField("Port", text: $port)
                #endif
                Text("Signs in with this phone's device key. Configure the Muster SSH login command on the target and grant this phone access to TCP 22.")
                    .font(.footnote).foregroundStyle(.secondary)
            }
            .groupedForm()
            .navigationTitle("SSH")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Connect") { open(user, UInt32(port) ?? 22); dismiss() }.disabled(user.isEmpty)
                }
            }
        }
        #if os(macOS)
        .frame(minWidth: 360, minHeight: 200)
        #endif
    }
}

struct SettingsView: View {
    let core: MusterCore
    let vm: ViewModel
    @ObservedObject var model: MusterModel
    @State private var policy = Muster_V1_Policy()
    @State private var newPort = ""
    @State private var loaded = false
    @State private var deciding: Muster_V1_PendingJoin?
    @State private var renameTarget: String?
    @State private var renameText = ""
    #if os(iOS)
    @ObservedObject private var keyboardPrefs = KeyboardPrefs.shared
    #endif

    #if os(macOS)
    @State private var orcaInstalled = false
    #endif
    @State private var newBundle = ""
    /// The page shown; Rust holds it (archived ADR 0438 §1).
    @State private var navigation = SettingsNavigation()
    /// A button's Rust confirmation, shown as an alert (archived ADR 0438 §3).
    @State private var confirmation: SettingsConfirmation?

    /// Raises the main window for a sent button that asks it (archived ADR 0437 §2).
    @Environment(\.presentAction) private var presentAction

    /// What the Settings pages send.
    private var actions: SettingsActions {
        SettingsActions(send: { [core] in core.send($0) }, present: { confirmation = $0 }, raise: presentAction)
    }

    private var visibleCategories: [SettingsCategory] { SettingsCategory.visible(vm) }

    /// A choice in the sidebar, or Back on iOS: shown at once, and sent so
    /// Rust holds the page.
    private func choose(_ category: SettingsCategory?) {
        actions.open(navigation.choose(category))
    }

    private func categoryRow(_ group: SettingsCategory) -> some View {
        Label {
            Text(group.title)
        } icon: {
            SettingsIcon(systemImage: group.icon, tint: group.tint)
        }
        .accessibilityIdentifier("settings-category-\(group)")
    }

    private var categoryList: some View {
        #if os(macOS)
        List(selection: Binding(get: { navigation.shown(in: visibleCategories) }, set: { choose($0) })) {
            ForEach(visibleCategories, id: \.self) { group in
                categoryRow(group).tag(group)
            }
        }
        .listStyle(.sidebar)
        #else
        List {
            Section {
                Button { choose(.general) } label: {
                    HStack {
                        SettingsAppCard(device: vm.self_p)
                        Image(systemName: "chevron.right").font(.caption).foregroundStyle(.tertiary)
                    }.contentShape(Rectangle())
                }.buttonStyle(.plain)
            }
            Section {
                ForEach(visibleCategories, id: \.self) { group in
                    Button { choose(group) } label: {
                        HStack {
                            categoryRow(group)
                            Spacer()
                            Image(systemName: "chevron.right").font(.caption).foregroundStyle(.tertiary)
                        }.contentShape(Rectangle())
                    }.buttonStyle(.plain)
                }
            }
        }
        #endif
    }

    private func settingsDetail(_ group: SettingsCategory) -> some View {
        Form {
            switch group {
            case .general: generalSettings
            case .providers:
                GatewaySettings(core: core, view: vm.gateway, voice: vm.voiceInput, ax: vm.axAgent, providersOnly: true)
            case .agent:
                if vm.hasTranslationPreferences {
                    translationSettings
                }
                if !vm.embedded {
                    GatewaySettings(core: core, view: vm.gateway, voice: vm.voiceInput, ax: vm.axAgent)
                }
            case .members: membersSettings
            case .sharing: sharingSettings
            case .device: deviceSettings
            case .sharedMacs: sharedMacsSettings
            case .appearance: appearanceSettings
            case .displays: displaysSettings
            case .integrations: integrationsSettings
            case .fileProtection: FileProtectionSettings(core: core, view: vm.fileGuard)
            }
        }
        .groupedForm()
        .navigationTitle(group.title)
    }

    private func workStyle(_ title: LocalizedStringKey, completed: Bool,
                           selection: Muster_App_WorkDisplay.Style) -> some View {
        Picker(title, selection: Binding(get: { selection }, set: { style in
            core.send(.setWorkDisplay(.with {
                $0.completed = completed
                $0.style = style
            }))
        })) {
            if completed {
                Text("One-line summary").tag(Muster_App_WorkDisplay.Style.oneLine)
                Text("Issue history").tag(Muster_App_WorkDisplay.Style.issues)
                Text("Changes and checks").tag(Muster_App_WorkDisplay.Style.changesAndChecks)
            } else {
                Text("Latest step only").tag(Muster_App_WorkDisplay.Style.latestStep)
                Text("Issues only").tag(Muster_App_WorkDisplay.Style.issues)
                Text("Step list").tag(Muster_App_WorkDisplay.Style.stepList)
            }
            Text("Show all steps").tag(Muster_App_WorkDisplay.Style.showAll)
            Text("By message type").tag(Muster_App_WorkDisplay.Style.collapseCommands)
            Text("Final output only").tag(Muster_App_WorkDisplay.Style.finalOnly)
        }
        .pickerStyle(.menu)
        .accessibilityIdentifier(completed ? "worked-style" : "working-style")
    }

    @ViewBuilder
    private var generalSettings: some View {
        Section {
            SettingsAppCard(device: vm.self_p)
        }
        if vm.desktopUpdate.supported {
            SettingsUpdateSection(core: core, update: vm.desktopUpdate)
        }
        LanguageSettings(core: core)
        RelaySection(core: core, vm: vm)
        if !vm.gateway.supported {
            VoiceInputSettings(core: core, status: vm.voiceInput)
        }
        #if os(iOS)
        Section {
            Toggle("Muster 内置键盘", isOn: Binding(get: { !keyboardPrefs.systemKeyboard }, set: { keyboardPrefs.systemKeyboard = !$0 }))
            Toggle("终端和远程桌面使用内置键盘", isOn: Binding(get: { !keyboardPrefs.terminalSystemKeyboard }, set: { keyboardPrefs.terminalSystemKeyboard = !$0 }))
        } header: {
            Text("Keyboard")
        } footer: {
            Text("支持拼音、英文、数字和符号。会话输入框旁的键盘按钮也可以直接切换并打开键盘。普通输入默认使用系统键盘；终端和远程桌面默认使用内置键盘，提供 Esc、功能键、Ctrl、Alt、复制粘贴和方向键。宽屏显示 MacBook 布局。")
        }
        #endif
        #if os(iOS)
        Section {
            NavigationLink("性能监控") { PerformanceMonitorView(core: core, devices: vm.serviceDevices) }
        }
        #endif
        Section {
            Button { core.reportOpen() } label: { Label("Report a problem…", systemImage: "exclamationmark.bubble") }
                .accessibilityIdentifier("settings-report-problem")
        } footer: {
            Text("Publishes a Mac's logs and the sessions you choose, redacted on that Mac, as an issue in your private reports repository. You review every file first.")
        }
        Section {
            LabeledContent("许可证", value: "Apache-2.0")
            NavigationLink {
                AcknowledgementsView()
            } label: {
                Label("开源致谢", systemImage: "heart.text.square")
            }
            .accessibilityIdentifier("settings-open-acknowledgements")
        } header: {
            Text("关于")
        }
    }

    @ViewBuilder
    private var membersSettings: some View {
        Section("Network devices") {
            if !vm.network.accessMode.isEmpty {
                if vm.canInvite {
                    Picker("Network access mode", selection: Binding(
                        get: { vm.network.accessMode },
                        set: { core.setNetworkAccessMode($0) }
                    )) {
                        Text("Basic").tag("basic")
                        Text("Advanced").tag("advanced")
                    }
                } else {
                    LabeledContent("Network access mode", value: vm.network.accessMode.capitalized)
                }
            }
            ForEach(vm.pending, id: \.deviceID) { join in
                VStack(alignment: .leading, spacing: 6) {
                    Label("\(join.name) wants to join", systemImage: "person.badge.plus").font(.headline)
                    Text("\(join.kind) · \(join.fingerprint)").font(.caption.monospaced()).foregroundStyle(.secondary)
                    HStack {
                        Button("Approve…") { deciding = join }.buttonStyle(.borderedProminent)
                        Button("Reject", role: .destructive) { core.decideJoin(device: join.deviceID, approve: false, reason: "rejected") }
                            .buttonStyle(.bordered)
                    }
                }
                .padding(.vertical, 4)
            }
            ForEach(vm.network.members, id: \.deviceID) { member in
                HStack {
                    Button { core.selectDevice(member.deviceID) } label: {
                        MemberRow(member: member)
                    }.buttonStyle(.plain)
                    if vm.canRenameDevices {
                        Button {
                            renameText = member.name
                            renameTarget = member.deviceID
                        } label: {
                            Label("Rename device…", systemImage: "pencil")
                        }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .help("Rename device…")
                    }
                }
                let lockedUse = vm.deviceLockedUse.first(where: { $0.deviceID == member.deviceID })
                let mask = vm.deviceBlackout.first(where: { $0.deviceID == member.deviceID })
                if lockedUse != nil || mask != nil {
                    DeviceControlTiles(core: core, lockedUse: lockedUse, mask: mask)
                }
            }
            if vm.canInvite {
                Button { core.showInvite() } label: { Label("Invite device", systemImage: "qrcode") }
            }
        }
        .alert("Rename device", isPresented: Binding(
            get: { renameTarget != nil },
            set: { if !$0 { renameTarget = nil } }
        ), presenting: renameTarget) { id in
            TextField("Device name", text: $renameText)
            Button("Save") { core.renameDevice(id, name: renameText) }
                .disabled(renameText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            Button("Cancel", role: .cancel) {}
        }
        sharedMacsTile(showsAccess: false)
    }

    /// The one Shared Macs tile with Manage… (archived ADR 0438 §6), which on the
    /// Access page also mirrors each Mac's access to this Mac; a macOS
    /// desktop core only.
    @ViewBuilder
    private func sharedMacsTile(showsAccess: Bool) -> some View {
        #if os(macOS)
        if SharedMacsTile.shows(vm) {
            Section {
                SharedMacsTile(desk: vm.desk, actions: actions, showsAccess: showsAccess)
            }
        }
        #endif
    }

    #if os(macOS)
    /// The standing unlock (ADR 0004): after the delay locked and untouched,
    /// this Mac unlocks under the Locked Use cover until local input.
    @ViewBuilder
    private var standingUnlockSettings: some View {
        if policy.allowLockedControl {
            Toggle("Unlock under the cover when left locked", isOn: Binding(
                get: { policy.standing.enabled },
                set: { enabled in
                    policy.standing.enabled = enabled
                    if policy.standing.delaySeconds < 60 { policy.standing.delaySeconds = 60 }
                }
            ))
            .accessibilityIdentifier("settings-standing-unlock")
            if policy.standing.enabled {
                Stepper(value: Binding(
                    get: { max(1, Int(policy.standing.delaySeconds) / 60) },
                    set: { policy.standing.delaySeconds = UInt32($0 * 60) }
                ), in: 1...1440) {
                    Text("After \(max(1, Int(policy.standing.delaySeconds) / 60)) min locked with no input")
                }
                .accessibilityIdentifier("settings-standing-unlock-delay")
            }
            Text("Muster unlocks this Mac behind a black cover so members' tasks can run, and keeps it unlocked until someone uses it. A key, click or Touch ID press locks the screen again, then removes the cover.")
                .font(.footnote).foregroundStyle(.secondary)
        }
    }
    #endif

    @ViewBuilder
    private var sharingSettings: some View {
        if vm.localDeviceHasServices {
            Section("Chrome extension") {
                Button { core.openBrowser(device: vm.self_p.deviceID) } label: {
                    Label("Set up Muster Extension", systemImage: "puzzlepiece.extension")
                }
                Text("Install the extension, check its connection, and manage browser access.").font(.footnote).foregroundStyle(.secondary)
            }
            Section("What this device offers") {
                Toggle("Agent sessions", isOn: $policy.offerAgent)
                Toggle("Terminals", isOn: $policy.offerTerminal)
                Toggle("External task runtime", isOn: $policy.offerTasks)
                Toggle("Control while the screen is locked", isOn: $policy.allowLockedControl)
                #if os(macOS)
                standingUnlockSettings
                #endif
            }
        }
        if vm.localDeviceHasServices {
            LocalServiceGrantsView(
                policy: $policy,
                members: vm.network.members.filter { !$0.isSelf },
                agents: vm.applicationAccess.agents,
                advanced: vm.network.accessMode == "advanced"
            )
        }
        sharedMacsTile(showsAccess: true)
        #if os(macOS)
        if orcaInstalled && vm.hasApplicationAccess {
            Section {
                Toggle("Keep Orca CLI histories separate", isOn: Binding(
                    get: { vm.applicationAccess.orcaSeparateHistory },
                    set: { core.setOrcaSeparateHistory($0) }
                ))
                .accessibilityIdentifier("settings-orca-separate-history")
                Text("New Orca zsh terminals store Codex sessions in ~/.orca/codex and Claude Code sessions in ~/.orca/claude. Enabling adds a startup rule to ~/.zshrc. Existing terminals and history stay as they are.")
                    .font(.footnote).foregroundStyle(.secondary)
            }
        }
        #endif
        if vm.hasApplicationAccess {
            let choices = vm.applicationAccess.agents.filter { !$0.bundleID.isEmpty }
            let extraBundles = vm.applicationAccess.bundles.filter { bundle in
                !choices.contains { $0.bundleID == bundle }
            }
            Section {
                ForEach(choices, id: \.scope) { choice in
                    Toggle(choice.label, isOn: Binding(
                        get: { choice.enabled },
                        set: { core.editApplicationAccess(bundleID: choice.bundleID, enabled: $0) }
                    ))
                    .accessibilityIdentifier("agent-control-\(choice.scope)")
                }
                DisclosureGroup("Other application identifiers") {
                    ForEach(extraBundles, id: \.self) { bundle in
                        HStack {
                            Text(bundle)
                            Spacer()
                            Button("Remove") { core.editApplicationAccess(bundleID: bundle, enabled: false) }
                        }
                    }
                    HStack {
                        TextField("Application bundle identifier", text: $newBundle)
                        Button("Add") {
                            core.editApplicationAccess(bundleID: newBundle, enabled: true)
                            newBundle = ""
                        }
                    }
                }
            } header: {
                Text("Desktop Agent control")
            } footer: {
                Text("Authorized devices can control enabled apps when Agent sessions are on. To assign individual Agents, including CLI sessions, open Agents above. Choose Save policy to apply changes.")
            }
        }
        Section("Shared web origin") {
            TextField("https://example.org", text: Binding(
                get: { policy.hasWebWindow ? policy.webWindow.origin : "" },
                set: { value in
                    if value.isEmpty { policy.clearWebWindow() }
                    else { policy.webWindow.origin = value }
                }
            ))
            if policy.hasWebWindow { Button("Close web window") { policy.clearWebWindow() } }
        }
        if vm.network.accessMode == "basic" && !policy.openPorts.isEmpty {
            Section("Saved port rules") {
                Button("Clear saved port rules", role: .destructive) { policy.openPorts.removeAll() }
            }
        }
        if vm.network.accessMode == "advanced" {
            Section("Open ports") {
                ForEach(policy.openPorts, id: \.self) { port in
                    Text(port).font(.system(.body, design: .monospaced))
                }
                .onDelete { policy.openPorts.remove(atOffsets: $0) }
                HStack {
                #if os(iOS)
                    MusterTextField("tcp/22", text: $newPort, monospace: true)
                #else
                    TextField("tcp/22", text: $newPort).autocorrectionDisabled()
                #endif
                    Button("Add") {
                        let trimmed = newPort.trimmingCharacters(in: .whitespaces)
                        if !trimmed.isEmpty && !policy.openPorts.contains(trimmed) { policy.openPorts.append(trimmed) }
                        newPort = ""
                    }
                }
            }
        }
        Section {
            Button("Save policy") { core.setPolicy(policy) }
                .disabled(!vm.hasPolicy || (!AccessPolicyDraft.edited(policy, saved: vm.policy) && !vm.applicationAccess.changed))
        }
    }

    @ViewBuilder
    private var deviceSettings: some View {
        #if os(macOS)
        Section {
            Toggle("操作锁屏 Mac 前验证身份", isOn: Binding(
                get: { vm.requireLockedUseAuth },
                set: { core.setRequireLockedUseAuth($0) }
            ))
        } header: {
            Text("锁屏操作")
        } footer: {
            Text("开启后，从本机发起新的锁屏操作时，需要使用触控 ID 或密码确认。")
        }
        #endif
        Section("This device") {
            LabeledContent("Name", value: vm.self_p.name)
            LabeledContent("Fingerprint") { Text(vm.self_p.fingerprint).font(.system(.body, design: .monospaced)) }
            LabeledContent("Key", value: vm.self_p.keyLabel)
            LabeledContent("Relay", value: vm.self_p.relay.isEmpty ? vm.self_p.state.relay : "\(vm.self_p.relay) · \(vm.self_p.state.relay)")
            if !vm.self_p.state.accessibility.isEmpty {
                LabeledContent("Accessibility") {
                    HStack {
                        Text(vm.self_p.state.accessibility == "granted" ? "granted" : "not granted")
                            .foregroundStyle(vm.self_p.state.accessibility == "granted" ? Color.secondary : Color.orange)
                        if vm.self_p.state.accessibility != "granted" {
                            Button("Grant…") { core.requestAccessibility() }
                        }
                    }
                }
                if vm.self_p.state.accessibility != "granted" {
                    Text("Needed for remote desktop mouse control and to operate Codex and Claude desktop sessions. Enable musterd under System Settings › Privacy & Security › Accessibility on this Mac. Locked Use requires this permission too.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            }
            if !vm.self_p.state.screenRecording.isEmpty {
                LabeledContent("Screen Recording") {
                    HStack {
                        Text(vm.self_p.state.screenRecording == "granted" ? "granted" : "not granted")
                            .foregroundStyle(vm.self_p.state.screenRecording == "granted" ? Color.secondary : Color.orange)
                        if vm.self_p.state.screenRecording != "granted" {
                            Button("Grant…") { core.requestScreenRecording() }
                        }
                    }
                }
                if vm.self_p.state.screenRecording != "granted" {
                    Text("Needed to share this desktop and to look at an app window when a native send fails. Enable Muster under System Settings › Privacy & Security › Screen Recording on this Mac.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            }
            #if os(macOS)
            if !vm.embedded {
                LabeledContent("Locked Use", value: vm.desktopSetup.pluginReady ? String(localized: "已安装并验证") : String(localized: "需要设置"))
                if !vm.desktopSetup.ready {
                    Button("完成 Mac 授权与安装…") { core.desktopSetup(.show) }
                    Text(vm.desktopSetup.pluginMessage).font(.footnote).foregroundStyle(.secondary)
                }
                if vm.terminals.hasAuthorization {
                    LabeledContent(vm.terminals.authorization.app,
                                   value: vm.terminals.authorization.ready ? String(localized: "自动化已授权") : String(localized: "在终端页面授权"))
                }
            }
            #endif
            LabeledContent("Screen", value: vm.self_p.state.locked ? String(localized: "locked") : (vm.self_p.state.covered ? String(localized: "covered") : String(localized: "unlocked")))
            #if os(macOS)
            if !vm.embedded {
                Button(vm.self_p.state.covered ? "Uncover the screen…" : "Cover the screen (⌃⌥⌘L)") {
                    core.setCover(!vm.self_p.state.covered)
                }
                Text("The cover blacks out every display and keeps the Mac awake while its apps stay reachable from your other devices; dropping it asks for Touch ID or your password.")
                    .font(.footnote).foregroundStyle(.secondary)
            }
            #endif
            if vm.embedded, let line = core.sshPublicKeyLine() {
                VStack(alignment: .leading) {
                    Text("SSH public key").font(.subheadline)
                    Text(line).font(.system(.caption2, design: .monospaced)).textSelection(.enabled).lineLimit(3)
                    Button("Copy") { copyToPasteboard(line) }
                }
            }
        }
    }

    /// Settings › Shared Macs (archived ADR 0438 §2); a macOS desktop core only.
    @ViewBuilder
    private var sharedMacsSettings: some View {
        #if os(macOS)
        SharedMacsSettings(desk: vm.desk, actions: actions)
        #endif
    }

    private func rowStyle(_ label: LocalizedStringKey,
                          _ field: WritableKeyPath<Muster_App_WorkDisplay.Rows, Muster_App_WorkDisplay.Presentation>) -> some View {
        Picker(label, selection: Binding(get: { vm.workDisplay.rows[keyPath: field] }, set: { value in
            var rows = vm.workDisplay.rows
            rows[keyPath: field] = value
            core.send(.setWorkDisplay(.with { $0.rows = rows }))
        })) {
            Text("Direct").tag(Muster_App_WorkDisplay.Presentation.direct)
            Text("Expanded").tag(Muster_App_WorkDisplay.Presentation.expanded)
            Text("Collapsed").tag(Muster_App_WorkDisplay.Presentation.collapsed)
        }
    }

    private func mergeBinding<Value>(_ field: WritableKeyPath<Muster_App_WorkDisplay.Merging, Value>) -> Binding<Value> {
        Binding(get: { vm.workDisplay.rows.merging[keyPath: field] }, set: { value in
            var rows = vm.workDisplay.rows
            rows.merging[keyPath: field] = value
            core.send(.setWorkDisplay(.with { $0.rows = rows }))
        })
    }

    private func mergeStyle(_ label: LocalizedStringKey,
                            _ field: WritableKeyPath<Muster_App_WorkDisplay.Merging, Muster_App_WorkDisplay.Merge>,
                            tool: Bool = false) -> some View {
        Picker(label, selection: mergeBinding(field)) {
            Text("Keep separate").tag(Muster_App_WorkDisplay.Merge.separate)
            if tool { Text("Same type").tag(Muster_App_WorkDisplay.Merge.sameType) }
            ForEach(vm.workDisplay.groups.filter { !$0.inactive }, id: \.id) { group in
                Text(verbatim: group.label).tag(group.id)
            }
        }
    }

    private func translationPreference<Value>(_ key: WritableKeyPath<Muster_App_TranslationPreferences, Value>) -> Binding<Value> {
        Binding(get: { vm.translationPreferences[keyPath: key] }, set: { value in
            var preferences = vm.translationPreferences
            preferences[keyPath: key] = value
            core.send(.translationPreferences(preferences))
        })
    }

    private typealias Excluded = Muster_App_TranslationPreferences.ExcludedLanguage

    private var translationSettings: some View {
        Section {
            Picker("Translation engine", selection: translationPreference(\.onDevice)) {
                Text("Remote gateway").tag(false)
                if #available(iOS 18, macOS 15, *) {
                    Text("Apple on-device").tag(true)
                }
            }
            Picker("Never translate", selection: translationPreference(\.excludedLanguage)) {
                Text("Same as target").tag(Excluded.sameAsTarget)
                Text("Chinese").tag(Excluded.chinese)
                Text("English").tag(Excluded.english)
                Text("Japanese").tag(Excluded.japanese)
                Text("Korean").tag(Excluded.korean)
            }
            Picker("Reply and reasoning target", selection: translationPreference(\.replyToEnglish)) {
                Text("Simplified Chinese").tag(false)
                Text("English").tag(true)
            }
            Picker("Draft target", selection: translationPreference(\.draftToChinese)) {
                Text("English").tag(false)
                Text("Simplified Chinese").tag(true)
            }
            Picker("Show translations", selection: translationPreference(\.translationOnly)) {
                Text("Original and translation").tag(false)
                Text("Translation only").tag(true)
            }
        } header: {
            Text("Translation")
        } footer: {
            Text("The exclusion applies only to replies and reasoning. Text already in the target language stays unchanged.")
            if vm.translationPreferences.onDevice {
                Text("Apple translates on this device. You may need to download English and Chinese. Translations are not saved.")
            } else {
                Text("Uses the host’s translation gateway and encrypted translation cache. Turn on Auto-translate in the conversation.")
            }
        }
    }

    @ViewBuilder
    private var appearanceSettings: some View {
        Section {
            ConversationStylePicker()
            ConversationRenderingPicker()
            if vm.hasWorkDisplay {
                workStyle("Working", completed: false, selection: vm.workDisplay.working)
                workStyle("Worked", completed: true, selection: vm.workDisplay.worked)
            }
        } header: {
            Text("Appearance")
        } footer: {
            Text("Conversation style, and whether messages show rendered Markdown and Mermaid diagrams or their raw text. Both are local display preferences: they do not select an agent or change authorization.")
        }
        if vm.workDisplay.hasRows {
            Section {
                rowStyle("User messages", \.prompts)
                rowStyle("Assistant messages", \.replies)
                rowStyle("Reasoning", \.reasoning)
                rowStyle("Commands", \.commands)
                rowStyle("Searches", \.searches)
                rowStyle("File reads", \.reads)
                rowStyle("Other tool calls", \.tools)
            } header: {
                Text("Message display")
            } footer: {
                Text("Direct shows the content without a heading. Expanded and Collapsed add a heading you can click. Choose By message type to open turns with these defaults.")
            }
        }
        if vm.workDisplay.rows.hasMerging {
            Section {
                mergeStyle("Reasoning", \.reasoning)
                mergeStyle("Assistant updates", \.updates)
                mergeStyle("Commands", \.commands, tool: true)
                mergeStyle("Searches", \.searches, tool: true)
                mergeStyle("File reads", \.reads, tool: true)
                mergeStyle("Other tool calls", \.tools, tool: true)
                Toggle("Open merged groups by default", isOn: mergeBinding(\.expanded))
            } header: {
                Text("Merge messages")
            } footer: {
                Text("Assign types to the same group to share a heading. Only consecutive steps in one turn merge. Prompts, final answers and approvals stay separate.")
            }
            MergeGroupSettings(core: core, model: model, groups: vm.workDisplay.groups)
        }
        #if os(iOS)
        Section {
            LayoutPicker()
        } header: {
            Text("页面布局")
        } footer: {
            Text("上下布局将内容与输入区分开；左右分栏需要足够宽度，窄屏自动使用单页。iPhone 的自动模式使用单页。")
        }
        #endif
    }

    @ViewBuilder
    private var displaysSettings: some View {
        #if os(macOS)
        if vm.monitors.supported {
            DisplaysSettings(monitors: vm.monitors, actions: actions)
        }
        #endif
    }

    @ViewBuilder
    private var integrationsSettings: some View {
        if vm.multica.supported && !vm.embedded {
            MulticaSettings(core: core, status: vm.multica)
        }
    }

    var body: some View {
        Group {
            #if os(macOS)
            HStack(spacing: 0) {
                categoryList.frame(minWidth: 190, idealWidth: 210, maxWidth: 240)
                Divider()
                settingsDetail(navigation.shown(in: visibleCategories))
            }
            // The arrangement sheet over Shared Macs while the draft is open.
            // Arrange… on the page asks Rust for the draft and the page, so
            // the sheet follows Rust's answer (archived ADR 0438 §5).
            .arrangementSheet(vm.desk, on: navigation.shown(in: visibleCategories), send: { [core] in core.send($0) })
            #else
            if let category = navigation.pushed(in: visibleCategories) {
                settingsDetail(category)
                    .navigationBarBackButtonHidden()
                    .toolbar {
                        ToolbarItem(placement: .topBarLeading) {
                            Button { choose(nil) } label: { Label("Settings", systemImage: "chevron.left") }
                        }
                    }
            } else {
                categoryList
            }
            #endif
        }
        .navigationTitle(settingsTitle)
        .settingsConfirmation($confirmation, actions: actions)
        .sheet(item: $deciding) { join in
            AccessEditorSheet(title: String(localized: "Approve \(join.name)"), access: vm.joinAccess) { scopes, _, _ in
                core.decideJoin(device: join.deviceID, approve: true, scopes: scopes)
            }
        }
        .onAppear {
            if !loaded { policy = vm.policy; loaded = true }
        }
        #if os(macOS)
        .task(id: vm.applicationAccess.orcaBundleID) {
            let id = vm.applicationAccess.orcaBundleID
            if !id.isEmpty, let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: id) {
                orcaInstalled = FileManager.default.fileExists(atPath: url.path)
            } else {
                orcaInstalled = false
            }
        }
        #endif
        // A sharing change keeps the Access draft's edits (archived ADR 0438 §6).
        .onChange(of: vm.policy) { old, new in policy = AccessPolicyDraft.next(policy, old: old, new: new) }
        // Rust's page, once per id (archived ADR 0436 §9); also when Settings appears,
        // so it reopens on the page last shown.
        .onChange(of: vm.settingsSection, initial: true) { _, target in navigation.apply(target) }
    }

    private var settingsTitle: String {
        navigation.pushed(in: visibleCategories)?.title ?? String(localized: "Settings")
    }
}
#endif

#if canImport(SwiftUI)
/// Locked Use and the forced mask side by side under a Mac (ADR 0004). Both
/// rows are Rust projections; a phone sees the mask, a desktop only Locked Use.
struct DeviceControlTiles: View {
    let core: MusterCore
    let lockedUse: Muster_App_DeviceLockedUseView?
    let mask: Muster_App_DeviceBlackoutView?
    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            if let control = lockedUse {
                DeviceControlTile(
                    title: String(localized: "Locked Use"), systemImage: "lock.shield", status: control.status,
                    on: control.on, enabled: control.enabled, busy: control.busy,
                    identifier: "device-locked-use-\(control.deviceID)",
                    set: { core.setDeviceLockedUse($0, device: control.deviceID) }
                )
            }
            if let control = mask {
                DeviceControlTile(
                    title: String(localized: "强制遮罩"), systemImage: "rectangle.inset.filled", status: control.status,
                    on: control.on, enabled: control.enabled, busy: control.busy,
                    identifier: "device-blackout-\(control.deviceID)",
                    set: { core.setBlackout($0, device: control.deviceID) }
                )
            }
        }
        .padding(.vertical, 2)
    }
}

private struct DeviceControlTile: View {
    let title: String
    let systemImage: String
    let status: String
    let on: Bool
    let enabled: Bool
    let busy: Bool
    let identifier: String
    let set: (Bool) -> Void
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Image(systemName: systemImage)
                    .foregroundStyle(on ? Color.accentColor : .secondary)
                Text(title)
                    .font(.subheadline.weight(.semibold))
                    .lineLimit(1)
                    .minimumScaleFactor(0.75)
                Spacer(minLength: 4)
                if busy {
                    ProgressView().controlSize(.small)
                }
                Toggle(title, isOn: Binding(get: { on }, set: set))
                    .labelsHidden()
                    .disabled(!enabled)
                    .accessibilityHint(status)
                    .accessibilityIdentifier(identifier)
            }
            Text(status)
                .font(.caption2)
                .foregroundStyle(.secondary)
                .lineLimit(3)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    }
}
#endif
