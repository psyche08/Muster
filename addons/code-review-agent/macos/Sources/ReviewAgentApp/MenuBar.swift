// The menu bar item: what is being reviewed now, and the way back to the
// windows while none is open.
#if canImport(SwiftUI)
import AppKit
import ReviewAgentCore
import SwiftUI

struct MenuBarLabel: View {
    let model: AppModel

    var body: some View {
        Image(systemName: (model.overview?.running ?? 0) > 0 ? "text.bubble.fill" : "text.bubble")
    }
}

@MainActor
struct MenuBarContent: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Text(status)
        let running = model.overview?.reviews.filter(\.running) ?? []
        if !running.isEmpty {
            Section("Reviewing") {
                ForEach(running) { review in
                    Button(review.label + "  " + review.title) {
                        show(review.key)
                    }
                }
            }
        }
        Divider()
        Button("Open Review Agent") {
            show(nil)
        }
        Button("Memory") {
            NSApp.activate()
            openWindow(id: WindowID.memory)
        }
        SettingsLink {
            Text("Settings…")
        }
        Divider()
        Button("Quit Review Agent") {
            NSApp.terminate(nil)
        }
        .keyboardShortcut("q")
    }

    private var status: LocalizedStringKey {
        switch model.phase {
        case .running:
            let overview = model.overview
            return "\(overview?.running ?? 0) running, \(overview?.queued ?? 0) queued"
        case .starting: return "Starting the engine…"
        case .failed: return "The engine is not running"
        case .needsConfig: return "Needs a config"
        case .missingEngine: return "No engine"
        case .stopped: return "The engine is stopped"
        }
    }

    private func show(_ key: String?) {
        NSApp.activate()
        openWindow(id: WindowID.main)
        if let key {
            model.select(key)
        }
    }
}
#endif
