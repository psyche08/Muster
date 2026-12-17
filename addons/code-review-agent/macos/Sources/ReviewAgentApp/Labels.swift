// Names and colors for the engine's values (verdicts, severities,
// statuses). The engine sends identifiers; the app shows words in the
// user's language. A value the app does not know is shown as it is.
#if canImport(SwiftUI)
import ReviewAgentCore
import SwiftUI

enum Labels {
    static func verdict(_ raw: String) -> LocalizedStringKey {
        switch raw {
        case "approve": return "Approve"
        case "comment": return "Comment"
        case "request_changes": return "Request changes"
        default: return LocalizedStringKey(Format.words(raw))
        }
    }

    /// For text outside a view (notifications).
    static func verdictText(_ raw: String) -> String {
        switch raw {
        case "approve": return String(localized: "Approve")
        case "comment": return String(localized: "Comment")
        case "request_changes": return String(localized: "Request changes")
        default: return Format.words(raw)
        }
    }

    static func verdictColor(_ raw: String) -> Color {
        switch raw {
        case "approve": return .green
        case "request_changes": return .red
        default: return .orange
        }
    }

    static func severity(_ raw: String) -> LocalizedStringKey {
        switch raw {
        case "blocker": return "Blocker"
        case "major": return "Major"
        case "minor": return "Minor"
        case "nit": return "Nit"
        default: return LocalizedStringKey(raw)
        }
    }

    static func severityColor(_ raw: String) -> Color {
        switch raw {
        case "blocker": return .red
        case "major": return .orange
        case "minor": return .yellow
        default: return .secondary
        }
    }

    /// Statuses of findings, rounds and reviews.
    static func status(_ raw: String) -> LocalizedStringKey {
        switch raw {
        case "open": return "Open"
        case "acknowledged": return "Acknowledged"
        case "resolved": return "Resolved"
        case "false_positive": return "False positive"
        case "wont_fix": return "Won't fix"
        case "running": return "Running"
        case "completed": return "Completed"
        case "failed": return "Failed"
        case "skipped": return "Skipped"
        case "deferred": return "Deferred"
        case "closed": return "Closed"
        case "merged": return "Merged"
        default: return LocalizedStringKey(Format.words(raw))
        }
    }

    static func designVerdict(_ raw: String) -> LocalizedStringKey {
        switch raw {
        case "sound": return "Sound design"
        case "questionable": return "Questionable design"
        case "wrong": return "Wrong design"
        default: return LocalizedStringKey(raw)
        }
    }

    static func memoryKind(_ raw: String) -> LocalizedStringKey {
        switch raw {
        case "convention": return "Convention"
        case "pattern": return "Pattern"
        case "false_positive": return "False positive"
        case "decision": return "Decision"
        case "contract": return "Contract"
        case "hotspot": return "Hotspot"
        case "note": return "Note"
        default: return LocalizedStringKey(raw)
        }
    }

    static func memorySource(_ raw: String) -> LocalizedStringKey {
        switch raw {
        case "human": return "Added by a person"
        case "feedback": return "Learned from feedback"
        case "agent": return "Proposed by the agent"
        case "repo": return "From the knowledge repository"
        default: return LocalizedStringKey(raw)
        }
    }
}

/// A small colored capsule.
struct Badge: View {
    let text: LocalizedStringKey
    let color: Color

    var body: some View {
        Text(text)
            .font(.caption.weight(.medium))
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .foregroundStyle(color)
            .background(color.opacity(0.15), in: Capsule())
    }
}

struct VerdictBadge: View {
    let verdict: String

    var body: some View {
        Badge(text: Labels.verdict(verdict), color: Labels.verdictColor(verdict))
    }
}

struct SeverityLabel: View {
    let severity: String

    var body: some View {
        Badge(text: Labels.severity(severity), color: Labels.severityColor(severity))
    }
}

struct StatusLabel: View {
    let status: String

    var body: some View {
        Text(Labels.status(status))
            .foregroundStyle(status == "open" ? Color.primary : Color.secondary)
    }
}

/// Whether running the check reproduced the finding.
struct CheckBadge: View {
    let note: VerificationNote?

    var body: some View {
        if let note {
            if note.verdict == "confirmed" {
                Label("Reproduced", systemImage: "checkmark.circle.fill")
                    .foregroundStyle(.green)
            } else {
                Label("Not reproduced", systemImage: "questionmark.circle")
                    .foregroundStyle(.orange)
            }
        } else {
            Text(verbatim: "—").foregroundStyle(.tertiary)
        }
    }
}

/// A local date and time for an ISO time from the engine.
struct TimeText: View {
    let iso: String?

    var body: some View {
        if let date = Format.date(iso) {
            Text(date.formatted(date: .abbreviated, time: .shortened))
        } else {
            Text(verbatim: iso ?? "")
        }
    }
}

/// Text the engine or a reviewer wrote: inline Markdown, selectable.
func richText(_ text: String) -> Text {
    let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
    return Text((try? AttributedString(markdown: text, options: options)) ?? AttributedString(text))
}
#endif
