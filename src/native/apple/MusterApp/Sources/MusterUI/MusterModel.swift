// The one object the views observe: the latest ViewModel, and the effects
// the platform is in the middle of (a scan, a local authentication). It
// performs effects and forwards intents; it holds no state of its own
// beyond what an effect needs to finish.
#if canImport(SwiftUI)
import AVFoundation
import Foundation
import MusterCore
import SwiftUI
#if canImport(UserNotifications)
import UserNotifications
#endif
#if canImport(LocalAuthentication)
import LocalAuthentication
#endif
#if os(iOS)
import UIKit
#elseif os(macOS)
import AppKit
import IOKit.pwr_mgt
#endif

/// How a desktop app brings up its musterd before the main page (ADR 0018).
/// Both closures run Shared Rust off the main thread.
public struct DesktopLaunch: Sendable {
    /// The installed app, whose daemon launchd runs (false: a development
    /// build next to a daemon started by hand).
    public var managed: Bool
    public var check: @Sendable () async throws -> DesktopStartup
    public var prepare: @Sendable () async throws -> Void

    public init(managed: Bool,
                check: @escaping @Sendable () async throws -> DesktopStartup,
                prepare: @escaping @Sendable () async throws -> Void) {
        self.managed = managed
        self.check = check
        self.prepare = prepare
    }
}

/// What the app asks before its main page.
public enum DesktopGate: Equatable {
    /// musterd is not running.
    case start(needsAdmin: Bool, managed: Bool)
    /// musterd runs from an older registration.
    case migrate(needsAdmin: Bool)
}

@MainActor
public final class MusterModel: ObservableObject {
    struct TranslationTask: Identifiable {
        let id: UInt64
        let request: Muster_App_DeviceTranslation
    }
    @Published private(set) var translations: [TranslationTask] = []

    func finishTranslation(_ id: UInt64, result: Muster_App_DeviceTranslation?) {
        guard let index = translations.firstIndex(where: { $0.id == id }) else { return }
        translations.remove(at: index)
        let data = try? result?.serializedData()
        core?.answer(effect: id, ok: data != nil, data: data ?? Data())
    }

    private var speechPlayer: AVAudioPlayer?
    private lazy var reader: AVSpeechSynthesizer = {
        let reader = AVSpeechSynthesizer()
        #if os(iOS)
        // The composer may have left the app's audio session in record mode.
        reader.usesApplicationAudioSession = false
        #endif
        return reader
    }()
    private var appliedDiagnosticMarker = ""
    @Published public private(set) var vm = ViewModel()
    @Published public private(set) var started = false
    @Published public var startError: String?
    /// A desktop's question before its main page; nil once answered.
    @Published public private(set) var gate: DesktopGate?
    /// The gate's Start or Move is running.
    @Published public private(set) var gateBusy = false
    /// An effect waiting for the camera (iOS) or a pasted invite (macOS).
    @Published public var scanRequest: UInt64?
    /// Local authentication in progress: the reason shown to the user.
    @Published public private(set) var authenticating: String?

    public private(set) var core: MusterCore?
    public let keys: MusterKeys
    private var config: MusterConfig?
    private var preparation: (@Sendable () async throws -> Void)?
    private var desktop: DesktopLaunch?
    private var startupTask: Task<Void, Never>?
    /// `startOnce` ran.
    private var startRequested = false

    public init(keys: MusterKeys? = nil) {
        if let keys {
            self.keys = keys
        } else {
            #if canImport(CryptoKit) && canImport(LocalAuthentication)
            do {
                self.keys = try SecureEnclaveKeys()
            } catch {
                NSLog("muster: Secure Enclave keys unavailable, using a software key: %@", "\(error)")
                self.keys = SoftwareKeys()
            }
            #else
            self.keys = SoftwareKeys()
            #endif
        }
    }

