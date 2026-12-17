// Review Agent for macOS (ADR 0530): native windows over the review
// engine. The delegate starts the engine at launch; every scene reads the
// same AppModel. Closing the windows keeps the app (and reviews) running
// in the menu bar; quitting stops the engine.
#if canImport(SwiftUI)
import ReviewAgentCore
import SwiftUI

@main
struct ReviewAgentApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate

    var body: some Scene {
        Window("Review Agent", id: WindowID.main) {
            MainWindow()
                .environment(delegate.model)
                .environment(delegate.ui)
                .frame(minWidth: 860, minHeight: 520)
        }
        .commands {
            AppCommands(model: delegate.model, ui: delegate.ui)
        }

        Window("Memory", id: WindowID.memory) {
            MemoryWindow()
                .environment(delegate.model)
                .frame(minWidth: 560, minHeight: 420)
        }

        Settings {
            SettingsView()
                .environment(delegate.model)
        }

        MenuBarExtra {
            MenuBarContent()
                .environment(delegate.model)
                .environment(delegate.ui)
        } label: {
            MenuBarLabel(model: delegate.model)
        }
    }
}

enum WindowID {
    static let main = "main"
    static let memory = "memory"
}

/// State of the windows that is not the engine's.
@MainActor
@Observable
final class AppUI {
    var showNewReview = false
    var tab: DetailTab = .session
    var search = ""
    /// What the user is typing to each PR's session, by review key.
    var drafts: [String: String] = [:]
}

enum DetailTab: Hashable {
    case session, findings, knowledge
}

struct AppCommands: Commands {
    let model: AppModel
    let ui: AppUI
    @Environment(\.openWindow) private var openWindow

    var body: some Commands {
        CommandGroup(replacing: .newItem) {
            Button("New Review…") {
                openWindow(id: WindowID.main)
                ui.showNewReview = true
            }
            .keyboardShortcut("n")
            .disabled(!model.isRunning)
        }
        CommandMenu("Review") {
            Button("Review Now") {
                Task { await model.reviewNow() }
            }
            .keyboardShortcut("r")
            .disabled(!model.isRunning || model.selectedKey == nil)
            Button("Refresh") {
                Task { await model.refresh() }
            }
            .keyboardShortcut("r", modifiers: [.command, .shift])
            Divider()
            Button("Restart Engine") {
                Task { await model.restart() }
            }
        }
        CommandGroup(before: .windowArrangement) {
            Button("Memory") {
                openWindow(id: WindowID.memory)
            }
            .keyboardShortcut("m", modifiers: [.command, .shift])
        }
    }
}
#endif
