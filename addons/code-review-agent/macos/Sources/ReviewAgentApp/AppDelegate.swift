// The app's delegate: it owns the model, starts the engine at launch
// whether or not a window opens, keeps the app running with every window
// closed, and stops the engine when the app quits.
#if canImport(SwiftUI)
import AppKit
import ReviewAgentCore
import UserNotifications

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let model: AppModel
    let ui: AppUI

    override init() {
        model = AppModel(setup: Preferences.engineSetup(loginPath: nil))
        ui = AppUI()
        super.init()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        model.onReviewFinished = { Notifier.reviewFinished($0) }
        Notifier.requestPermission()
        Task {
            // A login shell can take a moment to start: read its PATH off the main thread.
            let path = await Task.detached { EngineSetup.loginShellPath() }.value
            model.setup = Preferences.engineSetup(loginPath: path)
            await model.start()
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        model.stop()
    }

    /// Reviews go on in the menu bar with no window open.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }
}

enum Preferences {
    /// The config file the user chose; unset means the default one.
    static let configPathKey = "configPath"

    static var configPath: String? {
        UserDefaults.standard.string(forKey: configPathKey)
    }

    static func setConfigPath(_ url: URL?) {
        UserDefaults.standard.set(url?.path, forKey: configPathKey)
    }

    static func engineSetup(loginPath: String?) -> EngineSetup {
        EngineSetup.standard(configPath: configPath, loginPath: loginPath)
    }
}

enum Notifier {
    /// Notifications need a bundled app: `swift run` has no bundle identifier.
    static var available: Bool { Bundle.main.bundleIdentifier != nil }

    static func requestPermission() {
        guard available else { return }
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { _, _ in }
    }

    static func reviewFinished(_ review: ReviewSummary) {
        guard available else { return }
        let content = UNMutableNotificationContent()
        content.title = String(localized: "\(review.label) reviewed")
        let verdict = review.verdict.map { Labels.verdictText($0) } ?? ""
        let open = String(localized: "\(review.open) open findings")
        content.body = [verdict, open, review.title].filter { !$0.isEmpty }.joined(separator: " · ")
        content.threadIdentifier = review.key
        content.sound = .default
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: UUID().uuidString,
                                                                     content: content, trigger: nil))
    }
}
#endif
