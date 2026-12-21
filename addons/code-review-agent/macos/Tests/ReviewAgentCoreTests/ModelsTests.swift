import XCTest
@testable import ReviewAgentCore

/// The engine's answers, captured from a real engine on demo data, decode
/// into what the views read.
final class ModelsTests: XCTestCase {
    func testOverview() throws {
        let overview = try Fixtures.decode(Overview.self, "overview.json")
        XCTAssertEqual(overview.engines, ["claude", "codex"])
        XCTAssertEqual(overview.projects, ["api", "web"])
        XCTAssertEqual(overview.budget.limitUsd, 100)
        XCTAssertEqual(Format.money(overview.budget.spentUsd), "$0.80")
        let review = try XCTUnwrap(overview.reviews.first)
        XCTAssertEqual(review.label, "api#11")
        XCTAssertEqual(review.verdict, "request_changes")
        XCTAssertEqual(review.requirement, "REQ-42")
        XCTAssertFalse(review.running)
    }

    func testReviewSession() throws {
        let review = try Fixtures.decode(ReviewDetail.self, "review.json")
        XCTAssertEqual(review.pr.number, 11)
        XCTAssertEqual(Format.shortSha(review.pr.headSha), "ff4dbadc2e")
        let round = try XCTUnwrap(review.rounds.first)
        XCTAssertEqual(round.design?.alternatives.map(\.option),
                       ["Serve both id and user_id for one release", "Version the endpoint"])
        XCTAssertEqual(round.dropped.map(\.refutedBy), ["codex", "verification"])
        XCTAssertEqual(Format.uses(round.usage ?? []), "claude $0.61 · kimi $0.12 ≈ 204 额度")
        XCTAssertEqual(review.messages.map(\.role), ["operator", "agent"])
        XCTAssertEqual(review.liveLog, "message-3")

        let finding = try XCTUnwrap(review.findings.first)
        XCTAssertEqual(finding.location, "server.py:2")
        XCTAssertTrue(finding.isActive)
        let check = try XCTUnwrap(finding.check)
        XCTAssertEqual(check.verdict, "confirmed")
        XCTAssertTrue(check.reproduction?.contains("AttributeError") == true)

        XCTAssertEqual(review.knowledge.pr?.label, "api#11")
        XCTAssertEqual(review.knowledge.memories.map(\.scope), ["global", "api", "api"])
    }

    func testARunningRoundAndAFailedMessage() throws {
        let review = try Fixtures.decode(ReviewDetail.self, "review-running.json")
        let running = try XCTUnwrap(review.rounds.last)
        XCTAssertEqual(running.status, "running")
        // `{}`: the round has made no design assessment yet.
        XCTAssertEqual(running.design?.applies, false)
        XCTAssertNil(running.costUsd)
        XCTAssertTrue(review.busy)

        // Same time: round 1, then its messages; the failure and round 2 after.
        XCTAssertEqual(TimelineItem.session(review).map(\.id),
                       ["round-1", "message-1", "message-2", "problem-9", "round-2"])

        XCTAssertEqual(review.sortedFindings.map(\.title),
                       ["Handler returns None when req.id is missing", "Name the constant", "Token written to the log"])
        let unchecked = review.findings.filter { $0.check == nil }.map(\.id)
        XCTAssertEqual(unchecked, ["F-0c1d2e3f", "F-9a8b7c6d"])
        XCTAssertEqual(review.findings.last?.location, "server.py")
        XCTAssertFalse(review.findings[1].isActive)
    }

    func testMemoriesAndKnowledgeRepository() throws {
        let memories = try Fixtures.decode([Memory].self, "memories.json")
        XCTAssertEqual(memories.map(\.status), ["pending", "active", "active"])
        XCTAssertEqual(memories.first?.proposal, "review-agent/knowledge-20261217-142415")
        let repo = try Fixtures.decode(KnowledgeRepoStatus?.self, "knowledge.json")
        XCTAssertEqual(repo?.proposal?.branch, "review-agent/knowledge-20261217-142415")
        XCTAssertNil(repo?.proposal?.url)
        XCTAssertEqual(repo?.notProposed, 0)
        // No knowledge repository configured: the engine answers null.
        XCTAssertNil(try EngineClient.decode(KnowledgeRepoStatus?.self, Data("null".utf8)))
    }

    func testActivity() throws {
        let page = try Fixtures.decode(ActivityPage.self, "activity.json")
        XCTAssertEqual(page.entries.map(\.kind), ["stage", "stage"])
        XCTAssertEqual(page.offset, 164)
    }

    func testFormatting() {
        XCTAssertEqual(Format.words("request_changes"), "request changes")
        XCTAssertEqual(Format.tail("a\nb\n\nc\n", lines: 2), "b\nc")
        XCTAssertNotNil(Format.date("2026-12-17T14:24:15Z"))
        XCTAssertEqual(Severity.rank("blocker"), 0)
        XCTAssertEqual(Severity.rank("unknown"), 4)
    }

    func testEngineEnvironment() {
        let config = URL(fileURLWithPath: "/Users/developer/.config/review-agent/review-agent.toml")
        let env = EngineSetup.environment(["PATH": "/usr/bin:/bin", "HOME": "/Users/developer"],
                                          loginPath: "/Users/developer/.local/bin:/opt/homebrew/bin:/usr/bin", config: config)
        XCTAssertEqual(env["PATH"], "/Users/developer/.local/bin:/opt/homebrew/bin:/usr/bin:/usr/local/bin:/bin:/usr/sbin:/sbin")
        XCTAssertEqual(env["REVIEW_AGENT_CONFIG"], config.path)
        XCTAssertEqual(env["GIT_TERMINAL_PROMPT"], "0")
        XCTAssertEqual(env["HOME"], "/Users/developer")

        let setup = EngineSetup(executable: URL(fileURLWithPath: "/Applications/Review Agent.app/Contents/Resources/engine/bin/review-agent"),
                                config: config, environment: env, log: nil)
        XCTAssertEqual(setup.appLaunch?.arguments, ["-c", config.path, "app", "--shell"])
        XCTAssertEqual(setup.command(["codex-login", "status"])?.arguments, ["-c", config.path, "codex-login", "status"])
        XCTAssertEqual(EngineSetup.engine(bundle: .main, environment: ["REVIEW_AGENT_ENGINE": "/src/.venv/bin/review-agent"])?.path,
                       "/src/.venv/bin/review-agent")
    }

    func testLoginShellPath() {
        XCTAssertEqual(EngineSetup.loginShellPath(shell: "/bin/sh")?.isEmpty, false)
        XCTAssertNil(EngineSetup.loginShellPath(shell: "/nonexistent/shell"))
    }
}
