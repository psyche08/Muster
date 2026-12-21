// A PR's session: review rounds, the messages exchanged with the agent,
// events that failed, and the live activity of whatever runs now, with a
// composer to ask a question or give an instruction for the next round.
#if canImport(SwiftUI)
import AppKit
import ReviewAgentCore
import SwiftUI

struct SessionView: View {
    let detail: ReviewDetail
    @Environment(AppModel.self) private var model

    private let bottom = "bottom"

    var body: some View {
        VStack(spacing: 0) {
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 12) {
                        ForEach(TimelineItem.session(detail)) { item in
                            switch item {
                            case let .round(round):
                                RoundCard(round: round)
                            case let .message(message):
                                MessageBubble(message: message)
                            case let .problem(problem):
                                ProblemCard(problem: problem)
                            }
                        }
                        if let log = model.activityLog {
                            ActivityCard(log: log, entries: model.activity, live: detail.busy)
                        }
                        Color.clear
                            .frame(height: 1)
                            .id(bottom)
                    }
                    .padding(16)
                }
                .overlay {
                    if detail.rounds.isEmpty && detail.messages.isEmpty && model.activityLog == nil {
                        ContentUnavailableView("No rounds yet", systemImage: "hourglass",
                                               description: Text("The first round starts when the engine's worker picks up the pull request."))
                    }
                }
                .onAppear { proxy.scrollTo(bottom, anchor: .bottom) }
                .onChange(of: model.activity.count) { proxy.scrollTo(bottom, anchor: .bottom) }
                .onChange(of: detail.messages.count) { proxy.scrollTo(bottom, anchor: .bottom) }
            }
            Divider()
            Composer(key: detail.key)
        }
    }
}

struct RoundCard: View {
    let round: Round
    @State private var showDropped = false

    var body: some View {
        GroupBox {
            VStack(alignment: .leading, spacing: 8) {
                if let summary = round.summary, !summary.isEmpty {
                    richText(summary)
                        .textSelection(.enabled)
                }
                if let design = round.design, design.applies {
                    DesignView(design: design)
                }
                if !round.dropped.isEmpty {
                    DisclosureGroup("\(round.dropped.count) dropped after checking", isExpanded: $showDropped) {
                        VStack(alignment: .leading, spacing: 6) {
                            ForEach(Array(round.dropped.enumerated()), id: \.offset) { _, dropped in
                                DroppedRow(dropped: dropped)
                            }
                        }
                        .padding(.top, 4)
                    }
                }
                if let usage = round.usage, !usage.isEmpty {
                    Label(Format.uses(usage), systemImage: "gauge.with.dots.needle.33percent")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
                if let error = round.error {
                    Label(error, systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.red)
                        .textSelection(.enabled)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(4)
        } label: {
            HStack(spacing: 8) {
                Text("Round \(round.number)")
                    .font(.headline)
                if let verdict = round.verdict {
                    VerdictBadge(verdict: verdict)
                } else {
                    Text(Labels.status(round.status))
                        .foregroundStyle(.secondary)
                }
                if round.status == "running" {
                    ProgressView()
                        .controlSize(.small)
                }
                Spacer()
                Group {
                    Text(verbatim: [round.trigger ?? "", round.costUsd.map { Format.money($0) } ?? ""]
                        .filter { !$0.isEmpty }.joined(separator: " · "))
                    TimeText(iso: round.startedAt)
                }
                .font(.caption)
                .foregroundStyle(.secondary)
            }
        }
    }
}

/// How the round judged the PR's approach, and what else it considered.
struct DesignView: View {
    let design: Design

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(Labels.designVerdict(design.verdict))
                .font(.subheadline.weight(.semibold))
            richText(design.approach)
            if !design.rationale.isEmpty {
                richText(design.rationale)
                    .foregroundStyle(.secondary)
            }
            ForEach(Array(design.alternatives.enumerated()), id: \.offset) { _, alternative in
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Image(systemName: "arrow.triangle.swap")
                        .foregroundStyle(.secondary)
                    Text(alternative.option).bold() + Text(verbatim: " — ") + Text(alternative.tradeoff)
                }
                .font(.callout)
            }
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.secondary.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
    }
}

/// A finding one reviewer raised and the other reviewer, or a check, refuted.
struct DroppedRow: View {
    let dropped: DroppedFinding

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                SeverityLabel(severity: dropped.severity)
                Text(dropped.title)
                    .strikethrough()
                Text("refuted by \(dropped.refutedBy)")
                    .foregroundStyle(.secondary)
            }
            if let evidence = dropped.evidence, !evidence.isEmpty {
                Text(evidence)
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
            }
        }
    }
}

