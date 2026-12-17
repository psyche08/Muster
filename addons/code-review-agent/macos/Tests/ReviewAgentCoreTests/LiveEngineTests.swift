import XCTest
@testable import ReviewAgentCore

/// Against a real engine, when one is named:
/// REVIEW_AGENT_LIVE_ENGINE=…/bin/review-agent REVIEW_AGENT_LIVE_CONFIG=…/review-agent.toml swift test
final class LiveEngineTests: XCTestCase {
    @MainActor
    func testTheRealEngine() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let engine = env["REVIEW_AGENT_LIVE_ENGINE"], let config = env["REVIEW_AGENT_LIVE_CONFIG"] else {
            throw XCTSkip("set REVIEW_AGENT_LIVE_ENGINE and REVIEW_AGENT_LIVE_CONFIG")
        }
        let configURL = URL(fileURLWithPath: config)
        let setup = EngineSetup(executable: URL(fileURLWithPath: engine), config: configURL,
                                environment: EngineSetup.environment(env, loginPath: nil, config: configURL), log: nil)
        let model = AppModel(setup: setup, pollInterval: 0.5)
        await model.start()
        guard case let .running(ready) = model.phase else { return XCTFail("\(model.phase)") }
        XCTAssertEqual(ready.config, configURL.path)
        let overview = try XCTUnwrap(model.overview)
        if let first = overview.reviews.first {
            model.select(first.key)
            await eventually { model.detail != nil }
        }
        model.wantsMemories = true
        await model.refresh()
        XCTAssertNil(model.lastError)
        let start = Date()
        model.stop()
        XCTAssertLessThan(Date().timeIntervalSince(start), 3, "the engine ends on SIGTERM")
    }
}
