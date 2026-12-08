import MusterCore
import SwiftUI

/// The owner's own speech-to-text service for the composer's microphone
/// (ADR 0377), on the Mac and the phone alike. It mirrors VisionSettings:
/// presets fill the fields, the key field is write-only, and Shared Rust
/// validates, stores and tests. The key stays on this device: in musterd's
/// own keychain item on a Mac, in this app's keychain on an iPhone or iPad.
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
                Picker("服务", selection: Binding(get: { preset }, set: { choose($0) })) {
                    ForEach(status.presets, id: \.id) { Text($0.label).tag($0.id) }
                }
                .accessibilityIdentifier("voice-preset")
                TextField("API 地址", text: $baseURL, prompt: Text(urlPrompt))
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never).keyboardType(.URL)
                    #endif
                    .accessibilityIdentifier("voice-base-url")
                if format == "openai" {
                    TextField("模型", text: $model, prompt: Text("语音转文字模型"))
                        .autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        #endif
                        .accessibilityIdentifier("voice-model")
                    TextField("语言", text: $language, prompt: Text("可选，如 zh 或 en；留空自动识别"))
                        .autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        #endif
                        .accessibilityIdentifier("voice-language")
                }
                SecureField("API Key", text: $apiKey, prompt: Text(status.keyStored ? "已保存；留空则保留" : "必填"))
                    .accessibilityIdentifier("voice-api-key")
                Toggle("在输入框显示麦克风", isOn: $enabled)
                    .accessibilityIdentifier("voice-enabled")
                HStack {
                    Button("保存") { save() }.disabled(status.busy)
                    Button("测试连接") { core.voiceInput(.with { $0.action = .test }) }
                        .disabled(status.busy || !status.keyStored || status.baseURL.isEmpty)
                    if status.keyStored {
                        Button("删除 API Key", role: .destructive) {
                            apiKey = ""
                            enabled = false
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
                Text("语音输入")
            } footer: {
                VStack(alignment: .leading, spacing: 4) {
                    if let hint = current?.hint, !hint.isEmpty { Text(hint) }
                    Text("点输入框里的麦克风开始录音，最长 120 秒；录音以 16 kHz 单声道 WAV 发送到上面的服务转成文字，再接在草稿后面。Muster 不保存录音，也不把录音或 API Key 写进日志。API Key 只写不读：Mac 上保存在 musterd 自己的钥匙串条目里，iPhone 和 iPad 上保存在 Muster App 自己的钥匙串里，只留在这台设备上。测试连接使用已保存的设置。")
                }
            }
            .onAppear { load() }
            .onChange(of: status) { _, _ in load() }
        }
    }

    private var current: Muster_V1_VoiceInputPreset? { status.presets.first { $0.id == preset } }
    private var urlPrompt: String {
        guard let url = current?.baseURL, !url.isEmpty else { return "https://example.com/v1" }
        return url
    }

    /// A preset fills the fields; Custom keeps what is typed.
    private func choose(_ id: String) {
        preset = id
        guard let chosen = status.presets.first(where: { $0.id == id }) else { return }
        format = chosen.apiFormat.isEmpty ? "openai" : chosen.apiFormat
        if !chosen.baseURL.isEmpty { baseURL = chosen.baseURL }
        if id != "custom" { model = chosen.model }
        if format != "openai" { language = "" }
    }

    private func load() {
        guard !loaded, !status.presets.isEmpty else { return }
        loaded = true
        guard status.keyStored || !status.baseURL.isEmpty else {
            choose(status.presets.first?.id ?? "custom")
            return
        }
        format = status.apiFormat.isEmpty ? "openai" : status.apiFormat
        baseURL = status.baseURL
        model = status.model
        language = status.language
        enabled = status.enabled
        preset = status.presets.first {
            $0.id != "custom" && $0.apiFormat == format && $0.baseURL == baseURL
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

/// The composer's mic before voice input is set up (ADR 0389): the same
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
            .navigationTitle("语音输入")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("完成", action: done) }
            }
        }
        .onAppear { core.voiceInput(.with { $0.action = .get }) }
        .onChange(of: ready) { _, now in if now { done() } }
        #if os(macOS)
        .frame(minWidth: 420, minHeight: 360)
        #endif
    }
}