    /// Starts the core once; errors land in `startError`.
    public func start(config: MusterConfig, prepare: (@Sendable () async throws -> Void)? = nil) {
        guard core == nil, startupTask == nil else { return }
        self.config = config
        preparation = prepare
        desktop = nil
        startError = nil
        guard let prepare else { createCore(config: config); return }
        startupTask = Task { [weak self] in
            defer { self?.startupTask = nil }
            do {
                try await prepare()
                try Task.checkCancellation()
                self?.createCore(config: config)
            } catch {
                self?.startError = "\(error)"
            }
        }
    }

    /// Starts a desktop: the main page opens only once musterd answers.
    /// Shared Rust selects automatic preparation or a confirmation gate.
    public func start(config: MusterConfig, desktop: DesktopLaunch) {
        guard core == nil, startupTask == nil else { return }
        self.config = config
        self.desktop = desktop
        preparation = nil
        startError = nil
        gate = nil
        startupTask = Task { [weak self] in
            defer { self?.startupTask = nil }
            do {
                let startup = try await desktop.check()
                try Task.checkCancellation()
                switch startup {
                case .ready:
                    self?.createCore(config: config)
                case .start(let needsAdmin, automatic: true):
                    do {
                        try await desktop.prepare()
                    } catch {
                        self?.gate = .start(needsAdmin: needsAdmin, managed: desktop.managed)
                        throw error
                    }
                    try Task.checkCancellation()
                    self?.createCore(config: config)
                case .start(let needsAdmin, automatic: false):
                    self?.gate = .start(needsAdmin: needsAdmin, managed: desktop.managed)
                case .migrate(let needsAdmin):
                    self?.gate = .migrate(needsAdmin: needsAdmin)
                }
            } catch {
                self?.startError = "\(error)"
            }
        }
    }

    /// The gate's Start (or Move): install and start musterd, then open the
    /// main page. A failure stays on the gate with its message.
    public func startService() {
        guard gate != nil, let config, let desktop, core == nil, startupTask == nil else { return }
        startError = nil
        gateBusy = true
        startupTask = Task { [weak self] in
            defer {
                self?.startupTask = nil
                self?.gateBusy = false
            }
            do {
                try await desktop.prepare()
                try Task.checkCancellation()
                self?.gate = nil
                self?.createCore(config: config)
            } catch {
                self?.startError = "\(error)"
            }
        }
    }

    /// The move can wait: musterd already answers.
    public func continueWithoutMigration() {
        guard case .migrate = gate, let config, core == nil, startupTask == nil else { return }
        gate = nil
        startError = nil
        createCore(config: config)
    }

    private func createCore(config: MusterConfig) {
        #if os(macOS)
        PrivacyCover.shared.onHotKey = { [weak self] in
            guard let self, let core = self.core else { return }
            core.setCover(!self.vm.self_p.state.covered)
        }
        #endif
        do {
            core = try MusterCore(
                config: config,
                keys: keys,
                onViewModel: { [weak self] vm in
                    let queued = ProcessInfo.processInfo.systemUptime
                    Task { @MainActor [weak self] in
                        guard let self else { return }
                        let started = ProcessInfo.processInfo.systemUptime
                        self.vm = vm
                        let applied = ProcessInfo.processInfo.systemUptime
                        if vm.hasSessionLoad {
                            let marker = "\(vm.sessionLoad.traceID):\(vm.sessionLoad.historyReady)"
                            if self.appliedDiagnosticMarker != marker {
                                self.appliedDiagnosticMarker = marker
                                self.core?.sessionViewApplied(vm.sessionLoad,
                                    queueUS: UInt64(max(0, started - queued) * 1_000_000),
                                    applyUS: UInt64(max(0, applied - started) * 1_000_000))
                            }
                        }
                    }
                },
                onEffect: { [weak self] id, effect in
                    Task { @MainActor [weak self] in self?.perform(id: id, effect: effect) }
                }
            )
            started = true
            #if os(macOS)
            core?.desktopUpdate(AutoUpdatePreference.enabled() ? .autoOn : .autoOff)
            #endif
        } catch {
            startError = "\(error)"
        }
    }

