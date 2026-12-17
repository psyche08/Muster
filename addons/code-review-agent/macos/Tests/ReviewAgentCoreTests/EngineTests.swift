import XCTest
@testable import ReviewAgentCore

/// The engine process and its API, against the fake engine.
final class EngineTests: XCTestCase {
    func testStartsTalksAndStops() async throws {
        let sandbox = try Sandbox()
        let engine = EngineProcess(try XCTUnwrap(sandbox.setup().appLaunch))
        let ready = try await engine.start()
        XCTAssertTrue(ready.ready)
        XCTAssertEqual(ready.config, sandbox.config.path)
        XCTAssertTrue(engine.isRunning)

        let client = EngineClient(ready: ready)
        let overview = try await client.overview()
        XCTAssertEqual(overview.reviews.map(\.key), ["pr:api#11"])
        // The key's ':' and '#' survive the query string.
        let review = try await client.review(key: "pr:api#11")
        XCTAssertEqual(review.findings.count, 1)
        let page = try await client.activity(key: "pr:api#11", log: "message-3", offset: 0)
        XCTAssertEqual(page.entries.count, 2)
        let memories = try await client.memories(status: nil)
        XCTAssertEqual(memories.count, 3)
        let repo = try await client.knowledgeRepo()
        XCTAssertEqual(repo?.branch, "main")

        do {
            _ = try await client.review(key: "pr:api#99")
            XCTFail("expected a refusal")
        } catch let EngineError.refused(status, message) {
            XCTAssertEqual(status, 404)
            XCTAssertTrue(message.contains("not found"), message)
        }

        let event = try await client.send(message: "Is the null id real?", key: "pr:api#11", mode: .ask)
        XCTAssertGreaterThan(event, 0)
        try await client.feedback(finding: "F-74eeac3b", verdict: .falsePositive, note: "id is always set")
        try await client.openPR(project: "web", number: 5, title: "Use user_id", requirement: "")
        try await client.setMemory(id: 3, status: .active)
        try await client.knowledge(.sync)
        let posts = try sandbox.posts()
        XCTAssertEqual(posts.map(\.path), ["/api/message", "/api/feedback", "/api/open-pr", "/api/memory", "/api/knowledge"])
        XCTAssertEqual(posts[0].body["key"] as? String, "pr:api#11")
        XCTAssertEqual(posts[0].body["mode"] as? String, "ask")
        XCTAssertEqual(posts[1].body["verdict"] as? String, "false_positive")
        XCTAssertEqual(posts[2].body["pr"] as? Int, 5)
        XCTAssertNil(posts[2].body["requirement"], "an empty requirement is left out")
        XCTAssertEqual(posts[3].body["status"] as? String, "active")

        var wrong = ready
        wrong.token = "not-the-token"
        do {
            _ = try await EngineClient(ready: wrong).overview()
            XCTFail("expected a refusal")
        } catch let EngineError.refused(status, _) {
            XCTAssertEqual(status, 401)
        }

        engine.stop()
        XCTAssertFalse(engine.isRunning)
        let log = try String(contentsOf: try XCTUnwrap(sandbox.setup().log), encoding: .utf8)
        XCTAssertTrue(log.contains("fake engine: starting"), log)
    }

    func testABadConfigFailsWithTheEnginesWords() async throws {
        let sandbox = try Sandbox()
        let engine = EngineProcess(try XCTUnwrap(sandbox.setup(mode: "fail-config").appLaunch))
        do {
            _ = try await engine.start()
            XCTFail("expected a failure")
        } catch let EngineError.process(text) {
            XCTAssertTrue(text.contains("status 2"), text)
            XCTAssertTrue(text.contains("invalid TOML at line 3"), text)
        }
    }

    func testAnEngineThatNeverGetsReadyIsStopped() async throws {
        let sandbox = try Sandbox()
        let engine = EngineProcess(try XCTUnwrap(sandbox.setup(mode: "silent").appLaunch))
        do {
            _ = try await engine.start(timeout: 1)
            XCTFail("expected a timeout")
        } catch let EngineError.process(text) {
            XCTAssertTrue(text.contains("did not start within 1 s"), text)
        }
        XCTAssertFalse(engine.isRunning)
    }

    func testAMissingExecutable() async throws {
        let sandbox = try Sandbox()
        let engine = EngineProcess(try XCTUnwrap(sandbox.setup(executable: URL(fileURLWithPath: "/nonexistent/review-agent")).appLaunch))
        do {
            _ = try await engine.start()
            XCTFail("expected a failure")
        } catch let EngineError.process(text) {
            XCTAssertTrue(text.contains("cannot run /nonexistent/review-agent"), text)
        }
    }

    func testTheEngineEndsWithItsApp() throws {
        // The app is a process that starts the engine and goes away: the
        // engine must not outlive it (here: the fake, which follows the
        // same rule as `review-agent app --shell`).
        let sandbox = try Sandbox()
        let launcher = Process()
        launcher.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        launcher.arguments = ["python3", "-c", """
            import subprocess, sys
            p = subprocess.Popen(sys.argv[1:], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE)
            p.stdout.readline()
            print(p.pid)
            """, Fixtures.fakeEngine.path, "-c", sandbox.config.path, "app", "--shell"]
        let output = Pipe()
        launcher.standardOutput = output
        try launcher.run()
        launcher.waitUntilExit()
        let pid = try XCTUnwrap(Int32(String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            .trimmingCharacters(in: .whitespacesAndNewlines)))
        let deadline = Date().addingTimeInterval(10)
        while kill(pid, 0) == 0 && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.1)
        }
        XCTAssertNotEqual(kill(pid, 0), 0, "the engine outlived its app")
    }

    func testCommandsStreamTheirOutput() async throws {
        let sandbox = try Sandbox(writeConfig: false)
        let setup = sandbox.setup()
        let lines = OutputBuffer()
        let status = try await EngineCommand.run(try XCTUnwrap(setup.command(["codex-login", "--with-api-key"])),
                                                 input: "sk-test-0000\n") { lines.append($0) }
        XCTAssertEqual(status, 0)
        XCTAssertTrue(lines.text.contains("read a key of 12 characters"), lines.text)
        XCTAssertTrue(lines.text.contains("Successfully logged in"), lines.text)
    }
}
