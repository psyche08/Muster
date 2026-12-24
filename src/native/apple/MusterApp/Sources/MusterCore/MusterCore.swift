// The typed face of the core: Intents in, ViewModels and Effects out, as
// the protobuf messages of app.proto. The shell never interprets what it
// renders; it forwards what the user did and what the platform answered.
import Foundation
import SwiftProtobuf

public typealias ViewModel = Muster_App_ViewModel
public typealias Intent = Muster_App_Intent
public typealias Effect = Muster_App_Effect
public typealias Screen = Muster_App_Screen
public typealias Lifecycle = Muster_App_Lifecycle

public final class MusterCore: MusterShell {
    #if os(macOS) || os(iOS)
    public let remoteVideo = RemoteVideo()
    #endif
    public let composerDraft = ComposerDraftSource()
    public let keys: MusterKeys
    private(set) var runtime: MusterRuntime!
    private let onViewModel: (ViewModel) -> Void
    private let onEffect: (UInt64, Effect) -> Void
    private let diagnosticLock = NSLock()
    private var decodedMarker = ""

    /// Starts a core. `onViewModel` and `onEffect` run on the core's own
    /// threads; hop to the main actor before touching views.
    public init(
        config: MusterConfig,
        keys: MusterKeys,
        onViewModel: @escaping (ViewModel) -> Void,
        onEffect: @escaping (UInt64, Effect) -> Void
    ) throws {
        self.keys = keys
        self.onViewModel = onViewModel
        self.onEffect = onEffect
        runtime = try MusterRuntime(configJSON: try config.json(), shell: self)
    }

    public var version: String { MusterRuntime.version }

    public func shutdown() {
        runtime.shutdown()
    }

    // MARK: Intents

    public func send(_ it: Intent.OneOf_It) {
        var intent = Intent()
        intent.it = it
        send(intent)
    }

    public func send(_ intent: Intent) {
        let intent = composerDraft.attaching(to: intent)
        guard let bytes = try? intent.serializedData() else { return }
        runtime.send(intentBytes: bytes)
    }

    public func lifecycle(_ event: Lifecycle) {
        runtime.lifecycle(UInt32(event.rawValue))
    }

    /// The answer to an effect. `data` carries a signature, `text` a scan.
    public func answer(effect id: UInt64, ok: Bool, error: String = "", data: Data = Data(), text: String = "") {
        var result = Muster_App_EffectResult()
        result.ok = ok
        result.error = error
        result.data = data
        result.text = text
        guard let bytes = try? result.serializedData() else { return }
        runtime.send(effectID: id, resultBytes: bytes)
    }

    /// This device's key as an OpenSSH public key line, for the user to put
    /// in a server's authorized_keys (phones).
    public func sshPublicKeyLine() -> String? {
        runtime.sshPublicKeyLine()
    }

    // MARK: Convenience intents (each is one `OneOf_It`)

    public func openBrowser(device: String = "", draft: String = "") {
        send(.openBrowser(Muster_App_OpenBrowser.with { $0.device = device; $0.draft = draft }))
    }
    public func browserSetup(install: Bool = false) { send(.browserSetup(Muster_App_BrowserSetup.with { $0.install = install })) }
    public func browserRun(_ json: String) { send(.browserRun(Muster_App_BrowserRun.with { $0.json = json })) }

    public func refresh() { send(.refresh(Muster_App_Refresh())) }

    public func back() {
        send(.navigate(Muster_App_Navigate.with { $0.back = true }))
    }

    public func back(count: Int, expectedPath: [Screen]) {
        guard count > 0 else { return }
        send(.navigate(Muster_App_Navigate.with {
            $0.back = true; $0.backCount = UInt32(count); $0.expectedPath = expectedPath
        }))
    }

    public func navigate(to screen: Screen) {
        send(.navigate(Muster_App_Navigate.with { $0.screen = screen }))
    }

    /// Settings at one section; Rust resolves the page (archived ADR 0436 §9).
    public func openSettings(_ section: Muster_App_SettingsSection) {
        send(.openSettings(Muster_App_OpenSettings.with { $0.section = section }))
    }

    /// Whether the menu bar panel is open and the status item shown
    /// (ADR 0017); app-core stores both from every report.
    public func menuPanel(open: Bool, statusItemShown: Bool) {
        send(.menuPanel(Muster_App_MenuPanel.with { $0.open = open; $0.statusItemShown = statusItemShown }))
    }

