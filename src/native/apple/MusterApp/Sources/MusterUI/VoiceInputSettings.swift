#if canImport(SwiftUI)
import MusterCore
import SwiftUI

/// Write-only credentials live only in this local form.
struct VoiceDraft {
    var preset = "custom"
    var format = "openai"
    var baseURL = ""
    var model = ""
    var language = ""
    var apiKey = ""
    var enabled = true
    var loaded = false

    mutating func choose(_ id: String, in status: Muster_V1_VoiceInputStatus) {
        preset = id
        guard let chosen = status.presets.first(where: { $0.id == id }) else { return }
        format = chosen.apiFormat.isEmpty ? "openai" : chosen.apiFormat
        if chosen.onDevice { baseURL = "" }
        if chosen.onDevice || (!chosen.baseURL.isEmpty && chosen.baseURL != baseURL) { apiKey = "" }
        if !chosen.baseURL.isEmpty { baseURL = chosen.baseURL }
        if id != "custom" { model = chosen.model }
        if format == "deepseek" { language = "" }
    }

    mutating func load(_ status: Muster_V1_VoiceInputStatus) {
        guard !loaded, !status.presets.isEmpty else { return }
        loaded = true
        enabled = status.enabled
        let saved = status.presets.first { $0.onDevice && $0.apiFormat == status.apiFormat }
        guard saved != nil || status.keyStored || !status.baseURL.isEmpty else {
            choose(status.presets.first?.id ?? "custom", in: status)
            return
        }
        format = status.apiFormat.isEmpty ? "openai" : status.apiFormat
        baseURL = status.baseURL
        model = status.model
        language = status.language
        preset = saved?.id ?? status.presets.first {
            !$0.onDevice && $0.id != "custom" && $0.apiFormat == format && $0.baseURL == baseURL
        }?.id ?? "custom"
    }

    /// Rust sends the stored key only to the address it was saved for.
    func keepsKey(of status: Muster_V1_VoiceInputStatus) -> Bool {
        var url = baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
        while url.hasSuffix("/") { url.removeLast() }
        return status.keyStored && url == status.keyBaseURL
    }

    func changes(from status: Muster_V1_VoiceInputStatus, usingGateway: Bool) -> Muster_V1_VoiceInputRequest? {
        guard loaded else { return nil }
        var value = Muster_V1_VoiceInputRequest()
        value.action = .save
        value.enabled = enabled
        // Editing a gateway must not replace the saved local service or send
        // a key typed for a different, no longer selected preset.
        value.apiFormat = usingGateway ? status.apiFormat : format
        value.baseURL = usingGateway ? status.baseURL : baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
        value.model = usingGateway ? status.model : model.trimmingCharacters(in: .whitespacesAndNewlines)
        value.language = usingGateway ? status.language : language.trimmingCharacters(in: .whitespacesAndNewlines)
        value.apiKey = usingGateway ? "" : apiKey
        guard value.enabled != status.enabled || value.apiFormat != status.apiFormat ||
                value.baseURL != status.baseURL || value.model != status.model ||
                value.language != status.language || !value.apiKey.isEmpty else { return nil }
        return value
    }
}

struct VoiceInputSettings: View {
    let core: MusterCore
    let status: Muster_V1_VoiceInputStatus
    @State private var draft = VoiceDraft()
    var body: some View {
        VoiceEditor(core: core, status: status, draft: $draft)
    }
}

struct VoiceEditor: View {
    let core: MusterCore
    let status: Muster_V1_VoiceInputStatus
    @Binding var draft: VoiceDraft
    var config: Binding<Muster_V1_LlmConfig>?
    private var usingGateway: Bool { !(config?.wrappedValue.asrGateway.isEmpty ?? true) }
    private var current: Muster_V1_VoiceInputPreset? { status.presets.first { $0.id == draft.preset } }
    private var onDevice: Bool { current?.onDevice == true }
    private var urlPrompt: String {
        guard let url = current?.baseURL, !url.isEmpty else { return "https://example.com/v1" } // i18n: example URL
        return url
    }

    private enum Service: Hashable { case preset(String), gateway(String) }
    private var service: Binding<Service> {
        Binding(get: {
            if let id = config?.wrappedValue.asrGateway, !id.isEmpty { return .gateway(id) }
            return .preset(draft.preset)
        }, set: { choice in
            switch choice {
            case .gateway(let id):
                config?.wrappedValue.asrGateway = id
            case .preset(let id):
                config?.wrappedValue.asrGateway = ""
                draft.choose(id, in: status)
            }
        })
    }

