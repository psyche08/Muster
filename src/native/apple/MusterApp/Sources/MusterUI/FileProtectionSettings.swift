#if canImport(SwiftUI)
import MusterCore
import SwiftUI
import UniformTypeIdentifiers
#if os(macOS)
import AppKit
import Security
#endif

/// Settings › 文件保护 (ADR 0023, macOS only): the Endpoint Security system
/// extension and its rules. It renders FileGuardView and sends intents;
/// Shared Rust owns the state machine, validates every rule and decides what
/// the adapter's facts mean.
struct FileProtectionSettings: View {
    let core: MusterCore
    let view: Muster_App_FileGuardView
    @State private var importing = false
    /// The record groups the owner opened, by key; every group starts folded.
    @State private var openGroups: Set<String> = []

    /// Desktop macOS only: hidden in the embedded build and on iOS, where the
    /// core projects no FileGuardView.
    static func shows(_ vm: ViewModel) -> Bool {
        #if os(macOS)
        vm.hasFileGuard && vm.fileGuard.visible && !vm.embedded
        #else
        false
        #endif
    }

    var body: some View {
        Section {
            LabeledContent("状态") {
                HStack(spacing: 6) {
                    if view.busy || view.state == .checking { ProgressView().controlSize(.small) }
                    Text(view.status).foregroundStyle(statusColor)
                }
            }
            .accessibilityIdentifier("fileguard-status")
            if !view.detail.isEmpty {
                Text(view.detail).font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
            }
            HStack {
                // The rules as a configuration profile the extension reads
                // (ADR 0023), before the extension itself:
                // offered once there is a rule that stops something.
                if view.showsRules {
                    Button(view.installProfileLabel) { core.fileGuard(.installProfile) }
                        .disabled(!view.canInstallProfile)
                        .accessibilityIdentifier("fileguard-install-profile")
                }
                if view.canInstall {
                    Button(view.installLabel) { core.fileGuard(.install) }
                        .accessibilityIdentifier("fileguard-install")
                }
                if !view.settingsLabel.isEmpty {
                    Button(view.settingsLabel) { core.fileGuard(.openSettings) }
                }
                if view.canUninstall {
                    Button("卸载扩展", role: .destructive) { core.fileGuard(.uninstall) }
                        .accessibilityIdentifier("fileguard-uninstall")
                }
                Button("刷新") { core.fileGuard(.refresh) }.disabled(view.busy)
            }
            // For a Mac an MDM server manages (ADR 0023): saved, not opened.
            if view.canExportAccessProfile {
                Button("导出 MDM 描述文件") { core.fileGuard(.exportAccessProfile) }
                    .accessibilityIdentifier("fileguard-export-access-profile")
            }
            if !view.message.isEmpty {
                Text(view.message).font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                    .accessibilityIdentifier("fileguard-message")
            }
        } header: {
            Text("文件保护扩展")
        } footer: {
            Text("Endpoint Security 系统扩展在系统层面拦截对受保护路径的修改，包括以你的身份或 root 运行的程序。它只保护这里列出的路径；规则保存在扩展自己的 root 目录里。灵感来自 Santa。")
        }
        .onAppear { core.fileGuard(.refresh) }
        if view.showsRules {
            rules
        }
        if !view.eventGroups.isEmpty {
            events
        }
    }

    private var statusColor: Color {
        switch view.state {
        case .active: .secondary
        case .error, .needsFullDiskAccess, .awaitingApproval, .rebootRequired: .orange
        default: .secondary
        }
    }

