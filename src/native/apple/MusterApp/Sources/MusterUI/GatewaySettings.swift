#if canImport(SwiftUI)
import MusterCore
import SwiftUI

struct AutoTranslationToggle: View {
    let status: Muster_App_AutoTranslation
    @Binding var enabled: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Toggle("Auto-translate", isOn: $enabled)
                .toggleStyle(.switch)
                .disabled(!status.available || status.busy)
                .accessibilityIdentifier("auto-translation")
            if !status.available && !status.busy {
                Text("Choose Apple on-device in Appearance or configure a gateway under Provider & Route on the host Mac.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
    }
}

struct ChatTranslationToggle: View {
    let core: MusterCore
    let chat: Muster_App_ChatView

    private var enabled: Binding<Bool> {
        Binding(get: { chat.autoTranslation.enabled }, set: { enabled in
            core.send(.translationAction(.with {
                $0.action = .setEnabled
                $0.device = chat.deviceID
                $0.session = chat.session.id
                $0.enabled = enabled
            }))
        })
    }

    var body: some View {
        if chat.hasAutoTranslation {
            #if os(iOS)
            Toggle(isOn: enabled) {
                Label("Auto-translate", systemImage: "character.bubble")
            }
            .disabled(!chat.autoTranslation.available || chat.autoTranslation.busy)
            .accessibilityIdentifier("auto-translation")
            #else
            AutoTranslationToggle(status: chat.autoTranslation, enabled: enabled)
                .controlSize(.small)
            #endif
            if !chat.autoTranslation.available && !chat.autoTranslation.busy {
                if !chat.autoTranslation.error.isEmpty {
                    Text(verbatim: chat.autoTranslation.error).font(.caption).foregroundStyle(.secondary)
                }
                Button("Retry translation connection") {
                    core.send(.translationAction(.with {
                        $0.action = .reconnect
                        $0.device = chat.deviceID
                        $0.session = chat.session.id
                    }))
                }
            }
        }
    }
}

/// A local form. Only the config returned by the core is ever used for calls.
struct GatewaySettings: View {
    let core: MusterCore
    let view: Muster_App_GatewayView
    let voice: Muster_V1_VoiceInputStatus
    let ax: Muster_V1_AxAgentStatus
    @State private var voiceDraft = VoiceDraft()
    var providersOnly = false
    @State private var page = 0
    @State private var draft = Muster_V1_LlmConfig()
    @State private var keys: [String: String] = [:]
    @State private var clearing = false
    @State private var loadedRevision: String?

    var body: some View {
        Group {
            if providersOnly {
                Picker("Provider & Route", selection: $page) {
                    Text("Providers").tag(0)
                    Text("Routing").tag(1)
                }.pickerStyle(.segmented).labelsHidden()
                if page == 0 {
                    ProviderList(core: core, view: view, draft: $draft, keys: $keys)
                } else {
                    ModelRoutes(core: core, view: view, draft: $draft, hasKeys: !keys.isEmpty)
                }
            } else {
                #if os(macOS)
                AxAgentSettings(core: core, status: ax, gateways: view, config: $draft,
                                loaded: loadedRevision == view.config.revision)
                #endif
                if view.supported { services }
            }
            if view.supported { actions }
        }
        .autocorrectionDisabled()
        #if os(iOS)
        .textInputAutocapitalization(.never)
        #endif
        .onChange(of: view.config, initial: true) { _, config in
            // Form sections can appear independently as the page scrolls.
            guard view.hasConfig, loadedRevision != config.revision else { return }
            loadedRevision = config.revision
            draft = config
            keys = [:]
        }
    }

