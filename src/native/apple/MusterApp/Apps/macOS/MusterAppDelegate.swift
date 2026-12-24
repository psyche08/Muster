// The app's delegate: it owns the model, starts the core once at launch,
// whether or not a window ever opens, puts Muster in the menu bar, and
// keeps the app running with every window closed (archived ADR 0437 §1, §6). What
// it creates lives in MusterUI; this file only wires it.
import AppKit
import MusterCore
import MusterUI

@MainActor
final class MusterAppDelegate: NSObject, NSApplicationDelegate, ObservableObject {
    let model: MusterModel
    let presenter: WindowPresenter
    private var statusItem: StatusItemController?

    override init() {
        let model = MusterModel()
        self.model = model
        presenter = WindowPresenter(model: model)
        super.init()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        model.startOnce()
        statusItem = StatusItemController(model: model, presenter: presenter)
    }

    /// The status item outlives the window.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }
}