    @ViewBuilder
    private var rules: some View {
        Section {
            if view.rules.isEmpty {
                Text("还没有策略。").foregroundStyle(.secondary)
            }
            ForEach(view.rules, id: \.id) { policy in
                HStack(alignment: .firstTextBaseline) {
                    Image(systemName: policy.enabled ? "checkmark.shield.fill" : "shield.slash")
                        .foregroundStyle(policy.enabled ? Color.accentColor : Color.secondary)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(policy.title).font(.body.weight(.medium)).textSelection(.enabled)
                        if !policy.name.isEmpty || policy.paths.count > 1 {
                            Text(policy.paths.map(\.path).joined(separator: "\n"))
                                .font(.caption.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
                        }
                        Text(policy.summary).font(.caption).foregroundStyle(.secondary)
                        if !policy.note.isEmpty {
                            Text(policy.note).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    Spacer()
                    Button("编辑") { core.fileGuard(.edit, ruleID: policy.id) }.disabled(!view.canEdit)
                    Button("删除", role: .destructive) { core.fileGuard(.remove, ruleID: policy.id) }
                        .disabled(!view.canEdit)
                }
            }
            HStack {
                Button("添加策略") { core.fileGuard(.edit) }
                    .disabled(!view.canEdit)
                    .accessibilityIdentifier("fileguard-add")
                // MSanta's policy (ADR 0023): from this Mac, or a file.
                if !view.importLocalLabel.isEmpty {
                    Button(view.importLocalLabel) { core.fileGuard(.import) }
                        .accessibilityIdentifier("fileguard-import-local")
                }
                Button("导入策略文件…") { importing = true }
                    .disabled(!view.canEdit)
                    .accessibilityIdentifier("fileguard-import")
                // The rules shown, for a site build to carry (ADR 0023).
                Button("导出策略") { core.fileGuard(.exportPolicy) }
                    .disabled(!view.canExportPolicy)
                    .accessibilityIdentifier("fileguard-export-policy")
                Spacer()
                if view.dirty {
                    Button("放弃修改") { core.fileGuard(.discard) }
                }
                if view.state == .active {
                    Button("应用") { core.fileGuard(.apply) }
                        .disabled(!view.canApply)
                        .keyboardShortcut(.defaultAction)
                        .accessibilityIdentifier("fileguard-apply")
                }
            }
        } header: {
            Text("文件访问策略")
        } footer: {
            if view.state != .active {
                Text("扩展还没有运行：这些规则经描述文件生效。先安装描述文件，再安装扩展。")
            } else {
                Text(view.dirty ? "有尚未应用的修改：点“应用”后扩展才会按新规则执行。" : "修改规则后点“应用”，扩展校验并保存后立即生效。")
            }
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.json]) { result in
            guard case let .success(url) = result else { return }
            let scoped = url.startAccessingSecurityScopedResource()
            defer { if scoped { url.stopAccessingSecurityScopedResource() } }
            // Shared Rust reads it and says what it could not use.
            core.fileGuard(.import, data: (try? Data(contentsOf: url)) ?? Data())
        }
        .sheet(isPresented: Binding(
            get: { view.hasEditor },
            set: { shown in if !shown { core.fileGuard(.cancelEdit) } }
        )) {
            FileGuardPolicyEditor(core: core, view: view)
        }
    }

    /// One folded line per program, opened like a run of tool calls in a
    /// conversation: the core groups and counts, the page only folds.
    private var events: some View {
        Section("最近的拦截与记录") {
            ForEach(view.eventGroups, id: \.key) { group in
                FileGuardEventGroup(group: group, open: Binding(
                    get: { openGroups.contains(group.key) },
                    set: { open in
                        if open { openGroups.insert(group.key) } else { openGroups.remove(group.key) }
                    }
                ))
            }
        }
    }
}

/// A program's records: a line with its icon, name, counts and newest time
/// that opens to the program's identity and every record, newest first.
struct FileGuardEventGroup: View {
    let group: Muster_App_FileGuardEventGroupView
    @Binding var open: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Button {
                withAnimation(.easeInOut(duration: 0.15)) { open.toggle() }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "chevron.right")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(.secondary)
                        .rotationEffect(.degrees(open ? 90 : 0))
                        .frame(width: 12)
                    icon
                    Text(group.title).fontWeight(.medium).lineLimit(1)
                    Text(group.summary)
                        .foregroundStyle(group.denied ? Color.red : Color.secondary)
                        .lineLimit(1)
                    Spacer(minLength: 8)
                    Text(group.time).font(.caption).foregroundStyle(.secondary)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(Text(open ? "已展开" : "已收起"))
            .accessibilityIdentifier("fileguard-record-group")
            if open {
                records
                    .padding(.leading, 18)
                    .overlay(alignment: .leading) {
                        // The thread that ties the records to their program.
                        Rectangle().fill(.quaternary).frame(width: 1).padding(.leading, 5)
                    }
                    .transition(.opacity)
            }
        }
    }

    private var records: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(verbatim: group.signingID.isEmpty ? group.process : "\(group.signingID) · \(group.process)")
                .font(.caption)
                .foregroundStyle(.secondary)
                .lineLimit(2)
                .truncationMode(.middle)
                .textSelection(.enabled)
            ForEach(Array(group.events.enumerated()), id: \.offset) { _, event in
                VStack(alignment: .leading, spacing: 1) {
                    HStack(spacing: 6) {
                        Text(event.denied ? "已阻止" : "已记录")
                            .foregroundStyle(event.denied ? Color.red : Color.secondary)
                        Text(event.operation)
                        Text(event.path)
                            .font(.caption.monospaced())
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .textSelection(.enabled)
                        Spacer(minLength: 8)
                        Text(event.time).foregroundStyle(.secondary)
                    }
                    if event.process != group.process {
                        // A helper of the same app, named where it differs.
                        Text(event.process)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .textSelection(.enabled)
                    }
                }
                .font(.caption)
            }
        }
    }

    @ViewBuilder private var icon: some View {
        #if os(macOS)
        Image(nsImage: NSWorkspace.shared.icon(forFile: group.app.isEmpty ? group.process : group.app))
            .resizable()
            .frame(width: 16, height: 16)
            .accessibilityHidden(true)
        #endif
    }
}

