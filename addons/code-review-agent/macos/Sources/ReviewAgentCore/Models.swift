// The engine's API answers, as the engine sends them (app.py). Keys are
// snake_case on the wire; EngineClient decodes with .convertFromSnakeCase.
// Values the engine may leave out or send as null are optional here, so an
// older or newer engine still decodes.
import Foundation

/// The line `review-agent app --shell` prints once its server listens.
public struct EngineReady: Decodable, Equatable, Sendable {
    public var ready: Bool
    public var host: String
    public var port: Int
    public var token: String
    public var version: String
    public var config: String
    public var stateDir: String
    public var engines: [String]
}

public struct Overview: Decodable, Equatable, Sendable {
    public var reviews: [ReviewSummary]
    public var queued: Int
    public var running: Int
    public var version: String
    public var engines: [String]
    public var projects: [String]
    public var language: String
    public var budget: Budget
}

public struct ReviewSummary: Decodable, Equatable, Identifiable, Sendable {
    public var key: String
    public var status: String
    public var updatedAt: String
    public var title: String
    public var requirement: String?
    public var verdict: String?
    public var open: Int
    public var running: Bool

    public var id: String { key }
    /// "api#11" for "pr:api#11".
    public var label: String { key.hasPrefix("pr:") ? String(key.dropFirst(3)) : key }
}

public struct Budget: Decodable, Equatable, Sendable {
    public var cycleStart: String
    public var cycleEnd: String
    public var limitUsd: Double
    public var spentUsd: Double
    public var reserveUsd: Double
    public var remainingUsd: Double
}

public struct ReviewDetail: Decodable, Equatable, Sendable {
    public var key: String
    public var status: String
    public var sessionId: String?
    public var codexThreadId: String?
    public var pr: PullRequest
    public var rounds: [Round]
    public var messages: [Message]
    public var findings: [Finding]
    public var problems: [Problem]
    /// An event of this PR is queued or running.
    public var busy: Bool
    /// The log the session is writing to or wrote last ("round-2", "message-5").
    public var liveLog: String?
    public var knowledge: Knowledge
}

public struct PullRequest: Decodable, Equatable, Sendable {
    public var project: String
    public var number: Int
    public var title: String?
    public var author: String?
    public var baseRef: String?
    public var headSha: String?
    public var state: String
    public var requirement: String?
}

public struct Round: Decodable, Equatable, Identifiable, Sendable {
    public var number: Int
    public var status: String
    public var trigger: String?
    public var verdict: String?
    public var summary: String?
    public var costUsd: Double?
    public var startedAt: String?
    public var finishedAt: String?
    public var error: String?
    public var design: Design?
    /// Findings a reviewer raised that the other one or a check refuted.
    public var dropped: [DroppedFinding]
    /// What each agent of the round used; empty before the engine metered rounds.
    public var usage: [ModelUse]?

    public var id: Int { number }
}

/// One agent's use in a round, priced by the engine's [meters] rules.
public struct ModelUse: Decodable, Equatable, Sendable {
    public var engine: String
    public var model: String
    public var inputTokens: Int?
    public var cachedInputTokens: Int?
    public var outputTokens: Int?
    public var usd: Double?
    /// The rule's own unit, such as a gateway quota; empty for USD only.
    public var unit: String?
    public var units: Double?
    /// cost, units or both.
    public var show: String?
}

/// The design assessment of a round. The engine sends `{}` when the round
/// made none, so every field has a default.
public struct Design: Decodable, Equatable, Sendable {
    public var applies: Bool
    public var approach: String
    public var alternatives: [Alternative]
    public var verdict: String
    public var rationale: String

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        applies = try c.decodeIfPresent(Bool.self, forKey: .applies) ?? false
        approach = try c.decodeIfPresent(String.self, forKey: .approach) ?? ""
        alternatives = try c.decodeIfPresent([Alternative].self, forKey: .alternatives) ?? []
        verdict = try c.decodeIfPresent(String.self, forKey: .verdict) ?? ""
        rationale = try c.decodeIfPresent(String.self, forKey: .rationale) ?? ""
    }

    private enum CodingKeys: String, CodingKey {
        case applies, approach, alternatives, verdict, rationale
    }
}

public struct Alternative: Decodable, Equatable, Sendable {
    public var option: String
    public var tradeoff: String
}

public struct DroppedFinding: Decodable, Equatable, Sendable {
    public var project: String?
    public var file: String?
    public var line: Int?
    public var severity: String
    public var category: String
    public var title: String
    public var refutedBy: String
    public var evidence: String?
}

