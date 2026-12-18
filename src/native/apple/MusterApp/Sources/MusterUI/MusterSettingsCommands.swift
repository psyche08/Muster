#if os(macOS)
import SwiftUI

/// Standard app-menu entry; navigation remains owned by Shared Rust, and the
/// presenter opens the window when every window is closed (archived ADR 0437 §2).
public struct MusterSettingsCommands: Commands {
    @ObservedObject private var model: MusterModel
    private let presenter: WindowPresenter

    public init(model: MusterModel, presenter: WindowPresenter) {
        self.model = model
        self.presenter = presenter
    }

    public var body: some Commands {
        CommandGroup(replacing: .appSettings) {
            Button("Settings…") { presenter.showSettings() }
                .keyboardShortcut(",", modifiers: .command)
                .disabled(!model.started || model.core == nil)
        }
    }
}
#endif
