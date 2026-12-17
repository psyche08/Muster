// What the app shows and does, for SwiftUI to observe. It starts the
// engine, polls its API every two seconds while it runs, follows the
// selected PR's session and live activity, and turns the user's actions
// into API calls. Reviews themselves happen in the engine.
import Foundation
import Observation

@MainActor
@Observable
public final class AppModel {
    public enum Phase: Equatable {
        case stopped
        /// No engine in the app and no REVIEW_AGENT_ENGINE.
        case missingEngine
        /// The config file does not exist yet.
        case needsConfig(URL)
        case starting
        case running(EngineReady)
        case failed(String)
    }

    public private(set) var phase: Phase = .stopped
    public private(set) var overview: Overview?
    public private(set) var selectedKey: String?
    public private(set) var detail: ReviewDetail?
    /// Live activity of the selected PR's current or last log.
    public private(set) var activity: [ActivityEntry] = []
    public private(set) var activityLog: String?
    public private(set) var memories: [Memory] = []
    public private(set) var knowledgeRepo: KnowledgeRepoStatus?
    /// The last failed call, shown until the next one succeeds.
    public private(set) var lastError: String?
    /// Output of the last engine command (init, codex-login).
    public private(set) var commandOutput = ""
    public private(set) var commandRunning = false

    public var setup: EngineSetup
    /// Also poll memories and the knowledge repository (the Memory window is open).
    public var wantsMemories = false

    /// A review that was running finished: a round, or an answer to a message.
    @ObservationIgnored public var onReviewFinished: ((ReviewSummary) -> Void)?

    @ObservationIgnored private var engine: EngineProcess?
    @ObservationIgnored private var client: EngineClient?
    @ObservationIgnored private var pollTask: Task<Void, Never>?
    @ObservationIgnored private var activityOffset = 0
    /// A PR opened from the app, selected as soon as the engine lists it.
    @ObservationIgnored private var pendingSelection: String?
    @ObservationIgnored private let pollInterval: UInt64

    public static let activityLimit = 2000

    public init(setup: EngineSetup, pollInterval: TimeInterval = 2) {
        self.setup = setup
        self.pollInterval = UInt64(pollInterval * 1_000_000_000)
    }

    public var isRunning: Bool { ready != nil }

    /// The running engine's ready line.
    public var ready: EngineReady? {
        if case let .running(ready) = phase { return ready }
        return nil
    }

    public var selectedSummary: ReviewSummary? {
        overview?.reviews.first { $0.key == selectedKey }
    }

    // MARK: Engine

    public func start() async {
        switch phase {
        case .starting, .running: return
        default: break
        }
        lastError = nil
        guard let launch = setup.appLaunch else {
            phase = .missingEngine
            return
        }
        guard FileManager.default.fileExists(atPath: setup.config.path) else {
            phase = .needsConfig(setup.config)
            return
        }
        phase = .starting
        let engine = EngineProcess(launch)
        let id = ObjectIdentifier(engine)
        self.engine = engine
        do {
            let ready = try await engine.start { [weak self] status, log in
                Task { @MainActor in self?.engineStopped(id, status: status, log: log) }
            }
            guard self.engine === engine else {
                engine.stop()   // stopped or restarted while it was starting
                return
            }
            client = EngineClient(ready: ready)
            phase = .running(ready)
            await refresh()
            startPolling()
        } catch {
            guard self.engine === engine else { return }
            self.engine = nil
            phase = .failed(error.localizedDescription)
        }
    }

    /// Stops the engine and waits for it (at most a few seconds).
    public func stop() {
        pollTask?.cancel()
        pollTask = nil
        let engine = self.engine
        self.engine = nil
        client = nil
        phase = .stopped
        engine?.stop()
    }

    public func restart() async {
        stop()
        await start()
    }

    /// Uses another config file and restarts the engine with it.
    public func useConfig(_ url: URL) async {
        setup.config = url
        setup.environment["REVIEW_AGENT_CONFIG"] = url.path
        await restart()
    }

    /// Writes a starter config (`review-agent init`) and starts the engine on it.
    public func createStarterConfig(language: String) async {
        guard let status = await runCommand(["init", "--language", language]) else { return }
        if status == 0 {
            await start()
        } else {
            phase = .failed(commandOutput)
        }
    }

    /// Runs `review-agent -c <config> <arguments…>`; its output goes to
    /// commandOutput as it comes. Nil when it could not run.
    @discardableResult
    public func runCommand(_ arguments: [String], input: String? = nil) async -> Int32? {
        guard let launch = setup.command(arguments) else {
            phase = .missingEngine
            return nil
        }
        commandOutput = ""
        commandRunning = true
        defer { commandRunning = false }
        let buffer = OutputBuffer()
        do {
            let status = try await EngineCommand.run(launch, input: input) { [weak self] text in
                buffer.append(text)
                // Read when the task runs: a late task must not put back older text.
                Task { @MainActor in self?.commandOutput = buffer.text }
            }
            commandOutput = buffer.text
            return status
        } catch {
            commandOutput = error.localizedDescription
            return nil
        }
    }