/// The policy editor (ADR 0023), laid out as MSanta's Policy Center: the
/// paths a policy protects, a block list that wins, an allow list, and what
/// happens to every other process. Fields are sent as typed; the core
/// resolves the paths, validates the policy against the whole set and
/// answers with editor_error/editor_field or closes the editor.
private struct FileGuardPolicyEditor: View {
    let core: MusterCore
    let view: Muster_App_FileGuardView
    @State private var name = ""
    @State private var enabled = true
    @State private var audit = false
    @State private var paths: [PathRow] = []
    @State private var block: [IdentityRow] = []
    @State private var allow: [IdentityRow] = []
    @State private var othersBlocked = false
    @State private var platform = false
    @State private var operations: Set<String> = []
    @State private var showsOperations = false
    @State private var note = ""
    @State private var loaded = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Form {
                Section {
                    HStack {
                        TextField("策略名称", text: $name, prompt: Text("可留空"))
                            .accessibilityIdentifier("fileguard-name")
                        Toggle("启用", isOn: $enabled)
                            .toggleStyle(.switch)
                            .accessibilityIdentifier("fileguard-enabled")
                    }
                    fieldError("name")
                    Picker("保护级别", selection: $audit) {
                        Text("仅记录").tag(true)
                        Text("阻止").tag(false)
                    }
                    .pickerStyle(.segmented)
                    .accessibilityIdentifier("fileguard-audit")
                }
                Section("受保护的文件和文件夹") {
                    ForEach($paths) { $row in
                        HStack {
                            TextField("路径", text: $row.path, prompt: Text(verbatim: "~/Documents/Example"))
                                .font(.body.monospaced())
                                .autocorrectionDisabled()
                                .labelsHidden()
                                .accessibilityIdentifier("fileguard-path")
                            Picker("范围", selection: $row.subtree) {
                                Text("仅这一项").tag(false)
                                Text("路径前缀").tag(true)
                            }
                            .labelsHidden()
                            .fixedSize()
                            Button { paths.removeAll { $0.id == row.id } } label: {
                                Image(systemName: "trash")
                            }
                            .buttonStyle(.borderless)
                            .accessibilityLabel(Text("删除"))
                        }
                    }
                    HStack {
                        Button("添加路径") { paths.append(PathRow()) }
                        #if os(macOS)
                        Button("选择文件…") { choose(folders: false) }
                        Button("选择文件夹…") { choose(folders: true) }
                        #endif
                    }
                    fieldError("paths")
                }
                Section {
                    identities($block)
                    addIdentity($block)
                    fieldError("block")
                } header: {
                    Label("阻止名单（最高优先级）", systemImage: "hand.raised.fill").foregroundStyle(.red)
                } footer: {
                    Text(view.refusedHint)
                }
                Section {
                    identities($allow)
                    addIdentity($allow)
                    Toggle("允许 Apple 系统程序", isOn: $platform)
                    fieldError("allow")
                } header: {
                    Label("允许名单", systemImage: "checkmark.shield.fill").foregroundStyle(.green)
                } footer: {
                    Text(view.allowedHint)
                }
                Section {
                    Picker("其他进程", selection: $othersBlocked) {
                        Text("放行").tag(false)
                        Text("阻止").tag(true)
                    }
                    .pickerStyle(.segmented)
                    .accessibilityIdentifier("fileguard-others")
                } footer: {
                    Text(view.othersHint)
                }
                Section {
                    // Every operation is on by default (ADR 0023), so the
                    // list starts folded.
                    DisclosureGroup(isExpanded: $showsOperations) {
                        ForEach(view.operations, id: \.key) { op in
                            Toggle(op.label, isOn: Binding(
                                get: { operations.contains(op.key) },
                                set: { on in if on { operations.insert(op.key) } else { operations.remove(op.key) } }
                            ))
                        }
                    } label: {
                        LabeledContent("要拦截的操作") {
                            Text(verbatim: "\(operations.count)/\(view.operations.count)").foregroundStyle(.secondary)
                        }
                    }
                    .accessibilityIdentifier("fileguard-operations")
                    fieldError("operations")
                }
                Section {
                    TextField("备注", text: $note)
                    fieldError("note")
                }
                if !view.editorError.isEmpty && view.editorField.isEmpty {
                    Text(view.editorError).foregroundStyle(.red)
                }
            }
            .groupedForm()
            HStack {
                Spacer()
                Button("取消") { core.fileGuard(.cancelEdit) }
                    .keyboardShortcut(.cancelAction)
                Button("保存") { save() }
                    .keyboardShortcut(.defaultAction)
                    .accessibilityIdentifier("fileguard-save")
            }
            .padding()
        }
        #if os(macOS)
        .frame(minWidth: 620, minHeight: 640)
        #endif
        .onAppear { load() }
        .onChange(of: view.editorField) { _, field in
            if field == "operations" { showsOperations = true }
        }
    }

    @ViewBuilder
    private func identities(_ rows: Binding<[IdentityRow]>) -> some View {
        ForEach(rows) { $row in
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Picker("类型", selection: $row.kind) {
                        Text("团队 ID").tag("team")
                        Text("签名标识").tag("signing")
                        Text("可执行文件").tag("path")
                        Text(verbatim: "CDHash").tag("cdhash")
                    }
                    .labelsHidden()
                    .fixedSize()
                    if row.kind == "signing" {
                        TextField("团队", text: $row.team, prompt: Text("团队 ID 或 platform"))
                            .font(.body.monospaced())
                            .labelsHidden()
                            .frame(maxWidth: 160)
                    }
                    TextField("值", text: $row.value, prompt: Text(prompt(row.kind)))
                        .font(.body.monospaced())
                        .autocorrectionDisabled()
                        .labelsHidden()
                    Button { rows.wrappedValue.removeAll { $0.id == row.id } } label: {
                        Image(systemName: "trash")
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel(Text("删除"))
                }
                // What the entry is, in the owner's words; never enforced.
                TextField("说明", text: $row.note, prompt: Text("说明，例如应用名称"))
                    .labelsHidden()
                    .accessibilityIdentifier("fileguard-entry-note")
                Picker("范围", selection: $row.tree) {
                    Text("进程树中任意位置").tag(true)
                    Text("直接访问者").tag(false)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
            }
        }
    }

    private func addIdentity(_ rows: Binding<[IdentityRow]>) -> some View {
        HStack {
            Button("添加身份规则") { rows.wrappedValue.append(IdentityRow()) }
            #if os(macOS)
            Button("选择应用或可执行文件…") {
                if let row = IdentityRow.chosen() { rows.wrappedValue.append(row) }
            }
            #endif
        }
    }

    private func prompt(_ kind: String) -> String {
        switch kind {
        case "signing": "com.example.tool"
        case "path": "/Applications/Example.app/Contents/MacOS/Example"
        case "cdhash": "0123456789abcdef0123456789abcdef01234567"
        default: "ABCDE12345"
        }
    }

    @ViewBuilder
    private func fieldError(_ field: String) -> some View {
        if view.editorField == field && !view.editorError.isEmpty {
            Text(view.editorError).font(.callout).foregroundStyle(.red)
        }
    }

    #if os(macOS)
    private func choose(folders: Bool) {
        let panel = NSOpenPanel()
        panel.canChooseFiles = !folders
        panel.canChooseDirectories = folders
        panel.allowsMultipleSelection = true
        panel.treatsFilePackagesAsDirectories = true
        guard panel.runModal() == .OK else { return }
        paths.removeAll { $0.path.trimmingCharacters(in: .whitespaces).isEmpty }
        paths += panel.urls.map { PathRow(path: $0.path, subtree: folders) }
    }
    #endif

    private func load() {
        guard !loaded else { return }
        loaded = true
        let policy = view.editor
        name = policy.name
        enabled = policy.enabled
        audit = policy.audit
        paths = policy.paths.map { PathRow(path: $0.path, subtree: $0.subtree) }
        if paths.isEmpty { paths = [PathRow()] }
        block = policy.block.map(IdentityRow.init)
        allow = policy.allow.map(IdentityRow.init)
        othersBlocked = policy.othersBlocked
        platform = policy.allowPlatformBinaries
        operations = Set(policy.operations)
        note = policy.note
        #if os(macOS)
        describeEntries()
        #endif
    }

    #if os(macOS)
    /// Gives an entry with no note yet one from this Mac: the developer and
    /// the installed apps of a team, or the app an executable belongs to.
    /// The owner sees it in the editor and keeps it by saving.
    private func describeEntries() {
        guard (block + allow).contains(where: { $0.note.isEmpty }) else { return }
        Task {
            let teams = await InstalledTeams.shared.descriptions()
            let describe = { (rows: inout [IdentityRow]) in
                for index in rows.indices where rows[index].note.isEmpty {
                    rows[index].note = rows[index].suggestedNote(teams: teams)
                }
            }
            describe(&block)
            describe(&allow)
        }
    }
    #endif

    private func save() {
        let policy = Muster_App_FileGuardRuleView.with {
            $0.id = view.editor.id
            $0.name = name
            $0.enabled = enabled
            $0.audit = audit
            $0.paths = paths.map { row in .with { $0.path = row.path; $0.subtree = row.subtree } }
            $0.block = block.map(\.entry)
            $0.allow = allow.map(\.entry)
            $0.othersBlocked = othersBlocked
            $0.allowPlatformBinaries = platform
            // In the order the core lists them, so the stored set is stable.
            $0.operations = view.operations.map(\.key).filter { operations.contains($0) }
            $0.note = note
        }
        core.fileGuard(.saveRule, rule: policy)
    }
}

