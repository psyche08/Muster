#if canImport(SwiftUI)
import MusterCore
import SwiftUI

/// Voice input for the composer's microphone (ADR 0010), on the
/// Mac and the phone alike: this device's own speech recognizer, which is
/// the default and needs nothing set up, or the owner's own speech-to-text
/// service. Presets come from Shared Rust and fill the fields; the key field
/// is write-only, and Shared Rust validates, stores and tests. The key stays
/// on this device: in musterd's own keychain item on a Mac, in this app's
/// keychain on an iPhone or iPad.
struct VoiceInputSettings: View {
    let core: MusterCore
    let status: Muster_V1_VoiceInputStatus
    @State private var preset = "custom"
    @State private var format = "openai"
    @State private var baseURL = ""
    @State private var model = ""
    @State private var language = ""
    @State private var apiKey = ""
    @State private var enabled = true
    @State private var loaded = false

    var body: some View {
        if status.supported {
            Section {
                Picker("Service", selection: Binding(get: { preset }, set: { choose($0) })) {
                    ForEach(status.presets, id: \.id) { Text($0.label).tag($0.id) }
                }
                .accessibilityIdentifier("voice-preset")
                if onDevice {
                    languageField(Text("Optional, e.g. zh or en; leave empty to follow the app language"))
                } else {
                    TextField("API URL", text: $baseURL, prompt: Text(urlPrompt))
                        .autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.never).keyboardType(.URL)
                        #endif
                        .accessibilityIdentifier("voice-base-url")
                    if format == "openai" {
                        TextField("Model", text: $model, prompt: Text("Speech-to-text model"))
                            .autocorrectionDisabled()
                            #if os(iOS)
                            .textInputAutocapitalization(.never)
                            #endif
                            .accessibilityIdentifier("voice-model")
                        languageField(Text("Optional, e.g. zh or en; leave empty to auto-detect"))
                    }
                    SecureField("API Key", text: $apiKey,
                                prompt: status.keyStored ? Text("Saved; leave empty to keep") : Text("Required"))
                        .accessibilityIdentifier("voice-api-key")
                }
                Toggle("Show microphone in the input field", isOn: $enabled)
                    .accessibilityIdentifier("voice-enabled")
                HStack {
                    Button("Save") { save() }.disabled(status.busy)
                    if !onDevice {
                        Button("Test connection") { core.voiceInput(.with { $0.action = .test }) }
                            .disabled(status.busy || !status.keyStored || status.baseURL.isEmpty)
                    }
                    if status.keyStored {
                        Button("Delete API Key", role: .destructive) {
                            apiKey = ""
                            // Only a service needs the key; the recognizer stays on.
                            if !onDevice { enabled = false }
                            core.voiceInput(.with { $0.action = .clearKey })
                        }.disabled(status.busy)
                    }
                    if status.busy { ProgressView().controlSize(.small) }
                }
                if !status.message.isEmpty {
                    Text(status.message)
                        .font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                        .accessibilityIdentifier("voice-message")
                }
            } header: {
                Text("Voice input")
            } footer: {
                VStack(alignment: .leading, spacing: 4) {
                    Text("An ASR gateway selected in General overrides this service for recordings. Test connection checks this service only.")
                    if let hint = current?.hint, !hint.isEmpty { Text(hint) }
                    if onDevice {
                        Text("Tap the microphone in the input field to record, up to 120 seconds; the text is appended to your draft. Muster doesn't keep recordings and never writes recordings or what you said to logs.")
                    } else {
                        Text("Tap the microphone in the input field to record, up to 120 seconds. The recording is sent as 16 kHz mono WAV to the service above for transcription, and the text is appended to your draft. Muster doesn't keep recordings and never writes recordings or the API Key to logs. The API Key is write-only: on Mac it's stored in musterd's own keychain item, and on iPhone and iPad in the Muster app's own keychain; it stays on this device. Test connection uses the saved settings.")
                    }
                }
            }
            .onAppear { load() }
            .onChange(of: status) { _, _ in load() }
        }
    }

    private func languageField(_ prompt: Text) -> some View {
        TextField("Language", text: $language, prompt: prompt)
            .autocorrectionDisabled()
            #if os(iOS)
            .textInputAutocapitalization(.never)
            #endif
            .accessibilityIdentifier("voice-language")
    }

    private var current: Muster_V1_VoiceInputPreset? { status.presets.first { $0.id == preset } }
    /// The chosen preset is this device's own recognizer, as Rust marks it.
    private var onDevice: Bool { current?.onDevice == true }
    private var urlPrompt: String {
        guard let url = current?.baseURL, !url.isEmpty else { return "https://example.com/v1" } // i18n: example URL
        return url
    }

    /// A preset fills the fields; Custom keeps what is typed.
    private func choose(_ id: String) {
        preset = id
        guard let chosen = status.presets.first(where: { $0.id == id }) else { return }
        format = chosen.apiFormat.isEmpty ? "openai" : chosen.apiFormat
        if !chosen.baseURL.isEmpty { baseURL = chosen.baseURL }
        if id != "custom" { model = chosen.model }
        if format == "deepseek" { language = "" }
    }

    private func load() {
        guard !loaded, !status.presets.isEmpty else { return }
        loaded = true
        let saved = status.presets.first { $0.onDevice && $0.apiFormat == status.apiFormat }
        guard saved != nil || status.keyStored || !status.baseURL.isEmpty else {
            choose(status.presets.first?.id ?? "custom")
            return
        }
        format = status.apiFormat.isEmpty ? "openai" : status.apiFormat
        baseURL = status.baseURL
        model = status.model
        language = status.language
        enabled = status.enabled
        preset = saved?.id ?? status.presets.first {
            !$0.onDevice && $0.id != "custom" && $0.apiFormat == format && $0.baseURL == baseURL
        }?.id ?? "custom"
    }

    private func save() {
        let key = apiKey
        apiKey = ""
        loaded = true
        core.voiceInput(.with {
            $0.action = .save
            $0.enabled = enabled
            $0.apiFormat = format
            $0.baseURL = baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
            $0.model = model.trimmingCharacters(in: .whitespacesAndNewlines)
            $0.language = language.trimmingCharacters(in: .whitespacesAndNewlines)
            $0.apiKey = key
        })
    }
}

/// The composer's mic before voice input is set up (ADR 0020): the same
/// settings as Settings › General, in a sheet that closes once Rust reports
/// the microphone available.
struct VoiceSetupSheet: View {
    let core: MusterCore
    let status: Muster_V1_VoiceInputStatus
    let ready: Bool
    let done: () -> Void

    var body: some View {
        NavigationStack {
            Form {
                VoiceInputSettings(core: core, status: status)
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