    // Text fields can finish editing after a deletion or a settings refresh.
    // Resolve the stable ID on each access, including the final SwiftUI callback.
    static func field(_ config: Binding<Muster_V1_LlmConfig>, _ id: String,
                      _ path: WritableKeyPath<Muster_V1_LlmGateway, String>) -> Binding<String> {
        Binding(get: {
            config.wrappedValue.gateways.first { $0.id == id }?[keyPath: path] ?? ""
        }, set: { value in
            guard let index = config.wrappedValue.gateways.firstIndex(where: { $0.id == id }) else { return }
            config.wrappedValue.gateways[index][keyPath: path] = value
        })
    }

    static func inUse(_ id: String, in config: Muster_V1_LlmConfig) -> Bool {
        [config.axGateway, config.translationGateway, config.asrGateway, config.ttsGateway].contains(id) ||
            config.routes.contains { $0.members.contains { $0.gateway == id } }
    }

    @ViewBuilder private var services: some View {
        Section {
            GatewayRoute(gateways: draft.gateways, routes: draft.routes, gateway: $draft.translationGateway, model: $draft.translationModel, fallback: "Default")
            DisclosureGroup("Translation glossary") {
                TextField("Glossary · Chinese = English", text: $draft.glossary, axis: .vertical)
                    .lineLimit(3...10)
            }
        } header: {
            Label("Translation agent", systemImage: "character.bubble")
        } footer: {
            Text("Translation sends drafts, replies, recent translation pairs and glossary terms to the selected gateway.")
        }
        VoiceEditor(core: core, status: voice, draft: $voiceDraft, config: $draft)
        Section {
            GatewayRoute(gateways: draft.gateways, gateway: $draft.ttsGateway, model: $draft.ttsModel, fallback: "System voice")
            if !draft.ttsGateway.isEmpty { TextField("Voice ID", text: $draft.voice) }
        } header: {
            Label("Read aloud (TTS)", systemImage: "speaker.wave.2")
        } footer: {
            if draft.ttsGateway.isEmpty {
                Text("Default uses system voices for Chinese and English.")
            } else {
                Text("The gateway receives the selected text. For DeepSeek, leave Model empty and use stella or tide for Voice ID.")
            }
        }
    }

    private var voiceEdit: Muster_V1_VoiceInputRequest? {
        providersOnly ? nil : voiceDraft.changes(from: voice, usingGateway: !draft.asrGateway.isEmpty)
    }

    private var actions: some View {
        Section {
            HStack {
                Button(providersOnly ? "Save changes" : "Save gateway settings") {
                    let edit = voiceEdit
                    if draft == view.config && keys.isEmpty, let edit {
                        core.voiceInput(edit)
                    } else {
                        core.send(.gatewaySettings(.with {
                            $0.config = draft
                            $0.keys = keys
                            if let edit { $0.voice = edit }
                        }))
                    }
                    voiceDraft.apiKey = ""
                    keys = [:]
                }
                .buttonStyle(.borderedProminent)
                .disabled(!view.hasConfig || (draft == view.config && keys.isEmpty && voiceEdit == nil))
                if view.busy || voice.busy { ProgressView().controlSize(.small) }
                Spacer()
                if providersOnly {
                    Button("Clear gateways", role: .destructive) { clearing = true }
                    .buttonStyle(.borderless)
                    .confirmationDialog("Remove all gateways, keys and glossary terms?", isPresented: $clearing) {
                        Button("Clear gateways", role: .destructive) {
                            keys = [:]
                            core.send(.gatewaySettings(.with { $0.clear = true }))
                        }
                    }
                }
            }
            .disabled(view.busy || voice.busy)
            if !view.error.isEmpty {
                Text(view.error).foregroundStyle(.red).textSelection(.enabled)
            }
        }
    }
}


private struct ProviderList: View {
    let core: MusterCore
    let view: Muster_App_GatewayView
    @Binding var draft: Muster_V1_LlmConfig
    @Binding var keys: [String: String]
    @State private var query = ""
    private struct Selection: Identifiable {
        let gateway: Muster_V1_LlmGateway
        var id: String { gateway.id }
    }
    @State private var editing: Selection?
    @State private var signIn: Muster_V1_LlmAdapter?
    @State private var showDisabled = false

