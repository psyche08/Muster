// Where the app finds the engine, its config and its log, and what the
// engine's environment holds. An app opened from the Finder gets a bare
// PATH (/usr/bin:/bin:/usr/sbin:/sbin), so git, gh, docker and codex
// installed with Homebrew would not be found: the engine gets the PATH of
// the user's login shell, plus the usual install directories.
import Foundation

public struct EngineSetup: Sendable {
    /// review-agent: the app's own engine, or REVIEW_AGENT_ENGINE.
    public var executable: URL?
    public var config: URL
    public var environment: [String: String]
    public var log: URL?

    public init(executable: URL?, config: URL, environment: [String: String], log: URL?) {
        self.executable = executable
        self.config = config
        self.environment = environment
        self.log = log
    }

    public var appLaunch: EngineLaunch? {
        executable.map { EngineLaunch.app(executable: $0, config: config, environment: environment, log: log) }
    }

    /// The command `review-agent -c <config> <arguments…>`, e.g. init or codex-login.
    public func command(_ arguments: [String]) -> EngineLaunch? {
        executable.map { EngineLaunch(executable: $0, arguments: ["-c", config.path] + arguments,
                                      environment: environment, log: nil) }
    }

    /// The setup of an installed app. `configPath` is the user's choice, if any.
    public static func standard(bundle: Bundle = .main, configPath: String?,
                                processEnvironment: [String: String] = ProcessInfo.processInfo.environment,
                                loginPath: String? = nil) -> EngineSetup {
        let home = FileManager.default.homeDirectoryForCurrentUser
        let config = configPath.flatMap { $0.isEmpty ? nil : URL(fileURLWithPath: ($0 as NSString).expandingTildeInPath) }
            ?? defaultConfig(home: home)
        return EngineSetup(executable: engine(bundle: bundle, environment: processEnvironment),
                           config: config,
                           environment: environment(processEnvironment, loginPath: loginPath, config: config),
                           log: home.appendingPathComponent("Library/Logs/Review Agent/engine.log"))
    }

    public static func defaultConfig(home: URL) -> URL {
        home.appendingPathComponent(".config/review-agent/review-agent.toml")
    }

    /// The engine inside the app (Contents/Resources/engine), unless
    /// REVIEW_AGENT_ENGINE names another one, e.g. a development checkout.
    public static func engine(bundle: Bundle, environment: [String: String]) -> URL? {
        if let path = environment["REVIEW_AGENT_ENGINE"], !path.isEmpty {
            return URL(fileURLWithPath: path)
        }
        guard let bundled = bundle.resourceURL?.appendingPathComponent("engine/bin/review-agent"),
              FileManager.default.isExecutableFile(atPath: bundled.path) else { return nil }
        return bundled
    }

    public static let fallbackPath = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"]

    public static func environment(_ base: [String: String], loginPath: String?, config: URL) -> [String: String] {
        var env = base
        var seen = Set<String>()
        let parts = (loginPath ?? base["PATH"] ?? "").split(separator: ":").map(String.init) + fallbackPath
        env["PATH"] = parts.filter { !$0.isEmpty && seen.insert($0).inserted }.joined(separator: ":")
        env["REVIEW_AGENT_CONFIG"] = config.path
        // git must fail rather than wait for a password nobody can type.
        env["GIT_TERMINAL_PROMPT"] = "0"
        env["PYTHONUNBUFFERED"] = "1"
        return env
    }

    /// The PATH a login shell of the user sets up, or nil if it cannot be read in time.
    public static func loginShellPath(shell: String? = nil, timeout: TimeInterval = 5) -> String? {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: shell ?? ProcessInfo.processInfo.environment["SHELL"] ?? "/bin/zsh")
        process.arguments = ["-l", "-c", "printf '%s' \"$PATH\""]
        process.standardInput = FileHandle(forReadingAtPath: "/dev/null")
        let output = Pipe()
        process.standardOutput = output
        process.standardError = FileHandle(forWritingAtPath: "/dev/null")
        do { try process.run() } catch { return nil }
        let deadline = Date().addingTimeInterval(timeout)
        while process.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.05)
        }
        if process.isRunning {
            process.terminate()
            return nil
        }
        let path = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return process.terminationStatus == 0 && !path.isEmpty ? path : nil
    }
}

/// A one-off engine command whose output the app shows as it comes, such as
/// `init` or `codex-login`.
public enum EngineCommand {
    public static func run(_ launch: EngineLaunch, input: String? = nil,
                           output: @escaping @Sendable (String) -> Void) async throws -> Int32 {
        let process = Process()
        process.executableURL = launch.executable
        process.arguments = launch.arguments
        process.environment = launch.environment
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = pipe
        let stdin = Pipe()
        process.standardInput = input == nil ? FileHandle(forReadingAtPath: "/dev/null") : stdin
        pipe.fileHandleForReading.readabilityHandler = { handle in
            let data = handle.availableData
            if data.isEmpty {
                handle.readabilityHandler = nil
            } else {
                output(String(decoding: data, as: UTF8.self))
            }
        }
        return try await withCheckedThrowingContinuation { done in
            process.terminationHandler = { process in
                // Let the last output arrive before the caller moves on.
                Thread.sleep(forTimeInterval: 0.1)
                done.resume(returning: process.terminationStatus)
            }
            do {
                try process.run()
                if let input {
                    stdin.fileHandleForWriting.write(Data(input.utf8))
                    try? stdin.fileHandleForWriting.close()
                }
            } catch {
                done.resume(throwing: EngineError.process("cannot run \(launch.executable.path): \(error.localizedDescription)"))
            }
        }
    }
}
