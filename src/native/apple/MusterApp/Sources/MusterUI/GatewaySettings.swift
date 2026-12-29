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
                Text("Choose Apple on-device in Appearance or configure a gateway under Agent on the host Mac.")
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
    @State private var expanded = Set<String>()
    @State private var draft = Muster_V1_LlmConfig()
    @State private var keys: [String: String] = [:]
    @State private var clearing = false
    @State private var loadedRevision: String?

    var body: some View {
        Group {
            if view.supported {
                profiles
                ModelRoutes(core: core, view: view, draft: $draft, hasKeys: !keys.isEmpty)
            }
            #if os(macOS)
            AxAgentSettings(core: core, status: ax, gateways: view, config: $draft,
                            loaded: loadedRevision == view.config.revision)
            #endif
            if view.supported {
                services
                actions
            }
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
            expanded.formIntersection(config.gateways.map(\.id))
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

    private var profiles: some View {
        Section {
            ForEach(draft.gateways, id: \.id) { gateway in
                let id = gateway.id
                DisclosureGroup(isExpanded: Binding(get: { expanded.contains(id) }, set: { open in
                    if open { expanded.insert(id) } else { expanded.remove(id) }
                })) {
                    profileFields(id)
                } label: {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(verbatim: gateway.name.isEmpty ? String(localized: "New gateway") : gateway.name)
                            .fontWeight(.medium)
                        if !gateway.baseURL.isEmpty {
                            Text(verbatim: gateway.baseURL).lineLimit(1).truncationMode(.middle)
                                .font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }
            }
            Button {
                let id = UUID().uuidString
                draft.gateways.append(.with { $0.id = id })
                expanded.insert(id)
            } label: { Label("Add gateway", systemImage: "plus") }
                .buttonStyle(.borderless)
        } header: {
            Text("API gateways")
        } footer: {
            Text("Add a gateway once, then choose it for each service. Change the services using a gateway before removing it.")
        }
    }

    private func profileFields(_ id: String) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            TextField("Gateway name", text: Self.field($draft, id, \.name))
            if let item = draft.gateways.first(where: { $0.id == id }) {
                GatewayTarget(item: Binding(get: { draft.gateways.first { $0.id == id } ?? item }, set: { value in
                    guard let i = draft.gateways.firstIndex(where: { $0.id == id }) else { return }
                    draft.gateways[i] = value
                    if value.keyless { keys[id] = nil }
                }), devices: view.inspection.devices)
            }
            if draft.gateways.first(where: { $0.id == id })?.keyless != true {
            SecureField("API Key", text: Binding(get: { keys[id] ?? "" }, set: { value in
                guard draft.gateways.contains(where: { $0.id == id }) else { return }
                keys[id] = value
            }), prompt: view.config.gateways.contains(where: { $0.id == id })
                ? Text("Leave blank to keep the current key") : Text("API Key"))
            }
            Button("Fetch saved models") {
                core.send(.gatewaySettings(.with { $0.discover = id }))
            }.disabled(view.busy || draft != view.config || !keys.isEmpty).buttonStyle(.borderless)
            if view.inspection.provider == id {
                Text(verbatim: view.inspection.models.joined(separator: " · ")).font(.caption).textSelection(.enabled)
            }
            Button("Remove gateway", role: .destructive) {
                guard !Self.inUse(id, in: draft) else { return }
                keys[id] = nil
                expanded.remove(id)
                draft.gateways.removeAll { $0.id == id }
            }.disabled(Self.inUse(id, in: draft)).buttonStyle(.borderless)
        }.padding(.vertical, 6)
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
        voiceDraft.changes(from: voice, usingGateway: !draft.asrGateway.isEmpty)
    }

    private var actions: some View {
        Section {
            HStack {
                Button("Save gateway settings") {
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
                Button("Clear gateways", role: .destructive) { clearing = true }
                    .buttonStyle(.borderless)
                    .confirmationDialog("Remove all gateways, keys and glossary terms?", isPresented: $clearing) {
                        Button("Clear gateways", role: .destructive) {
                            keys = [:]
                            core.send(.gatewaySettings(.with { $0.clear = true }))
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
            ForEach(gateways, id: \.id) { entry in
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