struct MessageBubble: View {
    let message: Message

    private var fromPerson: Bool { message.role == "operator" }

    var body: some View {
        HStack {
            if fromPerson { Spacer(minLength: 80) }
            VStack(alignment: fromPerson ? .trailing : .leading, spacing: 4) {
                HStack(spacing: 6) {
                    if fromPerson {
                        Text(verbatim: message.author.isEmpty ? "operator" : message.author)
                    } else {
                        Text("Review agent")
                    }
                    TimeText(iso: message.createdAt)
                }
                .font(.caption)
                .foregroundStyle(.secondary)
                richText(message.body)
                    .textSelection(.enabled)
                    .padding(10)
                    .background(fromPerson ? Color.accentColor.opacity(0.15) : Color.secondary.opacity(0.1),
                                in: RoundedRectangle(cornerRadius: 10))
            }
            if !fromPerson { Spacer(minLength: 80) }
        }
    }
}

/// An event of this PR that failed or waits, with the engine's reason.
struct ProblemCard: View {
    let problem: Problem

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Image(systemName: problem.status == "failed" ? "exclamationmark.triangle.fill" : "clock")
                Text(Labels.status(problem.status))
                Text(verbatim: problem.type)
                TimeText(iso: problem.t)
            }
            .font(.caption)
            .foregroundStyle(problem.status == "failed" ? Color.red : Color.orange)
            Text(problem.text)
                .font(.callout.monospaced())
                .textSelection(.enabled)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.red.opacity(0.06), in: RoundedRectangle(cornerRadius: 8))
    }
}

/// What the reviewers are doing: stages, tool calls and text, as the engine logs them.
struct ActivityCard: View {
    let log: String
    let entries: [ActivityEntry]
    let live: Bool

    var body: some View {
        GroupBox {
            VStack(alignment: .leading, spacing: 2) {
                ForEach(Array(entries.suffix(400).enumerated()), id: \.offset) { _, entry in
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text(entry.t)
                            .foregroundStyle(.tertiary)
                        Text(entry.engine)
                            .foregroundStyle(.secondary)
                        Text(entry.text)
                            .foregroundStyle(color(entry.kind))
                    }
                    .font(.caption.monospaced())
                    .textSelection(.enabled)
                }
                if entries.isEmpty {
                    Text("Nothing logged yet.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        } label: {
            HStack(spacing: 6) {
                Text("Activity")
                Text(log)
                    .foregroundStyle(.secondary)
                if live {
                    ProgressView()
                        .controlSize(.small)
                }
            }
        }
    }

    private func color(_ kind: String) -> Color {
        switch kind {
        case "error": return .red
        case "stage": return .primary
        case "tool": return .secondary
        default: return .primary
        }
    }
}

/// Text to the PR's session. Ask gets an answer in the session; Send +
/// Review notes the message and reviews the PR again with it in mind.
@MainActor
struct Composer: View {
    let key: String
    @Environment(AppModel.self) private var model
    @Environment(AppUI.self) private var ui
    @State private var sending = false

    var body: some View {
        let text = Binding<String>(get: { ui.drafts[key] ?? "" }, set: { ui.drafts[key] = $0 })
        HStack(alignment: .bottom, spacing: 10) {
            TextEditor(text: text)
                .font(.body)
                .scrollContentBackground(.hidden)
                .frame(minHeight: 44, maxHeight: 140)
                .padding(6)
                .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 8))
                .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(Color.secondary.opacity(0.3)) }
                .overlay(alignment: .topLeading) {
                    if text.wrappedValue.isEmpty {
                        Text("Ask a question, explain the intent, or give an instruction for the next round")
                            .foregroundStyle(.tertiary)
                            .padding(.horizontal, 11)
                            .padding(.vertical, 7)
                            .allowsHitTesting(false)
                    }
                }
            VStack(spacing: 6) {
                Button("Ask") { send(.ask) }
                    .keyboardShortcut(.return, modifiers: .command)
                    .buttonStyle(.borderedProminent)
                    .help("Answer in the session (⌘↩)")
                Button("Send + Review") { send(.review) }
                    .keyboardShortcut(.return, modifiers: [.command, .shift])
                    .help("Review the pull request again with this message (⇧⌘↩)")
            }
            .disabled(sending || message.isEmpty)
        }
        .padding(10)
    }

    private var message: String {
        (ui.drafts[key] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func send(_ mode: MessageMode) {
        let body = message
        guard !body.isEmpty else { return }
        sending = true
        Task {
            if await model.send(body, mode: mode) {
                ui.drafts[key] = nil
            }
            sending = false
        }
    }
}
#endif