    /// A menu bar button, by the key of the message that carries it and
    /// the action's id, both sent back unread (archived ADR 0436 §2.5).
    public func menuAction(rowKey: String, actionID: String, dontAsk: Bool = false) {
        send(.menuAction(Muster_App_MenuAction.with {
            $0.rowKey = rowKey; $0.actionID = actionID; $0.dontAsk = dontAsk
        }))
    }

    public func dismiss(toast id: String) {
        send(.dismiss(Muster_App_Dismiss.with { $0.toastID = id }))
    }

    public func createNetwork(name: String, cidr: String = "") {
        send(.createNetwork(Muster_App_CreateNetwork.with { $0.name = name; $0.vnetCidr = cidr }))
    }

    public func showInvite(ttlSeconds: UInt32 = 0) {
        send(.showInvite(Muster_App_ShowInvite.with { $0.ttlSecs = ttlSeconds }))
    }

    public func join(invite: String, deviceName: String, kind: String) {
        send(.joinNetwork(Muster_App_JoinNetwork.with {
            $0.inviteText = invite; $0.deviceName = deviceName; $0.deviceKind = kind
        }))
    }

    public func decideJoin(device: String, approve: Bool, scopes: [String] = [], reason: String = "") {
        send(.decideJoin(Muster_App_DecideJoin.with {
            $0.deviceID = device; $0.approve = approve; $0.scopes = scopes; $0.reason = reason
        }))
    }

    public func removeDevice(_ device: String) {
        send(.removeDevice(Muster_App_RemoveDevice.with { $0.deviceID = device }))
    }

    public func renameDevice(_ device: String, name: String) {
        send(.renameDevice(Muster_V1_NetworkRenameRequest.with { $0.deviceID = device; $0.name = name }))
    }

    public func setNetworkAccessMode(_ mode: String) {
        send(.setNetworkAccessMode(Muster_V1_NetworkSetAccessModeRequest.with { $0.mode = mode }))
    }

    public func setMemberPresence(_ device: String, revoke: Bool, grantLockedControl: Bool = false) {
        send(.setMemberPresence(Muster_V1_NetworkPresenceRequest.with {
            $0.deviceID = device
            $0.revoke = revoke
            $0.grantLockedControl = grantLockedControl
        }))
    }

    public func setScopes(device: String, scopes: [String], role: String, clearSavedPortRules: Bool = false) {
        send(.setScopes(Muster_App_SetScopes.with {
            $0.deviceID = device
            $0.scopes = scopes
            $0.role = role
            $0.clearSavedPortRules_p = clearSavedPortRules
        }))
    }

    /// macOS: ask for the Accessibility permission that lets musterd drive
    /// the Claude desktop app (the OS prompts; the pane opens).
    public func requestAccessibility() {
        send(.requestAccessibility(Muster_App_RequestAccessibility()))
    }

    /// macOS: ask for the Screen Recording permission musterd needs to look
    /// at an app window after a native send fails (the OS prompts once per
    /// denial; the pane opens).
    public func requestScreenRecording() {
        send(.requestScreenRecording(Muster_App_RequestScreenRecording()))
    }

    /// macOS: ask for Automation over the terminal source this Mac offers,
    /// and for iTerm2's Python API where that is the source.
    public func requestTerminalAuthorization() {
        send(.requestTerminalAuthorization(Muster_App_RequestTerminalAuthorization()))
    }

    public func setBlackout(_ on: Bool, device: String) {
        send(.setBlackout(Muster_App_SetCover.with { $0.on = on; $0.deviceID = device }))
    }

    /// The privacy cover: this desktop's (device empty) or a member's.
    public func setRequireLockedUseAuth(_ required: Bool) {
        send(.setRequireLockedUseAuth(required))
    }

    public func setCover(_ on: Bool, device: String = "") {
        send(.setCover(Muster_App_SetCover.with { $0.on = on; $0.deviceID = device }))
    }

    public func shareDesktop(with device: String, mouse: Bool) {
        send(.desktopSession(Muster_V1_DesktopSessionRequest.with {
            $0.device = device
            $0.action = mouse ? .shareMouse(Muster_V1_Ack()) : .shareView(Muster_V1_Ack())
        }))
    }

