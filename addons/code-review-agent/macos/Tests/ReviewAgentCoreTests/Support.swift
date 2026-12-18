import Foundation
import XCTest
@testable import ReviewAgentCore

enum Fixtures {
    static let directory = URL(fileURLWithPath: #filePath)
        .deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Fixtures")

    static func data(_ name: String) throws -> Data {
        try Data(contentsOf: directory.appendingPathComponent(name))
    }

    static func decode<T: Decodable>(_ type: T.Type, _ name: String) throws -> T {
        try EngineClient.decode(type, try data(name))
    }

    static var fakeEngine: URL { directory.appendingPathComponent("fake-engine.py") }
}

/// A temporary directory with a config file and the fake engine's setup.
final class Sandbox {
    let root: URL
    let config: URL
    let record: URL

    init(writeConfig: Bool = true) throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("review-agent-tests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        config = root.appendingPathComponent("config/review-agent.toml")
        record = root.appendingPathComponent("posts.jsonl")
        if writeConfig {
            try FileManager.default.createDirectory(at: config.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data("[review]\n".utf8).write(to: config)
        }
    }

    deinit {
        try? FileManager.default.removeItem(at: root)
    }

    func setup(mode: String = "", executable: URL? = Fixtures.fakeEngine) -> EngineSetup {
        var env = EngineSetup.environment(ProcessInfo.processInfo.environment, loginPath: nil, config: config)
        env["FAKE_ENGINE_MODE"] = mode
        env["FAKE_ENGINE_RECORD"] = record.path
        return EngineSetup(executable: executable, config: config, environment: env,
                           log: root.appendingPathComponent("logs/engine.log"))
    }

    /// The POSTs the fake engine received: path and JSON body.
    func posts() throws -> [(path: String, body: [String: Any])] {
        guard FileManager.default.fileExists(atPath: record.path) else { return [] }
        return try String(contentsOf: record, encoding: .utf8).split(separator: "\n").map { line in
            let object = try JSONSerialization.jsonObject(with: Data(line.utf8)) as! [String: Any]
            return (object["path"] as! String, object["body"] as! [String: Any])
        }
    }
}

/// Waits for a condition that a background poll or process makes true.
@MainActor
func eventually(timeout: TimeInterval = 10, _ condition: () -> Bool,
                file: StaticString = #filePath, line: UInt = #line) async {
    let deadline = Date().addingTimeInterval(timeout)
    while !condition() && Date() < deadline {
        try? await Task.sleep(nanoseconds: 50_000_000)
    }
    XCTAssertTrue(condition(), "condition not met within \(timeout) s", file: file, line: line)
}
