// A PR's session in time order: its rounds, the messages exchanged with
// the agent, and the events that failed or wait, interleaved.
import Foundation

public enum TimelineItem: Identifiable, Equatable, Sendable {
    case round(Round)
    case message(Message)
    case problem(Problem)

    public var id: String {
        switch self {
        case let .round(round): return "round-\(round.number)"
        case let .message(message): return "message-\(message.id)"
        case let .problem(problem): return "problem-\(problem.id)"
        }
    }

    /// ISO 8601 in UTC, so text order is time order.
    public var time: String {
        switch self {
        case let .round(round): return round.startedAt ?? ""
        case let .message(message): return message.createdAt
        case let .problem(problem): return problem.t
        }
    }

    /// Items with the same time keep the engine's order: rounds, then messages, then problems.
    public static func session(_ detail: ReviewDetail) -> [TimelineItem] {
        let items = detail.rounds.map(TimelineItem.round) + detail.messages.map(TimelineItem.message)
            + detail.problems.map(TimelineItem.problem)
        return items.enumerated()
            .sorted { $0.element.time == $1.element.time ? $0.offset < $1.offset : $0.element.time < $1.element.time }
            .map(\.element)
    }
}

extension ReviewDetail {
    /// Open findings first, then by severity, as the PR comment lists them.
    public var sortedFindings: [Finding] {
        findings.enumerated().sorted { a, b in
            let key = { (f: Finding) in (f.status == "open" ? 0 : 1, Severity.rank(f.severity)) }
            return key(a.element) == key(b.element) ? a.offset < b.offset : key(a.element) < key(b.element)
        }.map(\.element)
    }
}

public enum Format {
    /// Budget figures are US dollars whatever the locale.
    public static func money(_ usd: Double?) -> String {
        String(format: "$%.2f", usd ?? 0)
    }

    /// One agent's use as the engine's [meters] rule says to show it.
    public static func use(_ use: ModelUse) -> String {
        let cost = money(use.usd)
        guard let unit = use.unit, !unit.isEmpty, use.show != "cost" else { return cost }
        let units = "\((use.units ?? 0).formatted(.number.precision(.fractionLength(0)))) \(unit)"
        return use.show == "units" ? units : "\(cost) ≈ \(units)"
    }

    /// A round's use, one agent after another.
    public static func uses(_ uses: [ModelUse]) -> String {
        uses.map { "\($0.engine) \(use($0))" }.joined(separator: " · ")
    }

    public static func date(_ iso: String?) -> Date? {
        guard let iso else { return nil }
        return ISO8601DateFormatter().date(from: iso)
    }

    public static func shortSha(_ sha: String?) -> String {
        String((sha ?? "").prefix(10))
    }

    /// "request_changes" → "request changes".
    public static func words(_ raw: String) -> String {
        raw.replacingOccurrences(of: "_", with: " ")
    }

    /// The last lines of a log, for an error message.
    public static func tail(_ text: String, lines: Int = 12) -> String {
        text.split(separator: "\n", omittingEmptySubsequences: true).suffix(lines).joined(separator: "\n")
    }
}
