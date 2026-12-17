import MusterCore
import SwiftUI

/// Settings › 文件保护 (ADR 0378, macOS only): the Endpoint Security system
/// extension and its rules. It renders FileGuardView and sends intents;
/// Shared Rust owns the state machine, validates every rule and decides what
/// the adapter's facts mean.
struct FileProtectionSettings: View {
    let core: MusterCore
    let view: Muster_App_FileGuardView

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
                // (ADR 0501), before the extension itself (ADR 0522):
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
            // For a Mac an MDM server manages (ADR 0522): saved, not opened.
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
        if !view.events.isEmpty {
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
                Text("还没有规则。").foregroundStyle(.secondary)
            }
            ForEach(view.rules, id: \.id) { rule in
                HStack(alignment: .firstTextBaseline) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(rule.path).font(.body.monospaced()).textSelection(.enabled)
                        Text(rule.summary).font(.caption).foregroundStyle(.secondary)
                        if !rule.note.isEmpty {
                            Text(rule.note).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    Spacer()
                    Button("编辑") { core.fileGuard(.edit, ruleID: rule.id) }.disabled(!view.canEdit)
                    Button("删除", role: .destructive) { core.fileGuard(.remove, ruleID: rule.id) }
                        .disabled(!view.canEdit)
                }
            }
            HStack {
                Button("添加规则") { core.fileGuard(.edit) }
                    .disabled(!view.canEdit)
                    .accessibilityIdentifier("fileguard-add")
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
            Text("受保护的路径")
        } footer: {
            if view.state != .active {
                Text("扩展还没有运行：这些规则经描述文件生效。先安装描述文件，再安装扩展。")
            } else {
                Text(view.dirty ? "有尚未应用的修改：点“应用”后扩展才会按新规则执行。" : "修改规则后点“应用”，扩展校验并保存后立即生效。")
            }
        }
        .sheet(isPresented: Binding(
            get: { view.hasEditor },
            set: { shown in if !shown { core.fileGuard(.cancelEdit) } }
        )) {
            FileGuardRuleEditor(core: core, view: view)
        }
    }

    private var events: some View {
        Section("最近的拦截与记录") {
            ForEach(Array(view.events.enumerated()), id: \.offset) { _, event in
                VStack(alignment: .leading, spacing: 2) {
                    HStack {
                        Text(event.denied ? "已阻止" : "已记录")
                            .foregroundStyle(event.denied ? Color.red : Color.secondary)
                        Text(event.operation)
                        Spacer()
                        Text(event.time).foregroundStyle(.secondary)
                    }.font(.caption)
                    Text(event.path).font(.callout.monospaced()).textSelection(.enabled)
                    Text(event.process).font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
                }
            }
        }
    }
}

/// The rule editor. Fields are sent as typed; the core resolves the path,
/// validates the rule against the whole set and answers with
/// editor_error/editor_field or closes the editor.
private struct FileGuardRuleEditor: View {
    let core: MusterCore
    let view: Muster_App_FileGuardView
    @State private var path = ""
    @State private var subtree = true
    @State private var operations: Set<String> = []
    @State private var audit = false
    @State private var allowed = ""
    @State private var platform = false
    @State private var refuseListed = true
    @State private var refused = ""
    @State private var note = ""
    @State private var loaded = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Form {
                Section {
                    TextField("路径", text: $path, prompt: Text("/Users/Shared/Example 或 ~/Documents/Example"))
                        .autocorrectionDisabled()
                        .accessibilityIdentifier("fileguard-path")
                    fieldError("path")
                    Picker("范围", selection: $subtree) {
                        Text("这个目录及其中的一切").tag(true)
                        Text("仅这个路径").tag(false)
                    }
                    Picker("动作", selection: $audit) {
                        Text("阻止").tag(false)
                        Text("仅记录，不阻止").tag(true)
                    }
                }
                Section("要拦截的操作") {
                    ForEach(view.operations, id: \.key) { op in
                        Toggle(op.label, isOn: Binding(
                            get: { operations.contains(op.key) },
                            set: { on in if on { operations.insert(op.key) } else { operations.remove(op.key) } }
                        ))
                    }
                    fieldError("operations")
                }
                Section {
                    Picker("拦截谁", selection: $refuseListed) {
                        Text("只拦截列出的进程").tag(true)
                        Text("拦截例外之外的所有进程").tag(false)
                    }
                    .accessibilityIdentifier("fileguard-refuse-listed")
                    if refuseListed {
                        TextEditor(text: $refused)
                            .font(.body.monospaced())
                            .frame(minHeight: 70)
                            .accessibilityIdentifier("fileguard-refused")
                    } else {
                        TextEditor(text: $allowed)
                            .font(.body.monospaced())
                            .frame(minHeight: 70)
                            .accessibilityIdentifier("fileguard-allowed")
                        Toggle("允许 Apple 系统程序", isOn: $platform)
                    }
                    fieldError("allowed")
                } header: {
                    Text(refuseListed ? "要拦截的进程" : "例外")
                } footer: {
                    Text(refuseListed ? view.refusedHint : view.allowedHint)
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
        .frame(minWidth: 480, minHeight: 560)
        #endif
        .onAppear { load() }
    }

    @ViewBuilder
    private func fieldError(_ field: String) -> some View {
        if view.editorField == field && !view.editorError.isEmpty {
            Text(view.editorError).font(.callout).foregroundStyle(.red)
        }
    }

    private func load() {
        guard !loaded else { return }
        loaded = true
        let rule = view.editor
        path = rule.path
        subtree = rule.subtree
        operations = Set(rule.operations)
        audit = rule.audit
        allowed = rule.allowed.joined(separator: "\n")
        platform = rule.allowPlatformBinaries
        refuseListed = rule.refuseListed
        refused = rule.refused.joined(separator: "\n")
        note = rule.note
    }

    private func save() {
        let rule = Muster_App_FileGuardRuleView.with {
            $0.id = view.editor.id
            $0.path = path
            $0.subtree = subtree
            // In the order the core lists them, so the stored set is stable.
            $0.operations = view.operations.map(\.key).filter { operations.contains($0) }
            $0.audit = audit
            $0.allowed = allowed.split(whereSeparator: \.isNewline).map(String.init)
            $0.allowPlatformBinaries = platform
            $0.refuseListed = refuseListed
            $0.refused = refused.split(whereSeparator: \.isNewline).map(String.init)
            $0.note = note
        }
        core.fileGuard(.saveRule, rule: rule)
    }
}
