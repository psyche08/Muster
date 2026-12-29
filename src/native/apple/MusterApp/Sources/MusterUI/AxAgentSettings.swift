// Settings › Agent › AX Agent (archived ADR 0534 D5).
#if canImport(SwiftUI)
import MusterCore
import SwiftUI

/// The endpoint fields as typed. A Save carries the fields the owner
/// edited, and musterd keeps every field a SAVE does not carry. A Save with
/// a typed key also carries the API URL and auth style this page shows,
/// which replace any change made elsewhere (`muster ax config`) since the
/// page last heard from musterd. A field the owner has not edited follows
/// every answer. An edited field keeps what the owner typed until an answer holds
/// that value, which is how a Save that landed looks; a refused Save leaves
/// the typing in place next to its error. The key is not here: it is
/// write-only.
struct AxAgentDraft: Equatable {
    enum Field: Hashable, CaseIterable { case baseURL, model, auth }

    /// The auth styles musterd accepts.
    static let apiKeyHeader = "x-api-key" // i18n: protocol
    static let bearer = "bearer" // i18n: protocol
    /// The API root musterd uses, and reports, when none is saved.
    static let defaultBaseURL = "https://api.anthropic.com" // i18n: protocol

    private(set) var baseURL = ""
    private(set) var model = ""
    private(set) var auth = Self.apiKeyHeader
    /// The fields the owner changed since they were last loaded.
    private(set) var edited: Set<Field> = []
    /// Whether any settings have been loaded; before that the fields hold
    /// nothing musterd said, so the page does not show them.
    private(set) var loaded = false

    subscript(field: Field) -> String {
        switch field {
        case .baseURL: baseURL
        case .model: model
        case .auth: auth
        }
    }

    /// Loads musterd's value into every field the owner has not edited, and
    /// into an edited one once musterd holds what was typed there. A status
    /// whose settings musterd could not read changes nothing: its empty
    /// fields are not the defaults, and a key saved with them would go to
    /// an endpoint the owner never chose.
    mutating func load(_ status: Muster_V1_AxAgentStatus) {
        guard status.supported, status.settings == .readable else { return }
        loaded = true
        for field in Field.allCases {
            let stored = Self.value(field, in: status)
            if edited.contains(field) {
                guard Self.canonical(field, self[field]) == stored else { continue }
                edited.remove(field)
            }
            set(field, stored)
        }
    }

    /// The owner typed or picked `value`; a field set to what it holds
    /// already stays as it was.
    mutating func edit(_ field: Field, to value: String) {
        guard self[field] != value else { return }
        set(field, value)
        edited.insert(field)
    }

    /// A SAVE of the edited fields, as musterd will store them, and of
    /// `key` when one was typed. A key goes with the API URL and auth style
    /// this page shows, edited or not: the owner typed it for that
    /// endpoint, and musterd may hold another one, set elsewhere since the
    /// page last heard from it. A key field holding only white space is no
    /// key, as musterd reads it.
    func fill(_ request: inout Muster_V1_AxAgentRequest, key: String) {
        let key = Self.trimmed(key)
        request.apiKey = key
        let withKey = !key.isEmpty
        if withKey || edited.contains(.baseURL) { request.baseURL = Self.trimmed(baseURL) }
        if edited.contains(.model) { request.model = Self.trimmed(model) }
        if withKey || edited.contains(.auth) { request.auth = auth }
    }

    static func trimmed(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// `text` as musterd reports it once saved: trimmed, and an empty API
    /// root as the default one.
    private static func canonical(_ field: Field, _ text: String) -> String {
        let text = trimmed(text)
        return field == .baseURL && text.isEmpty ? defaultBaseURL : text
    }

    private mutating func set(_ field: Field, _ value: String) {
        switch field {
        case .baseURL: baseURL = value
        case .model: model = value
        case .auth: auth = value
        }
    }

    private static func value(_ field: Field, in status: Muster_V1_AxAgentStatus) -> String {
        switch field {
        case .baseURL: status.baseURL
        case .model: status.model
        case .auth: status.auth == bearer ? bearer : apiKeyHeader
        }
    }
}

/// The LLM endpoint the AX agent addon reaches through musterd, and the apps
/// it may drive. Rust owns the state (`AxAgentStatus`); this view keeps only
/// what is being typed (`AxAgentDraft`). The key field is write-only, as in
/// the voice input settings (ADR 0010): musterd keeps the key in its own keychain
/// item, says only whether one is stored, and never lets it leave musterd.
struct AxAgentSettings: View {
    let core: MusterCore
    let status: Muster_V1_AxAgentStatus
    let gateways: Muster_App_GatewayView
    @Binding var config: Muster_V1_LlmConfig
    let loaded: Bool
    @State private var draft = AxAgentDraft()
    @State private var apiKey = ""
    @State private var newApp = ""