    private func engineStopped(_ id: ObjectIdentifier, status: Int32, log: String) {
        guard let engine, ObjectIdentifier(engine) == id else { return }   // stopped on purpose
        pollTask?.cancel()
        pollTask = nil
        self.engine = nil
        client = nil
        phase = .failed("The engine stopped (status \(status)).\n" + Format.tail(log))
    }

    private func startPolling() {
        pollTask?.cancel()
        let interval = pollInterval
        pollTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: interval)
                guard !Task.isCancelled, let self else { return }
                await self.refresh()
            }
        }
    }

    // MARK: Reading

    /// Reloads the overview, the selected session and, if wanted, memories.
    public func refresh() async {
        guard let client else { return }
        do {
            let overview = try await client.overview()
            noticeFinished(before: self.overview, now: overview)
            if self.overview != overview { self.overview = overview }
            if let pending = pendingSelection, overview.reviews.contains(where: { $0.key == pending }) {
                pendingSelection = nil
                select(pending)
            } else if let key = selectedKey {
                try await loadDetail(key, client)
            }
            if wantsMemories {
                try await loadMemories(client)
            }
            lastError = nil
        } catch {
            lastError = error.localizedDescription
        }
    }

    public func select(_ key: String?) {
        guard key != selectedKey else { return }
        selectedKey = key
        detail = nil
        activity = []
        activityLog = nil
        activityOffset = 0
        guard let key, let client else { return }
        Task {
            do {
                try await loadDetail(key, client)
            } catch {
                lastError = error.localizedDescription
            }
        }
    }

    public func loadMemories() async {
        guard let client else { return }
        do {
            try await loadMemories(client)
        } catch {
            lastError = error.localizedDescription
        }
    }

    private func loadDetail(_ key: String, _ client: EngineClient) async throws {
        let detail = try await client.review(key: key)
        guard selectedKey == key else { return }
        if self.detail != detail { self.detail = detail }
        if detail.liveLog != activityLog {
            activityLog = detail.liveLog
            activity = []
            activityOffset = 0
        }
        guard let log = activityLog else { return }
        let from = activityOffset
        let page = try await client.activity(key: key, log: log, offset: from)
        // Another refresh may have read the same entries meanwhile.
        guard selectedKey == key, activityLog == log, activityOffset == from else { return }
        activityOffset = page.offset
        if !page.entries.isEmpty {
            activity = Array((activity + page.entries).suffix(Self.activityLimit))
        }
    }

    private func loadMemories(_ client: EngineClient) async throws {
        let memories = try await client.memories(status: nil)
        let repo = try await client.knowledgeRepo()
        if self.memories != memories { self.memories = memories }
        if knowledgeRepo != repo { knowledgeRepo = repo }
    }

    private func noticeFinished(before: Overview?, now: Overview) {
        guard let before, let onReviewFinished else { return }
        let wasRunning = Set(before.reviews.filter(\.running).map(\.key))
        for review in now.reviews where !review.running && wasRunning.contains(review.key) {
            onReviewFinished(review)
        }
    }

    // MARK: Acting

    /// Sends a message to the selected PR's session.
    public func send(_ text: String, mode: MessageMode) async -> Bool {
        guard let client, let key = selectedKey else { return false }
        return await act { _ = try await client.send(message: text, key: key, mode: mode) }
    }

    public func reviewNow() async {
        guard let client, let key = selectedKey else { return }
        await act { _ = try await client.reviewNow(key: key) }
    }

    public func feedback(finding: String, verdict: FeedbackVerdict, note: String) async {
        guard let client else { return }
        await act { _ = try await client.feedback(finding: finding, verdict: verdict, note: note) }
    }

    /// Queues the first review of a PR; the app selects it once the engine lists it.
    public func openPR(project: String, number: Int, title: String?, requirement: String?) async -> Bool {
        guard let client else { return false }
        let done = await act {
            _ = try await client.openPR(project: project, number: number, title: title, requirement: requirement)
        }
        if done {
            let key = "pr:\(project)#\(number)"
            if overview?.reviews.contains(where: { $0.key == key }) == true {
                select(key)
            } else {
                pendingSelection = key
            }
        }
        return done
    }

    public func setMemory(_ id: Int, status: MemoryStatus) async {
        guard let client else { return }
        if await act({ try await client.setMemory(id: id, status: status) }) {
            await loadMemories()
        }
    }

    public func knowledge(_ action: KnowledgeAction) async {
        guard let client else { return }
        if await act({ try await client.knowledge(action) }) {
            await loadMemories()
        }
    }

    @discardableResult
    private func act(_ work: () async throws -> Void) async -> Bool {
        do {
            try await work()
            lastError = nil
        } catch {
            lastError = error.localizedDescription
            return false
        }
        await refresh()
        return true
    }
}

/// Text collected from a command's output, read from any thread.
final class OutputBuffer: @unchecked Sendable {
    private let lock = NSLock()
    private var collected = ""

    func append(_ text: String) {
        lock.withLock { collected += text }
    }

    var text: String {
        lock.withLock { collected }
    }
}
