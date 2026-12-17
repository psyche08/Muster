// Settings › Integrations › AX agent (ADR 0534 D5).
#if canImport(SwiftUI)
import MusterCore
import SwiftUI

/// The LLM endpoint the AX agent addon reaches through musterd, and the apps
/// it may drive. Rust owns the state (`AxAgentStatus`); this view keeps only
/// what is being typed. The key field is write-only, as in the vision
/// settings (ADR 0116): musterd keeps the key in its own keychain item, says
/// only whether one is stored, and never lets it leave musterd.
struct AxAgentSettings: View {
    let core: MusterCore
    let status: Muster_V1_AxAgentStatus
    @State private var baseURL = ""
    @State private var model = ""
    @State private var auth = Self.apiKeyHeader
    @State private var apiKey = ""
    @State private var newApp = ""
    @State private var loaded = false

    /// The auth styles musterd accepts.
    static let apiKeyHeader = "x-api-key" // i18n: protocol
    static let bearer = "bearer" // i18n: protocol

    /// A macOS desktop whose musterd runs the AX agent; never an embedded
    /// (phone) core.
    static func shows(_ vm: ViewModel) -> Bool {
        #if os(macOS)
        vm.axAgent.supported && !vm.embedded
        #else
        false
        #endif
    }

    var body: some View {
        Section {
            TextField("API URL", text: $baseURL, prompt: Text(verbatim: "https://api.anthropic.com"))
                .autocorrectionDisabled()
                .accessibilityIdentifier("ax-agent-base-url")
            TextField("Model", text: $model, prompt: Text("Default"))
                .autocorrectionDisabled()
                .accessibilityIdentifier("ax-agent-model")
            Picker("Authentication", selection: $auth) {
                Text("API key header").tag(Self.apiKeyHeader)
                Text("Bearer token").tag(Self.bearer)
            }
            .accessibilityIdentifier("ax-agent-auth")
            SecureField("API Key", text: $apiKey,
                        prompt: status.keyStored ? Text("Saved; leave empty to keep") : Text("Required"))
                .accessibilityIdentifier("ax-agent-api-key")
            HStack {
                Button("Save") { save() }.disabled(status.busy)
                    .accessibilityIdentifier("ax-agent-save")
                Button("Test connection") { core.axAgent(.with { $0.action = .test }) }
                    .disabled(status.busy || !status.keyStored)
                    .accessibilityIdentifier("ax-agent-test")
                if status.keyStored {
                    Button("Delete API Key", role: .destructive) {
                        apiKey = ""
                        core.axAgent(.with { $0.action = .clearKey })
                    }
                    .disabled(status.busy)
                    .accessibilityIdentifier("ax-agent-clear-key")
                }
                if status.busy { ProgressView().controlSize(.small) }
            }
            if !status.message.isEmpty {
                Text(status.message)
                    .font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                    .accessibilityIdentifier("ax-agent-message")
            }
        } header: {
            Text("AX agent")
        } footer: {
            Text("The ax-agent addon drives the apps listed below in the background, through musterd's Accessibility commands. Text it reads from them, such as titles, labels and field values, is sent to the endpoint above. The API Key is write-only: it is kept in musterd's own keychain item and never leaves musterd; the addon gets a short-lived local token instead. Test connection uses the saved settings.")
        }
        .onAppear { load() }
        .onChange(of: status) { _, _ in
            load()
            // The typed app is on the list now: the add went through.
            if status.apps.contains(trimmed(newApp)) { newApp = "" }
        }
        Section {
            if status.apps.isEmpty {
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
                    .accessibilityIdentifier("ax-agent-new-app")
                Button("Add") { add() }
                    .disabled(status.busy || trimmed(newApp).isEmpty)
                    .accessibilityIdentifier("ax-agent-add-app")
            }
        } header: {
            Text("Apps the AX agent may drive")
        } footer: {
            Text("Add an app by its bundle ID, such as com.apple.TextEdit; changes to the list are saved at once. musterd still refuses Muster itself, system security apps, terminals, password managers, the agent apps Muster drives itself and any app that is not validly signed.")
        }
    }

    private func trimmed(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func load() {
        guard !loaded && status.supported else { return }
        loaded = true
        baseURL = status.baseURL
        model = status.model
        auth = status.auth == Self.bearer ? Self.bearer : Self.apiKeyHeader
    }

    /// The endpoint as typed, and the key once: it is copied and the field
    /// cleared before the request leaves. The app list is not touched.
    private func save() {
        let key = apiKey
        apiKey = ""
        loaded = true
        core.axAgent(.with {
            $0.action = .save
            $0.baseURL = trimmed(baseURL)
            $0.model = trimmed(model)
            $0.auth = auth
            $0.apiKey = key
        })
    }

    /// Saves the whole list. The endpoint goes as musterd last reported it,
    /// so a list change never saves fields still being typed.
    private func saveApps(_ apps: [String]) {
        core.axAgent(.with {
            $0.action = .save
            $0.baseURL = status.baseURL
            $0.model = status.model
            $0.auth = status.auth
            $0.apps = apps
            $0.replaceApps = true
        })
    }

    private func add() {
        let app = trimmed(newApp)
        guard !app.isEmpty, !status.busy else { return }
        guard !status.apps.contains(app) else {
            newApp = ""
            return
        }
        saveApps(status.apps + [app])
    }

    private func remove(_ app: String) {
        saveApps(status.apps.filter { $0 != app })
    }
}
#endif
