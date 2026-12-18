// A PR's findings in a table, open ones first by severity; the inspector
// shows the selected one in full, what running the check showed, and the
// feedback buttons.
#if canImport(SwiftUI)
import ReviewAgentCore
import SwiftUI

struct FindingsView: View {
    let detail: ReviewDetail
    @State private var selection: Finding.ID?
    @State private var showInspector = true

    var body: some View {
        let findings = detail.sortedFindings
        Group {
            if findings.isEmpty {
                ContentUnavailableView("No findings", systemImage: "checkmark.seal",
                                       description: Text("The reviewers found nothing to report in this pull request."))
            } else {
                Table(findings, selection: $selection) {
                    TableColumn("Severity") { finding in
                        SeverityLabel(severity: finding.severity)
                    }
                    .width(min: 70, ideal: 80, max: 100)
                    TableColumn("Finding") { finding in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(finding.title)
                                .lineLimit(2)
                            Text(finding.category)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }
                    TableColumn("Location") { finding in
                        Text(finding.location)
                            .font(.callout.monospaced())
                    }
                    .width(min: 90, ideal: 150)
                    TableColumn("Checked") { finding in
                        CheckBadge(note: finding.check)
                    }
                    .width(min: 80, ideal: 120, max: 150)
                    TableColumn("Status") { finding in
                        StatusLabel(status: finding.status)
                    }
                    .width(min: 80, ideal: 100, max: 140)
                }
            }
        }
        .inspector(isPresented: $showInspector) {
            Group {
                if let finding = findings.first(where: { $0.id == selection }) {
                    FindingInspector(finding: finding)
                        .id(finding.id)
                } else {
                    ContentUnavailableView("Select a finding", systemImage: "sidebar.right")
                }
            }
            .inspectorColumnWidth(min: 260, ideal: 320, max: 480)
        }
        .toolbar {
            ToolbarItem {
                Button {
                    showInspector.toggle()
                } label: {
                    Label("Inspector", systemImage: "sidebar.right")
                }
                .help("Show or hide the selected finding")
            }
        }
    }
}

@MainActor
struct FindingInspector: View {
    let finding: Finding
    @Environment(AppModel.self) private var model
    @State private var note = ""

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 6) {
                    SeverityLabel(severity: finding.severity)
                    Text(finding.category)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Text(finding.id)
                        .font(.caption.monospaced())
                        .foregroundStyle(.tertiary)
                        .textSelection(.enabled)
                }
                Text(finding.title)
                    .font(.title3.weight(.semibold))
                    .textSelection(.enabled)
                if !finding.location.isEmpty {
                    Label(finding.project + ": " + finding.location, systemImage: "doc.text")
                        .font(.callout.monospaced())
                        .textSelection(.enabled)
                }
                richText(finding.detail)
                    .textSelection(.enabled)
                if let suggestion = finding.suggestion, !suggestion.isEmpty {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Suggested fix")
                            .font(.headline)
                        richText(suggestion)
                            .textSelection(.enabled)
                    }
                }
                if let check = finding.check {
                    CheckSection(note: check)
                }
                if let provenance = finding.provenance, !provenance.isEmpty {
                    LabeledContent("Raised by") {
                        Text(provenance)
                    }
                }
                LabeledContent("Rounds") {
                    Text(verbatim: finding.firstRound == finding.lastRound
                         ? "\(finding.firstRound)" : "\(finding.firstRound)–\(finding.lastRound)")
                }
                Divider()
                if finding.isActive {
                    feedback
                } else {
                    LabeledContent("Status") {
                        StatusLabel(status: finding.status)
                    }
                    if let resolution = finding.resolutionNote, !resolution.isEmpty {
                        Text(resolution)
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                    }
                }
            }
            .padding()
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var feedback: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Feedback")
                .font(.headline)
            TextField("Note (optional)", text: $note, axis: .vertical)
                .lineLimit(1...4)
            HStack {
                Button("Resolved") { send(.resolved) }
                Button("Acknowledge") { send(.acknowledged) }
            }
            HStack {
                Button("False Positive") { send(.falsePositive) }
                Button("Won't Fix") { send(.wontFix) }
            }
            Text("False positives and won't-fix decisions become memories, so later reviews do not raise them again.")
                .font(.caption)
                .foregroundStyle(.secondary)
        }
    }

    private func send(_ verdict: FeedbackVerdict) {
        let text = note
        Task {
            await model.feedback(finding: finding.id, verdict: verdict, note: text)
        }
    }
}

/// What running the check showed: its verdict, the evidence and the commands.
struct CheckSection: View {
    let note: VerificationNote

    private var reproduced: Bool { note.verdict == "confirmed" }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            CheckBadge(note: note)
                .font(.headline)
            richText(note.evidence)
                .textSelection(.enabled)
            if let reproduction = note.reproduction, !reproduction.isEmpty {
                DisclosureGroup("Reproduction") {
                    Text(reproduction)
                        .font(.caption.monospaced())
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(6)
                        .background(Color.secondary.opacity(0.08), in: RoundedRectangle(cornerRadius: 6))
                }
            }
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background((reproduced ? Color.green : Color.orange).opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
    }
}
#endif