    private var clean: Bool { !view.busy && draft == view.config && keys.isEmpty }
    private func extensionFor(_ g: Muster_V1_LlmGateway) -> Muster_V1_LlmAdapter? {
        guard !g.adapter.isEmpty else { return nil }
        return view.inspection.adapters.first { $0.binding == g.adapter }
    }
    private func matches(_ g: Muster_V1_LlmGateway) -> Bool {
        query.isEmpty || ([g.name, g.baseURL] + (extensionFor(g)?.models ?? [])).contains { $0.localizedCaseInsensitiveContains(query) }
    }
    private func edit(_ g: Muster_V1_LlmGateway) {
        editing = Selection(gateway: g)
    }
    private func add(_ adapter: Muster_V1_LlmAdapter? = nil) {
        edit(.with {
            $0.id = UUID().uuidString
            if let adapter { $0.name = adapter.name; $0.adapter = adapter.binding }
        })
    }

    var body: some View {
        Section {
            HStack {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                TextField("Find providers", text: $query).textFieldStyle(.plain)
                Button { core.send(.gatewaySettings(.init())) } label: {
                    Label("Refresh", systemImage: "arrow.clockwise")
                }.labelStyle(.iconOnly).disabled(!clean)
            }
            ForEach(draft.gateways.filter { !$0.disabled && matches($0) }, id: \.id) { row($0) }
            if !query.isEmpty && !draft.gateways.contains(where: matches) {
                Text("No matching providers").foregroundStyle(.secondary)
            }
            let off = draft.gateways.filter { $0.disabled && matches($0) }
            if !off.isEmpty {
                DisclosureGroup("Disabled providers", isExpanded: $showDisabled) {
                    ForEach(off, id: \.id) { row($0) }
                }
            }
        }
        Section("Add provider") {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 178), alignment: .leading)], alignment: .leading, spacing: 12) {
                Button { add() } label: { Label("Custom API", systemImage: "key") }
                ForEach(view.inspection.adapters, id: \.id) { a in
                    VStack(alignment: .leading) {
                        Button {
                            if a.binding.isEmpty { signIn = a } else { add(a) }
                        } label: {
                            Label(a.name, systemImage: a.sso ? "person.badge.key" : "puzzlepiece.extension")
                        }.disabled(!a.binding.isEmpty && draft.gateways.contains { $0.adapter == a.binding })
                        if a.sso {
                            Button(a.binding.isEmpty ? "Sign in with SSO" : "Sign in again") { signIn = a }
                                .font(.caption).disabled(!clean)
                        }
                    }
                }
            }.buttonStyle(.borderless).padding(.vertical, 4)
        }
        .sheet(item: $editing) { selected in
            ProviderEditor(core: core, view: view, draft: $draft, keys: $keys,
                           item: selected.gateway, secret: keys[selected.id] ?? "")
        }
        .confirmationDialog("Open the browser to sign in? Signing in again requires reconnecting the provider.", isPresented: Binding(
            get: { signIn != nil }, set: { if !$0 { signIn = nil } }
        )) {
            if let a = signIn {
                Button("Sign in with SSO") {
                    core.send(.gatewaySettings(.with { $0.providerLogin = a.revision }))
                }.disabled(!clean)
            }
        }
    }

    private func row(_ g: Muster_V1_LlmGateway) -> some View {
        let a = extensionFor(g)
        let direct = [draft.axGateway, draft.translationGateway, draft.asrGateway, draft.ttsGateway].contains(g.id)
        return HStack(spacing: 10) {
            Button { edit(g) } label: {
                HStack(spacing: 10) {
                    Image(systemName: g.hasDevice ? "desktopcomputer" : g.adapter.isEmpty ? "network" : "person.badge.key")
                        .frame(width: 28, height: 28).background(.tint.opacity(0.12), in: RoundedRectangle(cornerRadius: 7))
                    VStack(alignment: .leading, spacing: 3) {
                        Text(verbatim: g.name).fontWeight(.medium)
                        Group {
                            if let a { Text(verbatim: "\(a.sso ? "SSO · " : "")\(a.protocol) · \(a.models.joined(separator: ", "))") }
                            else if !g.adapter.isEmpty { Text("Reconnect provider") }
                            else if g.hasDevice { Text(verbatim: view.inspection.devices.first { $0.device == g.device.device }?.label ?? String(localized: "Device unavailable")) }
                            else { Text(verbatim: g.baseURL) }
                        }.font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    }
                    Spacer()
                    if let last = view.inspection.attempts.first(where: { $0.provider == g.name }) {
                        Circle().fill(last.result == "ok" ? Color.green : Color.orange).frame(width: 7, height: 7)
                        Text(verbatim: "\(last.elapsedMs) ms").font(.caption).monospacedDigit().foregroundStyle(.secondary)
                    }
                }.contentShape(Rectangle())
            }.buttonStyle(.plain)
            Toggle(g.name, isOn: Binding(get: { !g.disabled }, set: { on in
                if let i = draft.gateways.firstIndex(where: { $0.id == g.id }) {
                    draft.gateways[i].disabled = !on
                    if !on { showDisabled = true }
                }
            })).labelsHidden().toggleStyle(.switch).controlSize(.small).disabled(direct)
            Button { edit(g) } label: { Image(systemName: "chevron.right") }.buttonStyle(.plain)
        }.padding(.vertical, 3)
    }
}

