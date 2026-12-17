// Settings: which config the engine runs on, the engine's state, and the
// Codex reviewer's sign-in.
#if canImport(SwiftUI)
import AppKit
import ReviewAgentCore
import SwiftUI

struct SettingsView: View {
    var body: some View {
        TabView {
            EngineSettings()
                .tabItem { Label("Engine", systemImage: "gearshape.2") }
            CodexSettings()
                .tabItem { Label("Codex", systemImage: "person.badge.key") }
        }
        .frame(width: 580, height: 440)
    }
}

struct EngineSettings: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        Form {
            Section("Config") {
                LabeledContent("File") {
                    Text(model.setup.config.path)
                        .textSelection(.enabled)
                        .lineLimit(2)
                        .truncationMode(.middle)
                }
                HStack {
                    Button("Choose…") {
                        guard let url = ConfigFile.choose() else { return }
                        Preferences.setConfigPath(url)
                        Task { await model.useConfig(url) }
                    }
                    Button("Use Default") {
                        Preferences.setConfigPath(nil)
                        let home = FileManager.default.homeDirectoryForCurrentUser
                        Task { await model.useConfig(EngineSetup.defaultConfig(home: home)) }
                    }
                    Spacer()
                    Button("Show in Finder") {
                        NSWorkspace.shared.activateFileViewerSelecting([model.setup.config])
                    }
                    Button("Edit") {
                        NSWorkspace.shared.open(model.setup.config)
                    }
                }
                Text("After editing the config, restart the engine.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Section("Engine") {
                LabeledContent("Status") {
                    EngineStatusText(phase: model.phase)
                }
                if let ready = model.ready {
                    LabeledContent("Version") { Text(ready.version) }
                    LabeledContent("Reviewers") { Text(ready.engines.joined(separator: " + ")) }
                    LabeledContent("State") {
                        Text(ready.stateDir)
                            .textSelection(.enabled)
                    }
                }
                LabeledContent("Program") {
                    Text(model.setup.executable?.path ?? "—")
                        .textSelection(.enabled)
                        .lineLimit(2)
                        .truncationMode(.middle)
                }
                HStack {
                    Button("Restart Engine") {
                        Task { await model.restart() }
                    }
                    if let log = model.setup.log {
                        Button("Open Log") {
                            NSWorkspace.shared.open(log)
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
    }
}

struct EngineStatusText: View {
    let phase: AppModel.Phase

    var body: some View {
        switch phase {
        case .stopped: Text("Stopped")
        case .missingEngine: Text("No engine")
        case .needsConfig: Text("Needs a config")
        case .starting: Text("Starting…")
        case .running: Text("Running").foregroundStyle(.green)
        case .failed: Text("Failed").foregroundStyle(.red)
        }
    }
}

/// The Codex reviewer signs in with its own credentials (codex.home in the
/// config), through `review-agent codex-login`.
struct CodexSettings: View {
    @Environment(AppModel.self) private var model
    @State private var apiKey = ""

    var body: some View {
        Form {
            Section {
                Text("The second reviewer runs Codex with its own sign-in, kept apart from your own Codex. Sign in with ChatGPT in the browser, or with an OpenAI API key.")
                    .foregroundStyle(.secondary)
                HStack {
                    Button("Check Sign-in") {
                        Task { await model.runCommand(["codex-login", "status"]) }
                    }
                    Button("Sign In with ChatGPT…") {
                        Task { await model.runCommand(["codex-login"]) }
                    }
                }
                .disabled(model.commandRunning)
                HStack {
                    SecureField("OpenAI API key", text: $apiKey)
                    Button("Use Key") {
                        let key = apiKey
                        apiKey = ""
                        Task { await model.runCommand(["codex-login", "--with-api-key"], input: key + "\n") }
                    }
                    .disabled(model.commandRunning || apiKey.isEmpty)
                }
            }
            Section("Output") {
                ScrollView {
                    Text(model.commandOutput)
                        .font(.caption.monospaced())
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(minHeight: 110)
                if model.commandRunning {
                    ProgressView()
                        .controlSize(.small)
                }
            }
        }
        .formStyle(.grouped)
    }
}
#endif