    public func rememberDesktopAccess(for device: String, access: Muster_V1_DesktopAccess) {
        send(.desktopSession(Muster_V1_DesktopSessionRequest.with {
            $0.device = device
            $0.action = .rememberAccess(access)
        }))
    }

    public func stopSharingDesktop(with device: String) {
        send(.endDesktopSession(device))
    }

    /// A key typed on the phone's Remote keyboard; the core turns it into
    /// the session's key transitions or text.
    public func remoteType(device: String, session: UInt64, _ input: Muster_App_RemoteType.OneOf_Input) {
        send(.remoteType(Muster_App_RemoteType.with { $0.device = device; $0.session = session; $0.input = input }))
    }

    public func setRelay(_ relay: String) {
        send(.setRelay(Muster_App_SetRelay.with { $0.relay = relay }))
    }

    #if os(macOS)
    public func setOrcaSeparateHistory(_ enabled: Bool) {
        send(.setOrcaSeparateHistory(enabled))
    }
    #endif

    public func editApplicationAccess(bundleID: String, enabled: Bool) {
        send(.editApplicationAccess(Muster_App_EditApplicationAccess.with {
            $0.bundleID = bundleID
            $0.enabled = enabled
        }))
    }

    public func setPolicy(_ policy: Muster_V1_Policy) {
        send(.setPolicy(Muster_App_SetPolicy.with { $0.policy = policy }))
    }

    public func selectDevice(_ device: String) {
        send(.selectDevice(Muster_App_SelectDevice.with { $0.deviceID = device }))
    }

    public func openAgents(device: String = "") { send(.openAgents(Muster_App_OpenAgents.with { $0.deviceID = device })) }

    public func agentOrganize(_ rowKey: String, action: Muster_V1_AgentOrganizeRequest.Action, section: String = "", name: String = "") {
        send(.agentOrganize(Muster_App_AgentOrganize.with { $0.rowKey = rowKey; $0.action = action; $0.sectionID = section; $0.name = name }))
    }
    /// Ends the idle process behind one session (ADR 0008): a catalog row's
    /// key or the open chat's `endProcessKey`, captured when the confirmation
    /// opened. Rust re-checks it, sends the request and shows the result.
    public func agentEndProcess(_ key: String) {
        send(.agentEndProcess(Muster_App_AgentEndProcess.with { $0.rowKey = key }))
    }
    public func agentCatalogAction(_ kind: Muster_App_AgentCatalogAction.Kind, value: String) {
        send(.agentCatalogAction(Muster_App_AgentCatalogAction.with { $0.kind = kind; $0.value = value }))
    }

    public func createOrcaSession(device: String, directory: String, agent: String, catbossModel: String = "") {
        send(.orcaCreate(Muster_App_OrcaCreate.with { $0.deviceID = device; $0.directory = directory; $0.agent = agent; $0.catbossModel = catbossModel }))
    }
    /// A new Code mode session in the provider's own desktop app on that Mac, started by its first message.
    public func createDesktopSession(device: String, provider: String, directory: String, prompt: String) {
        send(.nativeCreate(Muster_App_NativeCreate.with { $0.deviceID = device; $0.provider = provider; $0.directory = directory; $0.prompt = prompt }))
    }
    /// The new-session form (ADR 0020): a device or provider was chosen
    /// (empty keeps Rust's choice), a folder opened, or the session asked for.
    public func newSessionSelect(device: String = "", provider: String = "") {
        send(.newSessionSelect(Muster_App_NewSessionSelect.with { $0.deviceID = device; $0.provider = provider }))
    }
    /// Report a problem (ADR 0022): open on a device with sessions chosen,
    /// have the device prepare it for review, publish it, or close.
    public func reportOpen(device: String = "", sessions: [String] = []) {
        send(.report(Muster_App_ReportAction.with { $0.kind = .open; $0.deviceID = device; $0.sessions = sessions }))
    }
    public func reportPrepare(device: String, sessions: [String], description: String, logs: Bool) {
        send(.report(Muster_App_ReportAction.with {
            $0.kind = .prepare; $0.deviceID = device; $0.sessions = sessions
            $0.description_p = description; $0.logs = logs
        }))
    }
    public func reportSubmit(title: String) {
        send(.report(Muster_App_ReportAction.with { $0.kind = .submit; $0.title = title }))
    }
    public func reportClose() {
        send(.report(Muster_App_ReportAction.with { $0.kind = .close }))
    }
    public func newSessionBrowse(device: String, path: String) {
        send(.newSessionBrowse(Muster_App_NewSessionBrowse.with { $0.deviceID = device; $0.path = path }))
    }
    public func createSession(device: String, provider: String, directory: String, model: String, effort: String = "", prompt: String, catboss: Bool, autoTranslation: Bool? = nil) {
        send(.newSessionCreate(Muster_App_NewSessionCreate.with {
            $0.deviceID = device; $0.provider = provider; $0.directory = directory
            $0.model = model; $0.effort = effort; $0.prompt = prompt; $0.catboss = catboss
            if let autoTranslation { $0.autoTranslation = autoTranslation }
        }))
    }
    public func openAgent(_ session: String, device: String = "") {
        send(.openAgent(Muster_App_OpenAgent.with { $0.session = session; $0.deviceID = device }))
    }