    /// Runs `begin` the first time it is asked and returns whether it ran.
    /// The app delegate at launch and the window's `.task` both ask, and a
    /// window opened later must not check again and clear a gate or an
    /// error: after the first start, only the person's `retry()`,
    /// `startService()` and `continueWithoutMigration()` start again
    /// (archived ADR 0437 §1).
    @discardableResult
    public func startOnce(_ begin: () -> Void) -> Bool {
        guard !startRequested else { return false }
        startRequested = true
        begin()
        return true
    }

    /// Tries again with the same configuration (a desktop whose musterd was
    /// not running yet).
    public func retry() {
        guard let config, core == nil else { return }
        if let desktop {
            start(config: config, desktop: desktop)
        } else {
            start(config: config, prepare: preparation)
        }
    }

    public func lifecycle(_ phase: ScenePhase) {
        switch phase {
        case .active: core?.lifecycle(.foreground)
        case .background: core?.lifecycle(.background)
        default: break
        }
    }

    public func networkChanged() {
        core?.lifecycle(.networkChanged)
    }

    /// The scanner or paste sheet finished.
    public func scanned(_ text: String?) {
        guard let id = scanRequest else { return }
        scanRequest = nil
        if let text, !text.isEmpty {
            core?.answer(effect: id, ok: true, text: text)
        } else {
            core?.answer(effect: id, ok: false)
        }
    }

    // MARK: Effects