private struct PathRow: Identifiable {
    let id = UUID()
    var path = ""
    var subtree = true
}

/// One process a list names, as the core reads it (FileGuardIdentityView).
private struct IdentityRow: Identifiable {
    let id = UUID()
    var kind = "team"
    var team = ""
    var value = ""
    var tree = true
    var note = ""

    init() {}

    init(_ view: Muster_App_FileGuardIdentityView) {
        kind = view.kind
        team = view.team
        value = view.value
        tree = view.tree
        note = view.note
    }

    var entry: Muster_App_FileGuardIdentityView {
        .with { $0.kind = kind; $0.team = team; $0.value = value; $0.tree = tree; $0.note = note }
    }

    #if os(macOS)
    /// An app or executable the owner picks: its team when it is signed
    /// with one, otherwise its executable's path (an app's main
    /// executable). Its name, as Finder shows it, is the entry's note.
    static func chosen() -> IdentityRow? {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.treatsFilePackagesAsDirectories = false
        panel.directoryURL = URL(fileURLWithPath: "/Applications")
        guard panel.runModal() == .OK, let url = panel.url else { return nil }
        let executable = Bundle(url: url)?.executableURL ?? url
        var row = IdentityRow()
        row.note = FileManager.default.displayName(atPath: url.path)
        if let team = teamIdentifier(of: url) {
            row.value = team
        } else {
            row.kind = "path"
            row.value = executable.resolvingSymlinksInPath().path
        }
        return row
    }