    /// The Chat tab: `provider` "claude" (the Claude app) or "codex" (the
    /// ChatGPT app), "" for the last one. The core picks the Mac.
    public func openDesktopChats(provider: String = "") {
        send(.openDesktopChats(Muster_App_OpenDesktopChats.with { $0.provider = provider }))
    }

    /// A listed conversation by session id, or a new one (""); `onDesktop`
    /// shows a new one on the Mac now instead of with its first message.
    public func desktopChatOpen(_ chat: String, onDesktop: Bool = false) {
        send(.desktopChatOpen(Muster_App_DesktopChatOpen.with { $0.chat = chat; $0.desktop = onDesktop }))
    }

    /// The open desktop chat's model / effort choices, read from the Mac.
    public func chatOptionsLoad() { send(.chatOptionsLoad(Muster_App_ChatOptionsLoad())) }
    public func sideChat(end: Bool = false) { send(.sideChatAction(.with { $0.end = end })) }
    public func composerComplete() { send(.composerComplete(Muster_App_ComposerComplete())) }

    /// Chooses a model and/or effort by name exactly as the Mac offered it.
    public func chatSetOptions(model: String = "", effort: String = "") {
        send(.chatSetOptions(Muster_App_ChatSetOptions.with { $0.model = model; $0.effort = effort }))
    }

    /// `releaseUnconfirmed`: the visible notice token for an explicit retry.
    /// Shared Rust validates and consumes it through the ordinary send path.
    public func agentSend(_ text: String, attachments: [Muster_V1_AgentAttachment] = [], draftID: String = "",
                          releaseUnconfirmed: String = "") {
        send(.agentSend(Muster_App_AgentSend.with {
            $0.text = text; $0.attachments = attachments; $0.draftID = draftID
            $0.releaseUnconfirmed = releaseUnconfirmed
        }))
    }

    public func agentRespond(interaction: String, option: String = "", answer: String = "", answers: [Muster_V1_QuestionAnswer] = []) {
        send(.agentRespond(Muster_App_AgentRespond.with {
            $0.interaction = interaction; $0.option = option; $0.answer = answer; $0.answers = answers
        }))
    }

    public func multicaBrowse(_ request: Muster_V1_MulticaBrowseRequest) {
        var intent = Muster_App_Intent()
        intent.multicaBrowse = request
        send(intent)
    }

    public func multicaSelect(_ device: String) { send(.multicaSelect(.with { $0.deviceID = device })) }
    public func multicaMutate(_ request: Muster_V1_MulticaMutation) { send(.multicaMutation(request)) }
    public func multicaAcknowledgeMutation() { send(.multicaMutationAcknowledge(true)) }
    public func multicaService(_ request: Muster_V1_MulticaServiceRequest) { send(.multicaService(request)) }

    public func multica(_ request: Muster_V1_MulticaRequest) { send(.multica(request)) }
    /// Settings › Integrations › AX agent (archived ADR 0534 D5): GET, SAVE, TEST
    /// and CLEAR_KEY to this Mac's musterd. Rust drops SESSION.
    public func axAgent(_ request: Muster_V1_AxAgentRequest) { send(.axAgent(request)) }
    /// macOS file protection (ADR 0023): Shared Rust validates `rule`.
    /// `data`: a policy file's bytes for IMPORT (ADR 0023).
    public func fileGuard(_ action: Muster_App_FileGuardAction.Action, ruleID: String = "",
                          rule: Muster_App_FileGuardRuleView? = nil, data: Data = Data()) {
        send(.fileGuard(.with {
            $0.action = action
            $0.ruleID = ruleID
            if let rule { $0.rule = rule }
            $0.data = data
        }))
    }