    private func perform(id: UInt64, effect: Effect) {
        guard let core else { return }
        switch effect.ef {
        case .sendDiagnostic:
            break // Stored by the core adapter before UI dispatch.
        case .activateNetwork(let request):
            #if os(iOS)
            NetworkActivation.start(address: request.address, port: request.port, timeoutMS: request.timeoutMs) { ok, error in
                core.answer(effect: id, ok: ok, error: error)
            }
            #else
            core.answer(effect: id, ok: false, error: "No network activation adapter on this platform") // i18n: log (Rust only logs it)
            #endif
        case .scanQr:
            #if os(macOS)
            // A Mac has no camera flow: an invite on the pasteboard is taken
            // at once, otherwise the paste sheet asks for one.
            if let text = NSPasteboard.general.string(forType: .string)?
                .trimmingCharacters(in: .whitespacesAndNewlines),
               text.hasPrefix("muster1:")
            {
                core.answer(effect: id, ok: true, text: text)
                return
            }
            #endif
            scanRequest = id
        case .authenticate(let request):
            authenticating = request.reason
            Task {
                defer { self.authenticating = nil }
                do {
                    let signature = try await keys.presenceSign(request.message, reason: request.reason)
                    core.answer(effect: id, ok: true, data: signature)
                } catch {
                    core.answer(effect: id, ok: false, error: "\(error)")
                }
            }
        case .notify(let notify):
            Notifier.post(title: notify.title, body: notify.body, thread: notify.session)
            core.answer(effect: id, ok: true)
        case .cover(let cover):
            #if os(macOS)
            PrivacyCover.shared.set(cover.on)
            core.answer(effect: id, ok: true)
            #else
            core.answer(effect: id, ok: false, error: "no cover on this platform")
            #endif
        case .localAuth(let auth):
            Task {
                do {
                    try await LocalAuth.evaluate(reason: auth.reason)
                    core.answer(effect: id, ok: true)
                } catch {
                    core.answer(effect: id, ok: false, error: "\(error)")
                }
            }
        case .prepareDesktopUpdate:
            #if os(macOS)
            Task {
                do {
                    let wasActive = NSApp.isActive
                    try await DesktopUpdateLifecycle.prepare()
                    core.answer(effect: id, ok: true, text: wasActive && NSApp.isActive ? "foreground" : "background")
                } catch { core.answer(effect: id, ok: false, error: error.localizedDescription) }
            }
            #else
            core.answer(effect: id, ok: false, error: "Requires desktop update adapter") // i18n: diagnostic; Rust never asks this platform
            #endif
        case .finishDesktopUpdate(let finish):
            #if os(macOS)
            if finish.exit {
                core.answer(effect: id, ok: true)
                // The same exit as a restart: a sheet's modal session must
                // not hold the request while the updater waits (ADR 0018).
                DesktopRestart.quit()
            } else {
                DesktopUpdateLifecycle.restoreService()
                core.answer(effect: id, ok: true)
            }
            #else
            core.answer(effect: id, ok: false, error: "Requires desktop update adapter") // i18n: diagnostic; Rust never asks this platform
            #endif
        case .restartDesktop:
            #if os(macOS)
            do {
                NSLog("muster: restart: effect received")
                try DesktopRestart.schedule()
                core.answer(effect: id, ok: true)
                // Leave the modal session before terminating: AppKit can
                // otherwise defer the request and the relauncher waits
                // without opening a new app (ADR 0018).
                core.desktopSetup(.dismiss)
                Task { @MainActor in
                    try? await Task.sleep(nanoseconds: 150_000_000)
                    DesktopRestart.quit()
                }
            } catch {
                core.answer(effect: id, ok: false, error: error.localizedDescription)
            }
            #else
            core.answer(effect: id, ok: false, error: "Requires desktop restart adapter") // i18n: diagnostic; Rust never asks this platform
            #endif
        case .authorizeDesktopHelper:
            #if os(macOS)
            do {
                try DesktopHelper.register(openSettings: true)
                core.answer(effect: id, ok: true)
            } catch {
                core.answer(effect: id, ok: false, error: error.localizedDescription)
            }
            #else
            core.answer(effect: id, ok: false, error: "Requires macOS") // i18n: diagnostic; Rust never asks this platform
            #endif
        case .fileGuard(let request):
            #if os(macOS)
            FileGuardAdapter.shared.perform(request) { ok, error, facts in
                core.answer(effect: id, ok: ok, error: error, data: (try? facts.serializedData()) ?? Data())
            }
            #else
            core.answer(effect: id, ok: false, error: "Requires macOS") // i18n: diagnostic; Rust never asks this platform
            #endif
        case .openURL(let open):
            if let url = URL(string: open.url) {
                #if os(iOS)
                UIApplication.shared.open(url)
                #elseif os(macOS)
                NSWorkspace.shared.open(url)
                #endif
                core.answer(effect: id, ok: true)
            } else {
                core.answer(effect: id, ok: false, error: "bad url")
            }
        case .copyText(let copy):
            // The menu bar and Settings copy a path or a diagnostic line
            // (ADR 0017).
            copyToPasteboard(copy.text)
            core.answer(effect: id, ok: true)
        case .playSpeech(let data):
            reader.stopSpeaking(at: .immediate)
            speechPlayer?.stop()
            speechPlayer = try? AVAudioPlayer(data: data)
            core.answer(effect: id, ok: speechPlayer?.play() == true)
        case .cancelTranslation(let cancelled):
            translations.removeAll { $0.id == cancelled }
            core.answer(effect: id, ok: true)
        case .translateOnDevice(let request):
            if #available(iOS 18, macOS 15, *) {
                translations.append(TranslationTask(id: id, request: request))
            } else {
                core.answer(effect: id, ok: false)
            }
        case .speakOnDevice(let request):
            guard let utterances = Self.utterances(request) else {
                core.answer(effect: id, ok: false)
                return
            }
            speechPlayer?.stop()
            reader.stopSpeaking(at: .immediate)
            for utterance in utterances { reader.speak(utterance) }
            core.answer(effect: id, ok: true)
        case .transcribeSpeech(let request):
            // The composer's recording, recognized on this device (ADR 0010);
            // Rust words whatever the facts say.
            #if canImport(Speech)
            Task {
                let facts = await SpeechTranscriber.transcribe(request)
                core.answer(effect: id, ok: true, data: (try? facts.serializedData()) ?? Data())
            }
            #else
            core.answer(effect: id, ok: false, error: "Requires Apple's Speech framework") // i18n: diagnostic; Rust never asks this platform
            #endif
        case .none:
            core.answer(effect: id, ok: false, error: "unknown effect")
        }
    }
}