    var body: some View {
        if status.supported {
            Section {
                Picker("Service", selection: service) {
                    ForEach(status.presets, id: \.id) { Text($0.label).tag(Service.preset($0.id)) }
                    if let config, !config.wrappedValue.gateways.isEmpty {
                        Divider()
                        ForEach(config.wrappedValue.gateways, id: \.id) { entry in
                            Label(entry.name.isEmpty ? String(localized: "New gateway") : entry.name,
                                  systemImage: "network").tag(Service.gateway(entry.id))
                        }
                    }
                }
                .accessibilityIdentifier("voice-preset")
                if usingGateway, let config {
                    TextField("Model", text: config.asrModel)
                } else if onDevice {
                    languageField(Text("Optional, e.g. zh or en; leave empty to follow the app language"))
                } else {
                    TextField("API URL", text: $draft.baseURL, prompt: Text(urlPrompt))
                        .autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.never).keyboardType(.URL)
                        #endif
                        .accessibilityIdentifier("voice-base-url")
                    if draft.format == "openai" {
                        TextField("Model", text: $draft.model, prompt: Text("Speech-to-text model"))
                            .autocorrectionDisabled()
                            #if os(iOS)
                            .textInputAutocapitalization(.never)
                            #endif
                            .accessibilityIdentifier("voice-model")
                        languageField(Text("Optional, e.g. zh or en; leave empty to auto-detect"))
                    }
                    SecureField("API Key", text: $draft.apiKey,
                                prompt: draft.keepsKey(of: status) ? Text("Saved; leave empty to keep") : Text("Required"))
                        .accessibilityIdentifier("voice-api-key")
                }
                Toggle("Show microphone in the input field", isOn: $draft.enabled)
                    .accessibilityIdentifier("voice-enabled")
                controls
                if !status.message.isEmpty {
                    Text(status.message).font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                        .accessibilityIdentifier("voice-message")
                }
            } header: {
                Label("Voice input (ASR)", systemImage: "mic")
            } footer: {
                if usingGateway {
                    Text("Recordings go to the selected gateway. Leave Model empty for DeepSeek.")
                } else {
                    VStack(alignment: .leading, spacing: 4) {
                        if let hint = current?.hint, !hint.isEmpty { Text(hint) }
                        if onDevice {
                            Text("Tap the microphone in the input field to record, up to 120 seconds; the text is appended to your draft. Muster doesn't keep recordings and never writes recordings or what you said to logs.")
                        } else {
                            Text("Tap the microphone in the input field to record, up to 120 seconds. The recording is sent as 16 kHz mono WAV to the service above for transcription, and the text is appended to your draft. Muster doesn't keep recordings and never writes recordings or the API Key to logs. The API Key is write-only: on Mac it's stored in musterd's own keychain item, and on iPhone and iPad in the Muster app's own keychain; it stays on this device. Test connection uses the saved settings.")
                        }
                    }
                }
            }
            .onAppear { draft.load(status) }
            .onChange(of: status) { _, next in draft.load(next) }
        }
    }

    @ViewBuilder private var controls: some View {
        if config == nil || status.busy || (!usingGateway && (!onDevice || status.keyStored)) {
            buttons
        }
    }

    private var buttons: some View {
        HStack {
            if config == nil {
                Button("Save") {
                    if let request = draft.changes(from: status, usingGateway: false) {
                        core.voiceInput(request)
                        draft.apiKey = ""
                    }
                }.disabled(status.busy || draft.changes(from: status, usingGateway: false) == nil)
            }
            if !usingGateway && !onDevice {
                Button("Test connection") { core.voiceInput(.with { $0.action = .test }) }
                    .disabled(status.busy || !status.keyStored || status.baseURL.isEmpty ||
                              draft.changes(from: status, usingGateway: false) != nil)
            }
            if !usingGateway && status.keyStored {
                Button("Delete API Key", role: .destructive) {
                    draft.apiKey = ""
                    if !onDevice { draft.enabled = false }
                    core.voiceInput(.with { $0.action = .clearKey })
                }.disabled(status.busy)
            }
            if status.busy { ProgressView().controlSize(.small) }
        }.buttonStyle(.borderless)
    }

    private func languageField(_ prompt: Text) -> some View {
        TextField("Language", text: $draft.language, prompt: prompt)
            .autocorrectionDisabled()
            #if os(iOS)
            .textInputAutocapitalization(.never)
            #endif
            .accessibilityIdentifier("voice-language")
    }

}

/// The composer's mic before voice input is set up (ADR 0020): the same
/// recognizer editor as Settings, in a sheet that closes once Rust reports
/// the microphone available.
struct VoiceSetupSheet: View {
    let core: MusterCore
    let status: Muster_V1_VoiceInputStatus
    let ready: Bool
    let gatewayASR: Bool
    let done: () -> Void

    var body: some View {
        NavigationStack {
            Form {
                if gatewayASR {
                    Section {
                        Button("Enable microphone") {
                            var draft = VoiceDraft()
                            draft.load(status)
                            draft.enabled = true
                            if let edit = draft.changes(from: status, usingGateway: true) {
                                core.voiceInput(edit)
                            }
                        }.disabled(status.busy || status.presets.isEmpty)
                        if !status.message.isEmpty { Text(status.message) }
                    } footer: {
                        Text("This conversation uses the host’s ASR gateway. Manage it in Settings → Agent on the host.")
                    }
                } else {
                    VoiceInputSettings(core: core, status: status)
                }
            }
            .groupedForm()
            .navigationTitle("Voice input")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Done", action: done) }
            }
        }
        .onAppear { core.voiceInput(.with { $0.action = .get }) }
        .onChange(of: ready) { _, now in if now { done() } }
        #if os(macOS)
        .frame(minWidth: 420, minHeight: 360)
        #endif
    }
}
#endif
