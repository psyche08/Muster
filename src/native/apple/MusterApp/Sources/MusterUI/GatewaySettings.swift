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
                Text("Choose the translation gateway and model on the host computer in Settings → LLM API.")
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
        }
    }
}

/// A local form. Only the config returned by the core is ever used for calls.
struct GatewaySettings: View {
    let core: MusterCore
    let view: Muster_App_GatewayView
    @State private var draft = Muster_V1_LlmConfig()
    @State private var keys: [String: String] = [:]
    @State private var clearing = false
    @State private var loadedRevision: String?

    var body: some View {
        if view.supported {
            Group {
                profiles
                services
                Section("Translation glossary") {
                    TextField("Glossary · Chinese = English", text: $draft.glossary, axis: .vertical)
                        .lineLimit(3...10)
                }
                actions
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

    private var profiles: some View {
        Section("API gateways") {
            ForEach(draft.gateways, id: \.id) { gateway in
                let id = gateway.id
                VStack(alignment: .leading, spacing: 8) {
                    TextField("Gateway name", text: Self.field($draft, id, \.name))
                    TextField("API URL", text: Self.field($draft, id, \.baseURL))
                    SecureField("API Key", text: Binding(get: { keys[id] ?? "" }, set: { value in
                        guard draft.gateways.contains(where: { $0.id == id }) else { return }
                        keys[id] = value
                    }),
                                prompt: Text("Leave blank to keep the current key"))
                    Button("Remove gateway", role: .destructive) {
                        keys[id] = nil
                        draft.gateways.removeAll { $0.id == id }
                    }.buttonStyle(.borderless)
                }.padding(.vertical, 6)
            }
            Button("Add gateway") {
                draft.gateways.append(.with { $0.id = UUID().uuidString })
            }.buttonStyle(.borderless)
        }
    }

    private var services: some View {
        Section {
            #if os(macOS)
            route("AX agent", gateway: $draft.axGateway, model: $draft.axModel)
            Toggle("Use x-api-key for AX", isOn: $draft.axApiKeyHeader)
            #endif
            route("Translation agent", gateway: $draft.translationGateway, model: $draft.translationModel)
            route("Speech recognition (ASR)", gateway: $draft.asrGateway, model: $draft.asrModel)
            route("Read aloud (TTS)", gateway: $draft.ttsGateway, model: $draft.ttsModel)
            #if os(iOS)
            if draft.ttsGateway.isEmpty {
                Text("Default uses system voices for Chinese and English.")
                    .font(.footnote).foregroundStyle(.secondary)
            } else {
                TextField("Voice ID", text: $draft.voice)
            }
            #else
            TextField("Voice ID", text: $draft.voice)
            #endif
        } header: {
            Text("Service models")
        } footer: {
            Text("Select a gateway and model for each service. At api.deepseek.com, leave ASR and TTS models blank. Use stella (default) or tide for Voice ID. Choose Default before removing a gateway in use. Translation sends Chinese drafts for translation into English and recent Codex and Claude replies for translation into Chinese, with recent translation pairs and glossary terms. AX sends app content, ASR sends recordings and TTS sends the chosen text.")
        }
    }

    private var actions: some View {
        Section {
            HStack {
                Button("Save") {
                    core.send(.gatewaySettings(.with { $0.config = draft; $0.keys = keys }))
                    keys = [:]
                }.disabled(!view.hasConfig)
                Button("Clear all", role: .destructive) { clearing = true }
                    .confirmationDialog("Remove all gateways, keys and glossary terms?", isPresented: $clearing) {
                        Button("Clear all", role: .destructive) {
                            keys = [:]
                            core.send(.gatewaySettings(.with { $0.clear = true }))
                        }
                    }
                if view.busy { ProgressView().controlSize(.small) }
            }
            .buttonStyle(.borderless)
            .disabled(view.busy)
            if !view.error.isEmpty {
                Text(view.error).foregroundStyle(.red).textSelection(.enabled)
            }
        }
    }

    @ViewBuilder
    private func route(_ label: LocalizedStringKey, gateway: Binding<String>, model: Binding<String>) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Picker(label, selection: gateway) {
                Text("Default").tag("")
                ForEach(draft.gateways, id: \.id) { entry in
                    Text(verbatim: entry.name).tag(entry.id)
                }
            }
            TextField("Model", text: model)
        }.padding(.vertical, 4)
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

struct TranslatedMessage: View {
    let block: Muster_App_ChatBlock
    @Environment(\.translationAction) private var dispatch
    @State private var adjusting = false

    var body: some View {
        MessageBubble(message: block.message, parts: block.parts)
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
                    .accessibilityLabel("Translate to Chinese")
                    .help("Translate to Chinese")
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
                if block.canAdjust {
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
                GlossarySheet(text: block.message.text, reply: true) { source, chinese in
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
    var reply = false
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
            if reply {
                TextField("Preferred Chinese", text: $target)
            } else {
                TextField("Preferred English", text: $target)
            }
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
