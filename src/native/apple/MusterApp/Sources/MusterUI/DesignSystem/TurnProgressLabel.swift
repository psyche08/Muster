// A running turn's output tokens and clock (ADR 0010), drawn after a title as
// " · 3.4k tokens · 1:12". One view for every place that shows a running
// turn: the transcript's Working block now, the session header and the
// session list later.
#if canImport(SwiftUI)
import Foundation
import MusterCore
import SwiftUI

/// Rust decides the start and the token label and leaves out what it does not
/// know; only the clock moves here. The system draws the clock, so a tick
/// never re-evaluates or re-measures the row: its width is reserved up front
/// and its digits are monospaced.
struct TurnProgressLabel: View {
    let progress: Muster_App_ChatTurnProgress

    var body: some View {
        HStack(spacing: 0) {
            if !progress.tokensLabel.isEmpty { Text(TurnProgress.separator + progress.tokensLabel) }
            if progress.startedUnix > 0 {
                Text(TurnProgress.separator)
                TurnClock(started: TurnProgress.start(progress))
            }
        }
        .lineLimit(1)
        .fixedSize()
        .accessibilityHidden(true)
    }
}

/// A stopwatch from `started`, "0:45", "1:12", "1:02:03", in the space of the
/// widest reading under ten hours.
struct TurnClock: View {
    let started: Date

    var body: some View {
        Text(verbatim: "0:00:00").monospacedDigit().hidden()
            .overlay(alignment: .leading) {
                Text(started, style: .timer).monospacedDigit().fixedSize()
            }
    }
}

/// The same reading as text, for accessibility and tests, and the format the
/// other shells draw.
enum TurnProgress {
    static let separator = " · "

    /// The start Rust reported, never after `now`: a host clock ahead of this
    /// device must not turn the stopwatch into a countdown.
    static func start(_ progress: Muster_App_ChatTurnProgress, now: Date = Date()) -> Date {
        min(Date(timeIntervalSince1970: TimeInterval(progress.startedUnix)), now)
    }

    /// "0:45", "1:12", "1:02:03": whole seconds since the turn started.
    static func clock(_ seconds: Int64) -> String {
        let s = max(0, seconds)
        let (h, m, sec) = (s / 3600, s % 3600 / 60, s % 60)
        return h > 0 ? String(format: "%lld:%02lld:%02lld", h, m, sec) : String(format: "%lld:%02lld", m, sec)
    }

    /// "Working · 3.4k tokens · 1:12", leaving out what Rust does not know.
    static func title(_ block: Muster_App_ChatBlock, now: Date) -> String {
        guard block.hasProgress else { return block.title }
        return title(block.title, progress: block.progress, now: now)
    }

    /// The same reading after a title a row carries apart from its
    /// progress.
    static func title(_ title: String, progress: Muster_App_ChatTurnProgress, now: Date) -> String {
        ([title] + parts(progress, now: now)).filter { !$0.isEmpty }.joined(separator: separator)
    }

    /// The token label and the clock, leaving out what Rust does not know:
    /// what the menu bar's WORKING session rows speak, since VoiceOver
    /// skips their `TurnProgressLabel` (archived ADR 0437 §7).
    static func parts(_ progress: Muster_App_ChatTurnProgress, now: Date) -> [String] {
        let started = progress.startedUnix
        let clock = started > 0 ? self.clock(Int64(now.timeIntervalSince1970) - Int64(started)) : ""
        return [progress.tokensLabel, clock].filter { !$0.isEmpty }
    }
}
#endif