    private static func teamIdentifier(of url: URL) -> String? {
        InstalledTeams.signer(of: url)?.team
    }

    /// A note for this entry from what this Mac knows, or "".
    func suggestedNote(teams: [String: String]) -> String {
        let value = value.trimmingCharacters(in: .whitespaces)
        switch kind {
        case "team":
            return teams[value.uppercased()] ?? ""
        case "signing":
            return teams[team.trimmingCharacters(in: .whitespaces).uppercased()] ?? ""
        case "path":
            // An app's own executable: the app's name.
            guard let range = value.range(of: ".app/") else { return "" }
            let app = String(value[..<range.lowerBound]) + ".app"
            return FileManager.default.fileExists(atPath: app) ? FileManager.default.displayName(atPath: app) : ""
        default:
            return ""
        }
    }
    #endif
}

#if os(macOS)
/// The teams that signed the apps installed on this Mac, each described by
/// its developer, as its certificate names it, and its apps' names:
/// "Example Corp (Editor, Viewer)". Read once per run, off the main thread.
actor InstalledTeams {
    static let shared = InstalledTeams()
    private var cached: [String: String]?

    func descriptions() async -> [String: String] {
        if let cached { return cached }
        let found = await Task.detached(priority: .utility) { Self.scan() }.value
        cached = found
        return found
    }

    /// A code signature's team and the developer its leaf certificate
    /// names ("Developer ID Application: Example Corp (ABCDE12345)"), if it
    /// is the team's own.
    nonisolated static func signer(of url: URL) -> (team: String, developer: String?)? {
        var code: SecStaticCode?
        guard SecStaticCodeCreateWithPath(url as CFURL, [], &code) == errSecSuccess, let code else { return nil }
        var info: CFDictionary?
        guard SecCodeCopySigningInformation(code, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
              let info = info as? [String: Any],
              let team = info[kSecCodeInfoTeamIdentifier as String] as? String, !team.isEmpty else { return nil }
        var developer: String?
        if let leaf = (info[kSecCodeInfoCertificates as String] as? [SecCertificate])?.first,
           let summary = SecCertificateCopySubjectSummary(leaf) as String?,
           summary.hasSuffix(" (\(team))") {
            let name = summary.dropLast(team.count + 3)
            developer = String(name.split(separator: ":", maxSplits: 1).last ?? name)
                .trimmingCharacters(in: .whitespaces)
        }
        return (team, developer)
    }

    private nonisolated static func scan() -> [String: String] {
        let manager = FileManager.default
        let folders = [URL(fileURLWithPath: "/Applications"),
                       URL(fileURLWithPath: "/Applications/Utilities"),
                       manager.homeDirectoryForCurrentUser.appendingPathComponent("Applications")]
        var developers: [String: String] = [:]
        var apps: [String: [String]] = [:]
        for folder in folders {
            let items = (try? manager.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
            for app in items where app.pathExtension == "app" {
                guard let signer = signer(of: app) else { continue }
                if let developer = signer.developer { developers[signer.team] = developer }
                apps[signer.team, default: []].append(manager.displayName(atPath: app.path))
            }
        }
        return apps.mapValues { $0.sorted() }.reduce(into: [:]) { result, entry in
            result[entry.key] = describe(developer: developers[entry.key], apps: entry.value)
        }
    }

    /// At most 100 characters, the limit of a note: apps that do not fit
    /// are left out with an ellipsis.
    nonisolated static func describe(developer: String?, apps: [String]) -> String {
        let limit = 100
        guard let developer, !developer.isEmpty else {
            return fitted(apps, within: limit)
        }
        let room = limit - developer.count - 3
        guard room >= 2, !apps.isEmpty else { return String(developer.prefix(limit)) }
        return "\(developer) (\(fitted(apps, within: room)))"
    }

    private nonisolated static func fitted(_ names: [String], within limit: Int) -> String {
        var text = ""
        for (index, name) in names.enumerated() {
            let next = index == 0 ? name : text + ", " + name
            let rest = index < names.count - 1
            // Room for ", …" while names remain.
            if next.count + (rest ? 3 : 0) > limit {
                return text.isEmpty ? String(name.prefix(limit - 1)) + "…" : text + ", …"
            }
            text = next
        }
        return text
    }
}
#endif
#endif