private struct ProviderEditor: View {
    let core: MusterCore
    let view: Muster_App_GatewayView
    @Binding var draft: Muster_V1_LlmConfig
    @Binding var keys: [String: String]
    @State var item: Muster_V1_LlmGateway
    @State var secret: String
    @Environment(\.dismiss) private var dismiss

    private var clean: Bool { !view.busy && draft == view.config && keys.isEmpty }
    private var existing: Bool { draft.gateways.contains { $0.id == item.id } }

    var body: some View {
        VStack {
            Form {
                TextField("Gateway name", text: $item.name)
                if item.adapter.isEmpty {
                    GatewayTarget(item: $item, devices: view.inspection.devices)
                    if !item.keyless {
                        SecureField("API Key", text: $secret, prompt: existing ? Text("Leave blank to keep the current key") : Text("API Key"))
                    }
                } else if let a = view.inspection.adapters.first(where: { $0.binding == item.adapter }) {
                    LabeledContent("Provider", value: a.name)
                    LabeledContent("Protocol", value: a.protocol)
                    Text(verbatim: a.models.joined(separator: " · ")).textSelection(.enabled)
                } else {
                    Section("Reconnect provider") {
                        ForEach(view.inspection.adapters.filter { !$0.binding.isEmpty }, id: \.id) { a in
                            Button(a.name) { item.adapter = a.binding; item.name = a.name }
                        }
                    }
                }
                if existing {
                    Button("Fetch saved models") { core.send(.gatewaySettings(.with { $0.discover = item.id })) }
                        .disabled(!clean || secret != "" || !view.config.gateways.contains(item))
                    if view.inspection.provider == item.id {
                        Text(verbatim: view.inspection.models.joined(separator: " · ")).font(.caption).textSelection(.enabled)
                    }
                    if !view.error.isEmpty { Text(view.error).foregroundStyle(.red) }
                    Button("Remove gateway", role: .destructive) {
                        keys[item.id] = nil
                        draft.gateways.removeAll { $0.id == item.id }
                        dismiss()
                    }.disabled(GatewaySettings.inUse(item.id, in: draft))
                }
            }.formStyle(.grouped)
            HStack {
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Spacer()
                Button(existing ? "Done" : "Add this provider") {
                    if let i = draft.gateways.firstIndex(where: { $0.id == item.id }) {
                        draft.gateways[i] = item
                    } else { draft.gateways.append(item) }
                    keys[item.id] = item.keyless || secret.isEmpty ? nil : secret
                    dismiss()
                }.keyboardShortcut(.defaultAction).disabled(item.name.isEmpty || view.busy)
            }.padding()
        }
        #if os(macOS)
        .frame(width: 480, height: 460)
        #endif
    }
}