extension MusterModel {
    static func utterances(_ request: Muster_App_DeviceSpeech) -> [AVSpeechUtterance]? {
        guard !request.runs.isEmpty else { return nil }
        var utterances: [AVSpeechUtterance] = []
        for run in request.runs {
            guard let voice = AVSpeechSynthesisVoice(language: run.locale) else { return nil }
            let utterance = AVSpeechUtterance(string: run.text)
            utterance.voice = voice
            utterances.append(utterance)
        }
        return utterances
    }
}

// MARK: - Platform pieces the effects use

enum Notifier {
    static func post(title: String, body: String, thread: String) {
        #if canImport(UserNotifications)
        let center = UNUserNotificationCenter.current()
        center.requestAuthorization(options: [.alert, .sound]) { granted, _ in
            guard granted else { return }
            let content = UNMutableNotificationContent()
            content.title = title
            content.body = body
            content.threadIdentifier = thread
            content.sound = .default
            center.add(UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
        }
        #endif
    }
}

/// Holds the Mac awake while the privacy cover is up; released on deinit.
final class KeepAwake {
    #if os(macOS)
    private var assertion: IOPMAssertionID = 0
    private var system: IOPMAssertionID = 0
    /// `system`: also keep the machine from idle-sleeping (the privacy
    /// cover, where nobody is at the keyboard for a long time).
    init(system: Bool = false) {
        IOPMAssertionCreateWithName(
            kIOPMAssertionTypeNoDisplaySleep as CFString,
            IOPMAssertionLevel(kIOPMAssertionLevelOn),
            "Muster" as CFString,
            &assertion
        )
        if system {
            IOPMAssertionCreateWithName(
                kIOPMAssertionTypeNoIdleSleep as CFString,
                IOPMAssertionLevel(kIOPMAssertionLevelOn),
                "Muster privacy cover" as CFString, // i18n: power assertion name (pmset diagnostics)
                &self.system
            )
        }
    }
    deinit {
        IOPMAssertionRelease(assertion)
        if system != 0 { IOPMAssertionRelease(system) }
    }
    #else
    init() {}
    #endif
}

/// Touch ID / password through LocalAuthentication; the answer is yes or no.
enum LocalAuth {
    static func evaluate(reason: String) async throws {
        #if canImport(LocalAuthentication)
        let context = LAContext()
        context.localizedReason = reason
        try await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)
        #else
        throw MusterKeyError.unavailable("no local authentication on this platform")
        #endif
    }
}

#if os(macOS)
import Carbon.HIToolbox

/// The privacy cover (the old app's "locked use"): a black, non-activating
/// panel above everything on every display, the machine kept awake, and a
/// global ⌃⌥⌘L to raise it or ask to drop it. The session is not locked,
/// so the desktop apps stay reachable for remote control; only the daemon
/// decides whether the cover is up, this class draws what it is told.
@MainActor
final class PrivacyCover {
    static let shared = PrivacyCover()
    var onHotKey: (() -> Void)?
    private var panels: [CGDirectDisplayID: NSPanel] = [:]
    private var awake: KeepAwake?
    private var hotKey: EventHotKeyRef?
    private var handler: EventHandlerRef?
    private var screensObserver: Any?

