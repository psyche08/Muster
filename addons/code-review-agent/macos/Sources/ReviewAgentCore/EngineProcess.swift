// The engine as a child process: `review-agent -c <config> app --shell`.
// It prints one JSON ready line on stdout and then serves its API until
// this process (its parent) is gone or it gets SIGTERM. Its stderr is the
// engine's log: appended to a file, and the end kept to explain a failure.
import Foundation

public struct EngineLaunch: Sendable {
    public var executable: URL
    public var arguments: [String]
    public var environment: [String: String]
    /// Where the engine's stderr goes; nil keeps only the tail in memory.
    public var log: URL?

    public init(executable: URL, arguments: [String], environment: [String: String], log: URL?) {
        self.executable = executable
        self.arguments = arguments
        self.environment = environment
        self.log = log
    }

    /// The engine serving the app for one config file.
    public static func app(executable: URL, config: URL, environment: [String: String], log: URL?) -> EngineLaunch {
        EngineLaunch(executable: executable, arguments: ["-c", config.path, "app", "--shell"],
                     environment: environment, log: log)
    }
}

public final class EngineProcess: @unchecked Sendable {
    public let launch: EngineLaunch
    private let process = Process()
    private let lock = NSLock()
    private var stdoutBuffer = Data()
    private var stderrTail = Data()
    private var logHandle: FileHandle?
    private var waiting: CheckedContinuation<EngineReady, Error>?
    private var started = false
    private var exitHandler: (@Sendable (Int32, String) -> Void)?

    private static let tailLimit = 8192

    public init(_ launch: EngineLaunch) {
        self.launch = launch
    }

    public var processIdentifier: Int32 { process.processIdentifier }
    public var isRunning: Bool { process.isRunning }

    /// The last lines the engine wrote to stderr.
    public var recentLog: String {
        lock.withLock { String(decoding: stderrTail, as: UTF8.self) }
    }

    /// Starts the engine and returns its ready line. `onExit` runs (on any
    /// thread) when the engine stops after having started, with its status
    /// and the end of its log.
    public func start(timeout: TimeInterval = 90, onExit: (@Sendable (Int32, String) -> Void)? = nil) async throws -> EngineReady {
        lock.withLock {
            precondition(!started, "an EngineProcess starts once")
            started = true
            exitHandler = onExit
        }

        process.executableURL = launch.executable
        process.arguments = launch.arguments
        process.environment = launch.environment
        process.standardInput = FileHandle(forReadingAtPath: "/dev/null")
        let stdout = Pipe()
        let stderr = Pipe()
        process.standardOutput = stdout
        process.standardError = stderr
        logHandle = launch.log.flatMap(Self.openLog)

        stdout.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            if data.isEmpty { handle.readabilityHandler = nil }
            self?.received(stdout: data)
        }
        stderr.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            if data.isEmpty { handle.readabilityHandler = nil }
            self?.received(stderr: data)
        }
        process.terminationHandler = { [weak self] process in
            self?.exited(process.terminationStatus)
        }

        return try await withCheckedThrowingContinuation { continuation in
            lock.withLock { waiting = continuation }
            do {
                try process.run()
            } catch {
                finish(.failure(EngineError.process("cannot run \(launch.executable.path): \(error.localizedDescription)")))
                return
            }
            DispatchQueue.global().asyncAfter(deadline: .now() + timeout) { [weak self] in
                guard let self, self.lock.withLock({ self.waiting != nil }) else { return }
                let log = self.recentLog
                self.stop()
                self.finish(.failure(EngineError.process("the engine did not start within \(Int(timeout)) s\n\(log)")))
            }
        }
    }

    /// SIGTERM, then SIGKILL if the engine is still there after `grace`.
    public func stop(grace: TimeInterval = 5) {
        guard process.isRunning else { return }
        process.terminate()
        if !waitForExit(grace) {
            kill(process.processIdentifier, SIGKILL)
            _ = waitForExit(2)
        }
    }

    private func waitForExit(_ seconds: TimeInterval) -> Bool {
        let deadline = Date().addingTimeInterval(seconds)
        while process.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.05)
        }
        return !process.isRunning
    }

    // MARK: Output

    private func received(stdout data: Data) {
        let line: Data? = lock.withLock {
            stdoutBuffer.append(data)
            guard let newline = stdoutBuffer.firstIndex(of: UInt8(ascii: "\n")) else { return nil }
            defer { stdoutBuffer.removeSubrange(stdoutBuffer.startIndex...newline) }
            return Data(stdoutBuffer[stdoutBuffer.startIndex..<newline])
        }
        guard let line else { return }
        do {
            let ready = try EngineClient.decode(EngineReady.self, line)
            finish(ready.ready ? .success(ready) : .failure(EngineError.process("the engine is not ready")))
        } catch {
            finish(.failure(EngineError.process("the engine printed something else than its ready line: "
                                                + String(decoding: line, as: UTF8.self))))
        }
    }

    private func received(stderr data: Data) {
        guard !data.isEmpty else { return }
        let handle: FileHandle? = lock.withLock {
            stderrTail.append(data)
            if stderrTail.count > Self.tailLimit {
                stderrTail.removeSubrange(stderrTail.startIndex..<(stderrTail.endIndex - Self.tailLimit))
            }
            return logHandle
        }
        handle?.write(data)
    }

    private func exited(_ status: Int32) {
        // Give the pipes a moment to deliver what the engine wrote last.
        Thread.sleep(forTimeInterval: 0.1)
        let log = recentLog
        if !finish(.failure(EngineError.process("the engine stopped (status \(status)) before it was ready\n\(log)"))) {
            lock.withLock { exitHandler }?(status, log)
        }
    }

    /// Resumes the caller of start once; false if it was resumed already.
    @discardableResult
    private func finish(_ result: Result<EngineReady, Error>) -> Bool {
        let continuation = lock.withLock {
            defer { waiting = nil }
            return waiting
        }
        guard let continuation else { return false }
        continuation.resume(with: result)
        return true
    }

    private static func openLog(_ url: URL) -> FileHandle? {
        let files = FileManager.default
        try? files.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        if !files.fileExists(atPath: url.path) {
            _ = files.createFile(atPath: url.path, contents: nil)
        }
        let handle = try? FileHandle(forWritingTo: url)
        _ = try? handle?.seekToEnd()
        return handle
    }
}