struct GatewayRoute: View {
    let gateways: [Muster_V1_LlmGateway]
    var routes: [Muster_V1_LlmRoute] = []
    @Binding var gateway: String
    @Binding var model: String
    let fallback: LocalizedStringKey

    var body: some View {
        Picker("Gateway", selection: $gateway) {
            Text(fallback).tag("")
            ForEach(routes, id: \.id) { entry in
                Label(entry.name, systemImage: "point.3.connected.trianglepath.dotted").tag(entry.id)
            }
            ForEach(gateways.filter { $0.adapter.isEmpty && !$0.hasDevice && !$0.keyless && !$0.apiKeyHeader && !$0.disabled }, id: \.id) { entry in
                Text(verbatim: entry.name.isEmpty ? String(localized: "New gateway") : entry.name).tag(entry.id)
            }
        }
        if routes.contains(where: { $0.id == gateway }) {
            TextField("Logical model (optional)", text: $model)
        } else if !gateway.isEmpty { TextField("Model", text: $model) }
    }
}

private struct TranslationKey: EnvironmentKey {
    static let defaultValue: (Muster_App_TranslationAction) -> Void = { _ in }
}
extension EnvironmentValues {
    var translationAction: (Muster_App_TranslationAction) -> Void {
        get { self[TranslationKey.self] }
        set { self[TranslationKey.self] = newValue }
    }
}

private struct TurnActionIcon: View {
    let symbol: String
    @State private var hovered = false
    #if os(macOS)
    private let size: CGFloat = 30
    #else
    private let size: CGFloat = 44
    #endif

    var body: some View {
        Image(systemName: symbol)
            .font(.system(size: 15, weight: .regular))
            .foregroundStyle(hovered ? Color.primary : Color.secondary)
            .frame(width: size, height: size)
            .background(hovered ? Color.primary.opacity(0.09) : Color.clear, in: Circle())
            .contentShape(Circle())
            .onHover { hovered = $0 }
    }
}

struct TranslationCatchUp: ViewModifier {
    let block: Muster_App_ChatBlock
    @Environment(\.translationAction) private var dispatch

    func body(content: Content) -> some View {
        content.task(id: block.translationPending ? block.message.id : "") {
            guard block.translationPending, !block.message.id.isEmpty else { return }
            dispatch(.with { $0.action = .visible; $0.messageID = block.message.id })
        }
    }
}

struct TranslatedMessage: View {
    let block: Muster_App_ChatBlock
    @Environment(\.translationAction) private var dispatch
    @State private var adjusting = false
    private var disclosure = TranscriptDisclosure()

