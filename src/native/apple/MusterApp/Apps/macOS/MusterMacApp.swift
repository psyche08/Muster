// Muster.app on macOS (XcodeGen target MusterMac): a client of musterd
// over its socket. The daemon ships inside the bundle
// (Contents/MacOS/musterd); launchd runs it from the system LaunchAgent
// /Library/LaunchAgents/dev.linsheng.musterd.plist, which the app installs
// from Contents/Resources/SystemLaunchAgent (ADR 0227, ADR 0405). The
// main page opens only once musterd answers. The daemon keeps its files in
// ~/Library/Application Support/Muster and ~/Library/Logs/Muster.
import MusterCore
import MusterUI
import SwiftUI

@main
struct MusterMacApp: App {
    init() {
        MusterRuntime.desktopUpdateStartup()
        Caffeinate.shared.apply()
    }

    /// Owns the model and starts the core at launch (ADR 0437 §1).
    @NSApplicationDelegateAdaptor(MusterAppDelegate.self) private var delegate

    var body: some Scene {
        WindowGroup("Muster", id: WindowPresenter.mainWindowID) {
            MusterRootView(model: delegate.model)
                .windowPresenter(delegate.presenter)
                .tint(Color("AccentColor"))
                .frame(minWidth: 720, minHeight: 480)
                // The delegate started the core at launch; this finds it done.
                .task { delegate.model.startOnce() }
        }
        .commands {
            WindowOpenerBridge(presenter: delegate.presenter)
            MusterSettingsCommands(model: delegate.model, presenter: delegate.presenter)
            KeepAwakeCommands()
        }
    }

}