    /// Voice input's settings (ADR 0010); the API key goes out once and never comes back.
    public func voiceInput(_ request: Muster_V1_VoiceInputRequest) { send(.voiceInput(request)) }
    /// One composer recording; the open chat's `voice` answers with the text for `id`.
    public func voiceTranscribe(id: String, audio: Data, mediaType: String) {
        send(.voiceTranscribe(.with { $0.id = id; $0.audio = audio; $0.mediaType = mediaType }))
    }

    public func desktopUpdate(_ action: Muster_App_DesktopUpdateAction.Action) { send(.desktopUpdateAction(.with { $0.action = action })) }
    /// The answer to the phone update reminder (ADR 0021).
    public func appUpdate(_ action: Muster_App_AppUpdateAction.Action) { send(.appUpdateAction(.with { $0.action = action })) }
    /// The display language changed: "en" or "zh-Hans" (ADR 0018).
    public func setLocale(_ tag: String) { send(.setLocale(tag)) }
    public func desktopSetup(_ action: Muster_App_DesktopSetupAction.Action) { send(.desktopSetupAction(.with { $0.action = action })) }
    public func setDeviceLockedUse(_ on: Bool, device: String) {
        send(.setDeviceLockedUse(Muster_App_SetDeviceLockedUse.with { $0.on = on; $0.deviceID = device }))
    }

    public func cancelLockedUse() { send(.cancelLockedUse(Muster_App_CancelLockedUse())) }
    public func ignoreAgentSend(token: String) {
        send(.resolveAgentSend(Muster_App_ResolveAgentSend.with { $0.token = token; $0.dismiss = true }))
    }

    public func resolveAgentSend(token: String, delivered: Bool) {
        send(.resolveAgentSend(Muster_App_ResolveAgentSend.with { $0.token = token; $0.delivered = delivered }))
    }

    public func agentInterrupt() { send(.agentInterrupt(Muster_App_AgentInterrupt())) }

    public func agentLoadEarlier(all: Bool = false, latest: Bool = false, newer: Bool = false) { var r = Muster_App_AgentLoadEarlier(); r.all = all; r.latest = latest; r.newer = newer; send(.agentLoadEarlier(r)) }

    /// Loads a collapsed turn's steps when its Worked group is expanded (ADR 0010).
    public func agentLoadWork(_ block: String) { send(.agentLoadWork(Muster_App_AgentLoadWork.with { $0.block = block })) }

    public func openTerminals(device: String = "") { send(.openTerminals(Muster_App_OpenTerminals.with { $0.deviceID = device })) }

    public func openTerminal(_ session: String, device: String = "") {
        send(.openTerminal(Muster_App_OpenTerminal.with { $0.session = session; $0.deviceID = device }))
    }

    public func terminalKey(_ key: TerminalKey) {
        send(.terminalKey(Muster_App_TerminalKey.with { $0.key = key.rawValue }))
    }

    public func terminalText(_ text: String) {
        send(.terminalText(Muster_App_TerminalText.with { $0.text = text }))
    }

    /// Sends diagnostics (the performance log the shell read) to a member,
    /// which saves them under /tmp/muster-reports; the result is a toast.
    public func uploadDiagnostics(device: String, kind: String = "performance", data: Data) {
        send(.uploadDiagnostics(Muster_App_UploadDiagnostics.with {
            $0.deviceID = device; $0.kind = kind; $0.data = data
        }))
    }

    /// Clipboard text for the terminal; the core decides how it is typed.
    public func terminalPaste(_ text: String) {
        send(.terminalPaste(Muster_App_TerminalPaste.with { $0.text = text }))
    }

    public func codeAction(_ action: Muster_App_CodeAction.Action, id: String = "", autoReturn: Bool = true) {
        send(.codeAction(Muster_App_CodeAction.with { $0.action = action; $0.id = id; $0.autoReturn = autoReturn }))
    }
    public func sessionTerminal(_ action: Muster_App_SessionTerminalAction.Action) {
        send(.sessionTerminalAction(Muster_App_SessionTerminalAction.with { $0.action = action }))
    }

    public func terminalCreate(profile: String = "", source: String = "", attachManaged: Bool = false) {
        send(.terminalCreate(Muster_App_TerminalCreate.with {
            $0.profile = profile; $0.source = source; $0.attachManaged = attachManaged
        }))
    }