    var body: some View {
        if block.presentation == .collapsed || block.presentation == .expanded {
            DisclosureGroup(isExpanded: disclosure.binding("message", id: block.id, defaultValue: block.defaultExpanded)) {
                MessageBubble(message: block.message, parts: block.parts)
                    .modifier(TranslationCatchUp(block: block))
            } label: {
                Text(block.message.text).lineLimit(1).chatFont(.secondary).foregroundStyle(.secondary)
            }
        } else {
            MessageBubble(message: block.message, parts: block.parts)
                .modifier(TranslationCatchUp(block: block))
        }
        if !block.translationError.isEmpty {
            Text(block.translationError).foregroundStyle(.red).chatFont(.caption)
        }
        if block.canSpeak || block.canAdjust {
            HStack(spacing: 2) {
                if block.canAdjust {
                    Button {
                        dispatch(.with { $0.action = .retry; $0.messageID = block.message.id })
                    } label: {
                        TurnActionIcon(symbol: "character.bubble")
                    }
                    .accessibilityLabel("Translate")
                    .help("Translate")
                }
                if block.canSpeak {
                    Button {
                        dispatch(.with { $0.action = .speak; $0.messageID = block.message.id })
                    } label: {
                        TurnActionIcon(symbol: "speaker.wave.2")
                    }
                    .accessibilityLabel("Read aloud")
                    .help("Read aloud")
                }
                if block.canEditTerms {
                    Menu {
                        Button("Adjust term") { adjusting = true }
                    } label: {
                        TurnActionIcon(symbol: "ellipsis")
                    }
                    #if os(macOS)
                    .menuStyle(.borderlessButton)
                    .menuIndicator(.hidden)
                    .fixedSize()
                    #endif
                    .accessibilityLabel("More actions")
                    .help("More actions")
                }
            }
            .buttonStyle(.plain)
            .sheet(isPresented: $adjusting) {
                GlossarySheet(text: block.message.text) { source, chinese in
                    dispatch(.with {
                        $0.action = .addTerm; $0.messageID = block.message.id
                        $0.source = source; $0.chinese = chinese
                    })
                }
            }
        }
    }
}

struct GlossarySheet: View {
    let text: String
    let apply: (String, String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var source = ""
    @State private var target = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Select a phrase to add to the gateway glossary").chatFont(.body)
            PhraseSelection(text: text, selection: $source)
                .frame(minHeight: 120)
                .overlay(RoundedRectangle(cornerRadius: 8).stroke(.secondary.opacity(0.3)))
            TextField("Source phrase", text: $source)
            TextField("Preferred translation", text: $target)
            HStack {
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Spacer()
                Button("Save term") { apply(source, target); dismiss() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(source.isEmpty || target.isEmpty)
            }
        }
        .textFieldStyle(.roundedBorder)
        .padding(20)
        #if os(macOS)
        .frame(width: 480, height: 380)
        #endif
    }
}

// The native text view supplies an exact UTF-16 selection, including in
// mixed script text. No pasteboard access or screenshots.
#if os(macOS)
private struct PhraseSelection: NSViewRepresentable {
    let text: String
    @Binding var selection: String
    func makeCoordinator() -> Coordinator { Coordinator($selection) }
    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        if let view = scroll.documentView as? NSTextView {
            view.isEditable = false
            view.isSelectable = true
            view.string = text
            view.font = .preferredFont(forTextStyle: .body)
            view.delegate = context.coordinator
        }
        return scroll
    }
    func updateNSView(_ view: NSScrollView, context: Context) {}
    final class Coordinator: NSObject, NSTextViewDelegate {
        let selection: Binding<String>
        init(_ selection: Binding<String>) { self.selection = selection }
        func textViewDidChangeSelection(_ notification: Notification) {
            guard let view = notification.object as? NSTextView, view.selectedRange().length > 0 else { return }
            selection.wrappedValue = (view.string as NSString).substring(with: view.selectedRange())
        }
    }
}
#elseif os(iOS)
private struct PhraseSelection: UIViewRepresentable {
    let text: String
    @Binding var selection: String
    func makeCoordinator() -> Coordinator { Coordinator($selection) }
    func makeUIView(context: Context) -> UITextView {
        let view = UITextView()
        view.isEditable = false
        view.isSelectable = true
        view.text = text
        view.font = .preferredFont(forTextStyle: .body)
        view.delegate = context.coordinator
        return view
    }
    func updateUIView(_ view: UITextView, context: Context) {}
    final class Coordinator: NSObject, UITextViewDelegate {
        let selection: Binding<String>
        init(_ selection: Binding<String>) { self.selection = selection }
        func textViewDidChangeSelection(_ textView: UITextView) {
            if let range = textView.selectedTextRange, !range.isEmpty {
                selection.wrappedValue = textView.text(in: range) ?? ""
            }
        }
    }
}
#endif
#endif