public struct Message: Decodable, Equatable, Identifiable, Sendable {
    public var id: Int
    /// "operator" (typed by a person) or "agent".
    public var role: String
    public var author: String
    public var body: String
    public var createdAt: String
}

public struct Finding: Decodable, Equatable, Identifiable, Sendable {
    public var id: String
    public var project: String
    public var file: String?
    public var line: Int?
    public var severity: String
    public var category: String
    public var title: String
    public var detail: String
    public var suggestion: String?
    public var status: String
    public var firstRound: Int
    public var lastRound: Int
    public var resolutionNote: String?
    public var provenance: String?
    /// The check's note as the engine stores it: a JSON object in a string.
    public var verification: String?

    /// What running the check showed, if the finding was checked.
    public var check: VerificationNote? {
        guard let verification, let data = verification.data(using: .utf8), !data.isEmpty else { return nil }
        return try? JSONDecoder().decode(VerificationNote.self, from: data)
    }

    public var location: String {
        guard let file else { return "" }
        return line.map { "\(file):\($0)" } ?? file
    }

    /// Feedback is still possible: nobody has closed the finding yet.
    public var isActive: Bool { status == "open" || status == "acknowledged" }
}

public struct VerificationNote: Decodable, Equatable, Sendable {
    /// "confirmed" (reproduced) or "unverified" (could not be reproduced).
    public var verdict: String
    public var evidence: String
    public var reproduction: String?
}

/// A failed or deferred event of the PR, shown in the session so the reader
/// sees why a message got no answer or a round did not run.
public struct Problem: Decodable, Equatable, Identifiable, Sendable {
    public var id: Int
    public var t: String
    public var type: String
    public var status: String
    public var text: String
}

public struct Knowledge: Decodable, Equatable, Sendable {
    public var pr: PrContext?
    /// Other PRs of the same requirement.
    public var siblings: [PrContext]
    /// Earlier PRs that touched the same files.
    public var earlier: [PrContext]
    public var memories: [Memory]
}

public struct PrContext: Decodable, Equatable, Sendable {
    public var project: String
    public var pr: Int
    public var requirement: String?
    public var title: String
    public var summary: String
    public var design: Design?
    public var files: [String]
    public var verdict: String?
    public var round: Int?
    public var state: String?

    public var label: String { "\(project)#\(pr)" }
}

public struct Memory: Decodable, Equatable, Identifiable, Sendable {
    public var id: Int
    public var project: String?
    public var requirement: String?
    public var kind: String
    public var content: String
    public var source: String
    public var status: String
    public var hits: Int
    /// The knowledge repository branch that proposes it; empty when none.
    public var proposal: String?

    public var scope: String {
        let base = project ?? "global"
        return requirement.map { "\(base)/\($0)" } ?? base
    }
}

/// The knowledge repository (knowledge.repo), when one is configured.
public struct KnowledgeRepoStatus: Decodable, Equatable, Sendable {
    public var repo: String
    public var branch: String
    public var proposal: Proposal?
    public var syncedAt: String?
    public var error: String?
    /// Memories that are in no proposal yet.
    public var notProposed: Int
}

public struct Proposal: Decodable, Equatable, Sendable {
    public var branch: String
    public var url: String?
    public var number: Int?
}

public struct ActivityPage: Decodable, Equatable, Sendable {
    public var entries: [ActivityEntry]
    /// Where to continue reading the log from.
    public var offset: Int
}

public struct ActivityEntry: Decodable, Equatable, Sendable {
    public var t: String
    public var engine: String
    /// "stage", "tool", "text" or "error".
    public var kind: String
    public var text: String
}

public enum MessageMode: String, Sendable {
    /// Answer in the session; no new round.
    case ask
    /// Note the message and review the PR again with it.
    case review
}

public enum FeedbackVerdict: String, CaseIterable, Sendable {
    case acknowledged, resolved
    case falsePositive = "false_positive"
    case wontFix = "wont_fix"
}

public enum MemoryStatus: String, CaseIterable, Sendable {
    case pending, active, archived
}

public enum KnowledgeAction: String, Sendable {
    case sync, propose
}

public enum Severity: String, CaseIterable, Sendable {
    case blocker, major, minor, nit

    /// Sort order of a severity name; unknown names go last.
    public static func rank(_ name: String) -> Int {
        allCases.firstIndex { $0.rawValue == name } ?? allCases.count
    }
}