    /// A macOS desktop whose musterd runs the AX agent; never an embedded
    /// (phone) core.
    static func shows(_ vm: ViewModel) -> Bool {
        #if os(macOS)
        vm.axAgent.supported && !vm.embedded
        #else
        false
        #endif
    }

    /// Whether musterd could read the settings; when it could not, the
    /// status carries none and its message says why.
    private var readable: Bool { status.settings == .readable }

    var body: some View {
        Section {
            if gateways.supported && gateways.hasConfig && loaded {
                GatewayRoute(gateways: config.gateways, routes: config.routes, gateway: $config.axGateway,
                             model: $config.axModel, fallback: status.supported ? "Custom endpoint" : "Default")
                if !config.axGateway.isEmpty && !config.routes.contains(where: { $0.id == config.axGateway }) {
                    Toggle("Use x-api-key for AX", isOn: $config.axApiKeyHeader)
                }
                if config.axGateway != gateways.config.axGateway {
                    Text("Save gateway settings to use this selection for new AX sessions.")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
            if Self.showsEndpoint(status: status, gateways: gateways, draft: config, loaded: loaded) {
                customEndpoint
            }
            if !status.message.isEmpty {
                Text(status.message)
                    .font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                    .accessibilityIdentifier("ax-agent-message")
            }
        } header: {
            Label("AX Agent", systemImage: "macwindow")
        } footer: {
            Text("AX Agent can read and control background apps. It sends window titles, labels and field values to the selected gateway. The daemon keeps the API key in Keychain.")
        }
        .onAppear { draft.load(status) }
        .onChange(of: status) { _, status in
            // While a request runs only `busy` changes; its answer reloads
            // every field the owner has not edited since.
            if !status.busy { draft.load(status) }
            // The typed app is on the list now: the add went through.
            if status.apps.contains(trimmed(newApp)) { newApp = "" }
        }
        .onChange(of: config.axGateway) { _, _ in apiKey = "" }
        if status.supported { appAccess }
    }

    // A gateway still loading its configuration must not briefly expose
    // an unrelated URL, key editor or connection test as the active route.
    static func showsEndpoint(status: Muster_V1_AxAgentStatus, gateways: Muster_App_GatewayView,
                              draft: Muster_V1_LlmConfig, loaded: Bool = true) -> Bool {
        status.supported && (!gateways.supported || (loaded && gateways.hasConfig && draft.axGateway.isEmpty))
    }

    @ViewBuilder private var customEndpoint: some View {
        // Settings never read show no fields: their initial values
        // would read as the defaults.
        if readable || draft.loaded {
            Group {
                TextField("API URL", text: binding(.baseURL), prompt: Text(verbatim: AxAgentDraft.defaultBaseURL))
                    .autocorrectionDisabled()
                    .accessibilityIdentifier("ax-agent-base-url")
                TextField("Model", text: binding(.model), prompt: Text("Default"))
                    .autocorrectionDisabled()
                    .accessibilityIdentifier("ax-agent-model")
                Picker("Authentication", selection: binding(.auth)) {
                    Text("API key header").tag(AxAgentDraft.apiKeyHeader)
                    Text("Bearer token").tag(AxAgentDraft.bearer)
                }
                .accessibilityIdentifier("ax-agent-auth")
                SecureField("API Key", text: $apiKey,
                            prompt: status.keyStored ? Text("Saved; leave empty to keep") : Text("Required"))
                    .accessibilityIdentifier("ax-agent-api-key")
            }
            .disabled(!readable)
        }
        // Gateways musterd found running on this Mac (ADR 0024 §5),
        // other than the one in use. Settings never set up are filled
        // in from the first one by itself.
        if readable {
            ForEach(status.gateways.filter { $0.baseURL != status.baseURL }, id: \.name) { gateway in
                HStack {
                    Text("\(gateway.label) is running on this Mac")
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button("Use \(gateway.label)") { useGateway(gateway) }
                        .disabled(status.busy)
                        .accessibilityIdentifier("ax-agent-use-\(gateway.name)")
                }
            }
        }
        HStack {
            Button("Save endpoint") { save() }.disabled(status.busy || !readable)
                .accessibilityIdentifier("ax-agent-save")
            Button("Test connection") { core.axAgent(.with { $0.action = .test }) }
                .disabled(status.busy || !status.keyStored || !readable)
                .accessibilityIdentifier("ax-agent-test")
            // CLEAR_KEY also resets settings this build cannot decode
            // (archived ADR 0534 D3), with or without a key.
            if status.settings == .unknownForm {
                Button("Reset AX Agent Settings", role: .destructive) { clearKey() }
                    .disabled(status.busy)
                    .accessibilityIdentifier("ax-agent-reset")
            } else if status.keyStored {
                Button("Delete API Key", role: .destructive) { clearKey() }
                    .disabled(status.busy)
                    .accessibilityIdentifier("ax-agent-clear-key")
            }
            if status.busy { ProgressView().controlSize(.small) }
        }
        Text("Test connection checks the saved custom endpoint.")
            .font(.caption).foregroundStyle(.secondary)
    }

    @ViewBuilder private var appAccess: some View {
        if status.hasRecoveryImages {
            Section {
                Toggle("Include window image on AX errors", isOn: Binding(
                    get: { status.recoveryImages },
                    set: { enabled in
                        core.axAgent(.with {
                            $0.action = .setRecoveryImages
                            $0.recoveryImages = enabled
                        })
                    }
                ))
                .disabled(status.busy || !readable)
                .accessibilityIdentifier("ax-agent-recovery-images")
            } footer: {
                Text("When a foreground operation fails, the AX gateway may receive an image of the Codex or Claude window, including visible conversation content. Requires Screen Recording access.")
            }
        }
        Section {
            if status.hasAllowlistEnabled {
                Toggle("Restrict AX Agent to listed apps", isOn: Binding(
                    get: { status.allowlistEnabled },
                    set: { enabled in
                        core.axAgent(.with {
                            $0.action = .setAllowlist
                            $0.allowlistEnabled = enabled
                        })
                    }
                ))
                .disabled(status.busy || !readable)
                .accessibilityIdentifier("ax-agent-allowlist")
            }
            if !status.hasAllowlistEnabled || status.allowlistEnabled {
                if status.apps.isEmpty && readable {
                    Text("No apps yet. The AX agent drives no app until you add one.")
                        .foregroundStyle(.secondary)
                }
                ForEach(status.apps, id: \.self) { app in
                    HStack {
                        Text(verbatim: app).textSelection(.enabled)
                        Spacer()
                        Button("Remove", role: .destructive) { remove(app) }
                            .buttonStyle(.borderless)
                            .disabled(status.busy)
                    }
                    .accessibilityIdentifier("ax-agent-app-\(app)")
                }
                HStack {
                    TextField("Bundle ID", text: $newApp, prompt: Text(verbatim: "com.example.app"))
                        .autocorrectionDisabled()
                        .onSubmit { add() }
                        .disabled(!readable)
                        .accessibilityIdentifier("ax-agent-new-app")
                    Button("Add") { add() }
                        .disabled(status.busy || !readable || trimmed(newApp).isEmpty)
                        .accessibilityIdentifier("ax-agent-add-app")
                }
            } else {
                Text("AX Agent can access all eligible apps. Your saved list is inactive.")
                    .foregroundStyle(.secondary)
            }
        } header: {
            Text("Apps the AX agent may drive")
        } footer: {
            Text("Changes take effect immediately. Unsigned apps, security tools, terminals, password managers, Muster and its managed Agent apps remain blocked.")
        }
    }

    private func trimmed(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// A field's text, marking the field edited when the owner changes it.
    private func binding(_ field: AxAgentDraft.Field) -> Binding<String> {
        Binding(get: { draft[field] }, set: { draft.edit(field, to: $0) })
    }

    /// The fields the owner edited, and the key once, with the endpoint it
    /// is for: it is copied and the field cleared before the request
    /// leaves. SAVE never touches the app list. A new API URL needs the key
    /// typed again when one is stored; musterd says so.
    private func save() {
        guard readable else { return }
        let key = apiKey
        apiKey = ""
        var request = Muster_V1_AxAgentRequest.with { $0.action = .save }
        draft.fill(&request, key: key)
        core.axAgent(request)
    }

    /// Points the endpoint at `gateway`. musterd keeps a key already saved
    /// for it and stores one the gateway accepts otherwise; the model and
    /// the app list stay.
    private func useGateway(_ gateway: Muster_V1_AxAgentGateway) {
        guard readable, !status.busy else { return }
        core.axAgent(.with {
            $0.action = .useGateway
            $0.gateway = gateway.name
        })
    }

    /// Adds one app. ALLOW and REMOVE carry only the app: the rest of the
    /// list and the endpoint stay as musterd has them, whoever changed them.
    private func add() {
        let app = trimmed(newApp)
        guard !app.isEmpty, !status.busy, readable else { return }
        guard !status.apps.contains(app) else {
            newApp = ""
            return
        }
        core.axAgent(.with {
            $0.action = .allow
            $0.apps = [app]
        })
    }

    /// Deletes the key; settings this build cannot decode are reset too.
    private func clearKey() {
        apiKey = ""
        core.axAgent(.with { $0.action = .clearKey })
    }

    private func remove(_ app: String) {
        core.axAgent(.with {
            $0.action = .remove
            $0.apps = [app]
        })
    }
}
#endif
