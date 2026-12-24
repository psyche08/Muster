import XCTest
@testable import ReviewAgentCore

/// What the windows see: the model over the fake engine.
final class AppModelTests: XCTestCase {
    @MainActor
    func testRunsAndFollowsTheSelectedSession() async throws {
        let sandbox = try Sandbox()
        let model = AppModel(setup: sandbox.setup(), pollInterval: 0.1)
        defer { model.stop() }
        await model.start()
        guard case let .running(ready) = model.phase else { return XCTFail("\(model.phase)") }
        XCTAssertEqual(ready.version, "0.3.0")
        XCTAssertEqual(model.overview?.reviews.count, 1)

        model.select("pr:api#11")
        await eventually { model.detail != nil && !model.activity.isEmpty }
        XCTAssertEqual(model.detail?.pr.title, "Rename id to user_id")
        XCTAssertEqual(model.activityLog, "message-3")
        try await Task.sleep(nanoseconds: 400_000_000)
        XCTAssertEqual(model.activity.count, 2, "polling continues from the offset, without repeating entries")

        let sent = await model.send("Is the null id real?", mode: .review)
        XCTAssertTrue(sent)
        await model.feedback(finding: "F-74eeac3b", verdict: .wontFix, note: "")
        let posts = try sandbox.posts()
        XCTAssertEqual(posts.map(\.path), ["/api/message", "/api/feedback"])
        XCTAssertEqual(posts[0].body["mode"] as? String, "review")
        XCTAssertNil(model.lastError)

        model.select(nil)
        XCTAssertNil(model.detail)
        XCTAssertTrue(model.activity.isEmpty)
    }

    @MainActor
    func testTellsWhenAReviewFinishes() async throws {
        let sandbox = try Sandbox()
        let model = AppModel(setup: sandbox.setup(), pollInterval: 0.1)
        defer { model.stop() }
        var finished: [String] = []
        model.onReviewFinished = { finished.append($0.key) }
        await model.start()
        model.select("pr:api#11")
        await model.reviewNow()
        XCTAssertEqual(model.overview?.reviews.first?.running, true)
        await eventually { finished == ["pr:api#11"] }
    }

    @MainActor
    func testOpensAPRAndSelectsItOnceListed() async throws {
        let sandbox = try Sandbox()
        let model = AppModel(setup: sandbox.setup(), pollInterval: 0.1)
        defer { model.stop() }
        await model.start()
        let refused = await model.openPR(project: "mobile", number: 1, title: nil, requirement: nil)
        XCTAssertFalse(refused)
        XCTAssertTrue(model.lastError?.contains("unknown project") == true, model.lastError ?? "")
        let opened = await model.openPR(project: "web", number: 5, title: "Use user_id", requirement: "REQ-42")
        XCTAssertTrue(opened)
        await eventually { model.selectedKey == "pr:web#5" && model.detail?.pr.number == 5 }
        XCTAssertNil(model.lastError)
    }

    @MainActor
    func testMemoriesAndKnowledge() async throws {
        let sandbox = try Sandbox()
        let model = AppModel(setup: sandbox.setup(), pollInterval: 0.1)
        defer { model.stop() }
        await model.start()
        XCTAssertTrue(model.memories.isEmpty, "memories load only when wanted")
        model.wantsMemories = true
        await model.refresh()
        XCTAssertEqual(model.memories.count, 3)
        XCTAssertEqual(model.knowledgeRepo?.branch, "main")
        await model.setMemory(3, status: .active)
        await model.knowledge(.propose)
        XCTAssertEqual(try sandbox.posts().map(\.path), ["/api/memory", "/api/knowledge"])
    }

    @MainActor
    func testWithoutAConfigItOffersAStarterOne() async throws {
        let sandbox = try Sandbox(writeConfig: false)
        let model = AppModel(setup: sandbox.setup(), pollInterval: 0.1)
        defer { model.stop() }
        await model.start()
        XCTAssertEqual(model.phase, .needsConfig(sandbox.config))
        await model.createStarterConfig(language: "Simplified Chinese")
        XCTAssertTrue(model.isRunning, "\(model.phase)")
        XCTAssertTrue(model.commandOutput.contains("\"written\": true"), model.commandOutput)
        let written = try String(contentsOf: sandbox.config, encoding: .utf8)
        XCTAssertTrue(written.contains("Simplified Chinese"))
    }

    @MainActor
    func testWithoutAnEngine() async throws {
        let sandbox = try Sandbox()
        let model = AppModel(setup: sandbox.setup(executable: nil))
        await model.start()
        XCTAssertEqual(model.phase, .missingEngine)
    }

    @MainActor
    func testAnEngineThatStopsIsReported() async throws {
        let sandbox = try Sandbox()
        let model = AppModel(setup: sandbox.setup(mode: "die-on-review"), pollInterval: 0.1)
        defer { model.stop() }
        await model.start()
        model.select("pr:api#11")
        await model.reviewNow()
        await eventually {
            if case let .failed(text) = model.phase { return text.contains("status 3") && text.contains("worker died") }
            return false
        }
        // A restart brings it back.
        await model.restart()
        XCTAssertTrue(model.isRunning)
    }

    @MainActor
    func testStoppingOnPurposeIsNotAFailure() async throws {
        let sandbox = try Sandbox()
        let model = AppModel(setup: sandbox.setup(), pollInterval: 0.1)
        await model.start()
        model.stop()
        try await Task.sleep(nanoseconds: 500_000_000)
        XCTAssertEqual(model.phase, .stopped)
    }
}