    private init() {
        registerHotKey()
        screensObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main
        ) { [weak self] _ in Task { @MainActor in self?.reconcile() } }
    }

    func set(_ on: Bool) {
        if on {
            if awake == nil { awake = KeepAwake(system: true) }
            reconcile()
            NSCursor.hide()
        } else {
            panels.values.forEach { $0.orderOut(nil) }
            panels.removeAll()
            awake = nil
            NSCursor.unhide()
        }
    }

    private func reconcile() {
        guard awake != nil else { return }
        let screens = Dictionary(uniqueKeysWithValues: NSScreen.screens.map { (displayID(of: $0), $0) })
        for id in panels.keys where screens[id] == nil {
            panels.removeValue(forKey: id)?.orderOut(nil)
        }
        for (id, screen) in screens {
            let panel = panels[id] ?? makePanel(for: screen)
            panels[id] = panel
            panel.setFrame(screen.frame, display: true)
            panel.orderFrontRegardless()
        }
    }

    private func makePanel(for screen: NSScreen) -> NSPanel {
        let panel = NSPanel(
            contentRect: screen.frame, styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered, defer: false, screen: screen
        )
        panel.backgroundColor = .black
        panel.isOpaque = true
        panel.hasShadow = false
        panel.ignoresMouseEvents = true
        panel.hidesOnDeactivate = false
        panel.isReleasedWhenClosed = false
        panel.animationBehavior = .none
        panel.level = NSWindow.Level(rawValue: Int(CGShieldingWindowLevel()) + 1)
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        panel.sharingType = .none
        return panel
    }

    private func displayID(of screen: NSScreen) -> CGDirectDisplayID {
        (screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value ?? 0
    }

    /// ⌃⌥⌘L, registered with Carbon: no permission needed, works while covered.
    private func registerHotKey() {
        var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        let status = InstallEventHandler(GetApplicationEventTarget(), { _, _, _ in
            Task { @MainActor in PrivacyCover.shared.onHotKey?() }
            return noErr
        }, 1, &spec, nil, &handler)
        guard status == noErr else { return }
        let id = EventHotKeyID(signature: OSType(0x4D555354), id: 1)  // "MUST"
        RegisterEventHotKey(UInt32(kVK_ANSI_L), UInt32(controlKey | optionKey | cmdKey), id, GetApplicationEventTarget(), 0, &hotKey)
    }
}
#endif

#if os(macOS)
extension MusterModel {
    /// Muster.app's start, once per process (archived ADR 0437 §1): file logging,
    /// the root helper's registration, then the desktop start against this
    /// Mac's musterd. The app delegate calls it at launch, so the core runs
    /// whether or not a window opens; the window's `.task` calls it too and
    /// finds it done.
    public func startOnce() {
        startOnce {
            MusterRuntime.initFileLogging(level: 3)
            DesktopHelper.registerIfInstalled()
            let socket = MusterPaths.daemonSocket.path
            // Only the installed app touches launchd; a development
            // build waits for a daemon started by hand.
            let managed = MacInstall.isInstalled
            start(config: .desktop(dir: MusterPaths.stateDirectory, socket: MusterPaths.daemonSocket), desktop: DesktopLaunch(
                managed: managed,
                check: {
                    try await Task.detached {
                        try MusterRuntime.checkDesktop(socket: socket, managed: managed, automatic: managed, action: { DaemonAgent.perform($0) })
                    }.value
                },
                prepare: {
                    try await Task.detached {
                        try MusterRuntime.prepareDesktop(socket: socket, managed: managed, action: { DaemonAgent.perform($0) })
                    }.value
                }))
        }
    }
}
#endif

/// The device name and a state directory the platform provides.
public enum MusterPaths {
    public static var stateDirectory: URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? FileManager.default.temporaryDirectory
        let dir = base.appendingPathComponent("Muster", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    #if os(macOS)
    /// musterd's state directory on this Mac, the same the daemon computes
    /// (musterd::paths): $MUSTER_DIR, else ~/Library/Application Support/Muster.
    public static var daemonDirectory: URL {
        if let dir = ProcessInfo.processInfo.environment["MUSTER_DIR"], !dir.isEmpty {
            return URL(fileURLWithPath: dir, isDirectory: true)
        }
        return stateDirectory
    }

    /// musterd's socket on this Mac.
    public static var daemonSocket: URL {
        daemonDirectory.appendingPathComponent("musterd.sock")
    }

    #endif

    public static var deviceName: String {
        #if os(iOS)
        return UIDevice.current.name
        #elseif os(macOS)
        return Host.current().localizedName ?? "Mac"
        #else
        return "device"
        #endif
    }
}
#endif