    public func terminalResize(cols: UInt32, rows: UInt32) {
        send(.terminalResize(Muster_App_TerminalResize.with { $0.cols = cols; $0.rows = rows }))
    }

    public func openSsh(port: UInt32 = 0, user: String, cols: UInt32, rows: UInt32) {
        send(.openSsh(Muster_App_OpenSsh.with { $0.port = port; $0.user = user; $0.cols = cols; $0.rows = rows }))
    }

    public func closeTerminal() { send(.closeTerminal(Muster_App_CloseTerminal())) }

    public func openFiles(path: String = "") {
        send(.openFiles(Muster_App_OpenFiles.with { $0.path = path }))
    }

    public func openFileLink(_ url: String) {
        send(.openFileLink(Muster_App_OpenFileLink.with { $0.url = url }))
    }
    public func openChange(summary: String, path: String) {
        send(.openChange(Muster_App_OpenChange.with { $0.summaryID = summary; $0.path = path }))
    }
    public func openTranscriptImage(_ image: Muster_V1_TranscriptImage, preview: Data) {
        send(.openFile(Muster_App_OpenFile.with { $0.image = image; $0.preview = preview }))
    }

    public func openFile(path: String) {
        send(.openFile(Muster_App_OpenFile.with { $0.path = path }))
    }

    public func openGit(diffCommit: String = "") {
        send(.openGit(Muster_App_OpenGit.with { $0.diffCommit = diffCommit }))
    }

    /// The platform's push token: kind 1 APNs, 2 FCM, 3 HarmonyOS.
    public func setPushToken(kind: UInt32, token: Data) {
        send(.setPushToken(Muster_App_SetPushToken.with { $0.kind = kind; $0.token = token }))
    }

    // MARK: MusterShell

    public func onView(_ bytes: Data) {
        let decodeStart = ProcessInfo.processInfo.systemUptime
        guard let vm = try? ViewModel(serializedBytes: bytes) else { return }
        let decodeSeconds = ProcessInfo.processInfo.systemUptime - decodeStart
        #if os(iOS)
        PerformanceDiagnostics.shared.recordView(bytes: bytes.count, decodeSeconds: decodeSeconds,
            screen: vm.screen.rawValue, messages: Int(vm.chat.messageCount))
        #endif
        if vm.hasSessionLoad {
            let marker = "\(vm.sessionLoad.traceID):\(vm.sessionLoad.historyReady)"
            diagnosticLock.lock()
            let first = decodedMarker != marker
            decodedMarker = marker
            diagnosticLock.unlock()
            if first {
                sessionViewApplied(vm.sessionLoad, decodedOnly: true,
                    decodeUS: UInt64(max(0, decodeSeconds) * 1_000_000))
            }
        }
        onViewModel(vm)
    }

    /// A native timing observation; Rust validates the token against the active chat.
    public func sessionViewApplied(_ marker: Muster_App_SessionLoadMarker, decodedOnly: Bool = false,
                                  decodeUS: UInt64 = 0, queueUS: UInt64 = 0, applyUS: UInt64 = 0) {
        // Initial onView may run during MusterRuntime construction.
        guard runtime != nil else { return }
        send(.sessionViewApplied(Muster_App_SessionViewApplied.with {
            $0.traceID = marker.traceID; $0.historyReady = marker.historyReady
            $0.decodedOnly = decodedOnly; $0.decodeUs = decodeUS
            $0.queueUs = queueUS; $0.applyUs = applyUS
        }))
    }

    public func onEffect(id: UInt64, bytes: Data) {
        guard let effect = try? Effect(serializedBytes: bytes) else {
            answer(effect: id, ok: false, error: "undecodable effect")
            return
        }
        if case .sendDiagnostic(let record) = effect.ef {
            #if os(iOS)
            PerformanceDiagnostics.shared.recordSendDiagnostic(record.json)
            #elseif os(macOS)
            DesktopDiagnostics.shared.append(record.json)
            #endif
            return // Fire-and-forget: never acknowledges an application operation.
        }
        onEffect(id, effect)
    }

    public func hardwarePublicKey() -> Data? { keys.devicePublicKey }
    public func hardwareSign(_ message: Data) -> Data? { keys.deviceSign(message) }
    public func presencePublicKey() -> Data? { keys.presencePublicKey }
}
