#if canImport(SwiftUI)
import MusterCore
import SwiftUI

private struct ExecuteCodeKey: EnvironmentKey { static let defaultValue: (String) -> Void = { _ in } }
extension EnvironmentValues {
    var executeCode: (String) -> Void {
        get { self[ExecuteCodeKey.self] }
        set { self[ExecuteCodeKey.self] = newValue }
    }
}

struct ConversationText: View {
    let text: String
    let parts: [Muster_App_MessagePart]
    var isUser = false
    @Environment(\.conversationRendering) private var rendering
    var body: some View {
        let only = parts.first?.translationOnly == true
        if rendering == .raw, let raw = parts.first?.rawTranslation, !raw.isEmpty {
            VStack(alignment: .leading, spacing: 5) {
                if isUser { ChatMarkdown(text: raw) }
                if !only { ChatMarkdown(text: text) }
                if !isUser { ChatMarkdown(text: raw) }
            }
        } else if parts.isEmpty || rendering == .raw {
            ChatMarkdown(text: text)
        } else {
            VStack(alignment: .leading, spacing: 12) {
                ForEach(Array(parts.enumerated()), id: \.offset) { _, part in
                    switch MessagePartDisplay(part, rendering: rendering) {
                    case .markdown:
                        VStack(alignment: .leading, spacing: 5) {
                            if isUser && !part.chinese.isEmpty {
                                TranslatedMarkdown(text: part.chinese)
                            }
                            if !only || (part.chinese.isEmpty && part.comparison.isEmpty) {
                                ChatMarkdown(text: part.text)
                            }
                            if !isUser && !part.comparison.isEmpty {
                                TableComparison(rows: part.comparison)
                            }
                            if !isUser && !part.chinese.isEmpty {
                                TranslatedMarkdown(text: part.chinese)
                                    .padding(.leading, 10)
                                    .overlay(alignment: .leading) { Capsule().fill(.tint).frame(width: 2) }
                            }
                        }
                    case .code: ExecutableCodeCard(part: part)
                    case .diagram: MermaidDiagram(part: part)
                    }
                }
            }
        }
    }
}

// Use the conversation's typography and Markdown rules, but never allow a
// translation to open a URL or participate in code or attachment discovery.
private struct TranslatedMarkdown: View {
    let text: String

    var body: some View {
        ChatMarkdown(text: text)
            .environment(\.openURL, OpenURLAction { _ in .discarded })
    }

    static func cell(_ text: String) -> AttributedString {
        guard var value = try? AttributedString(markdown: text,
            options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)) else { return AttributedString(text) }
        value.link = nil
        return value
    }
}


private struct TableComparison: View {
    let rows: [Muster_App_MessagePart.ComparisonRow]
    var body: some View {
        ScrollView(.horizontal) {
            Grid(alignment: .topLeading, horizontalSpacing: 16, verticalSpacing: 7) {
                ForEach(rows.indices, id: \.self) { i in
                    GridRow {
                        ForEach(rows[i].cells.indices, id: \.self) { j in
                            ComparisonCellLayout(maxWidth: 300) {
                                Text(TranslatedMarkdown.cell(rows[i].cells[j]))
                                    .fontWeight(i == 0 ? .semibold : .regular)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                    if i == 0 { Divider().gridCellUnsizedAxes(.horizontal) }
                }
            }
            .chatFont(.body).textSelection(.enabled).padding(.vertical, 6)
        }
        .padding(.leading, 10)
        .overlay(alignment: .leading) { Capsule().fill(.tint).frame(width: 2) }
    }
}

/// A horizontally scrolling Grid asks for ideal sizes without proposing a width.
/// Measure long cells at their wrapping width before the grid chooses row heights.
private struct ComparisonCellLayout: Layout {
    let maxWidth: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        guard let text = subviews.first else { return .zero }
        let ideal = text.sizeThatFits(.unspecified)
        guard ideal.width > maxWidth else { return ideal }
        let wrapped = text.sizeThatFits(ProposedViewSize(width: maxWidth, height: nil))
        return CGSize(width: maxWidth, height: wrapped.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, anchor: .topLeading,
                              proposal: ProposedViewSize(width: bounds.width, height: nil))
    }
}

struct ExecutableCodeCard: View {
    let part: Muster_App_MessagePart
    var wraps = false
    @Environment(\.executeCode) private var execute
    @Environment(\.colorScheme) private var scheme
    @State private var copied = false
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "terminal").chatFont(.caption.weight(.semibold))
                Text(part.language.isEmpty ? String(localized: "CODE") : part.language.uppercased())
                    .chatFont(.badge.weight(.semibold)).tracking(0.8)
                Spacer()
                Button { copyToPasteboard(part.text); copied = true } label: {
                    Image(systemName: copied ? "checkmark" : "doc.on.doc").frame(width: 36, height: 40)
                }.accessibilityLabel("Copy code")
                #if os(iOS)
                if !part.commandID.isEmpty {
                    Button { execute(part.commandID) } label: {
                        Label("Run", systemImage: "play.fill").chatFont(.control.weight(.semibold))
                            .padding(.horizontal, 12).frame(height: 30)
                            .background(Color.accentColor.opacity(0.12), in: Capsule())
                    }.foregroundStyle(Color.accentColor).accessibilityLabel("Run in Terminal and return result")
                }
                #endif
            }.buttonStyle(.plain).foregroundStyle(.secondary).padding(.horizontal, 12)
            Divider().opacity(0.5)
            if wraps {
                Text(part.text.trimmingCharacters(in: .newlines))
                    .chatFont(.code)
                    .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(14)
            } else {
                ScrollView(.horizontal) {
                    Text(part.text.trimmingCharacters(in: .newlines))
                        .chatFont(.code)
                        .textSelection(.enabled).padding(14).frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .background(scheme == .dark ? Color(white: 0.10) : Color(white: 0.975), in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(.secondary.opacity(0.15)))
        .accessibilityIdentifier("executable-code-card")
    }
}

struct CodeExecutionPreview: View {
    let preview: Muster_App_CodePreview
    var cancel: () -> Void
    var run: () -> Void
    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    Label("Run in your workspace", systemImage: "terminal").chatFont(.screenTitle)
                    VStack(alignment: .leading, spacing: 7) {
                        Text(preview.deviceName).chatFont(.secondary.weight(.medium))
                        Text(preview.cwd).chatFont(.caption.monospaced).foregroundStyle(.secondary).textSelection(.enabled)
                    }.frame(maxWidth: .infinity, alignment: .leading).padding(14).background(.secondary.opacity(0.07), in: RoundedRectangle(cornerRadius: 12))
                    ExecutableCodeCard(part: .with { $0.kind = "code"; $0.language = preview.language; $0.text = preview.code }, wraps: true)
                    Label("The exit code and output will be sent back to this conversation when the command finishes.", systemImage: "arrow.turn.up.left")
                        .chatFont(.secondary).foregroundStyle(.secondary)
                }.padding(20)
            }
            .safeAreaInset(edge: .bottom) {
                Button(action: run) { Label("Run & return result", systemImage: "play.fill").chatFont(.body.weight(.semibold)).frame(maxWidth: .infinity).padding(.vertical, 10) }
                    .buttonStyle(.borderedProminent).controlSize(.large).padding(16).background(.bar)
            }
            .navigationTitle("Review command")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel", action: cancel) } }
        }
    }
}

struct CodeRunHistory: View {
    let runs: [Muster_App_CodeRunView]
    let error: String
    var send: (String) -> Void
    @State private var selected: String?
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !error.isEmpty { Text(error).chatFont(.caption).foregroundStyle(.orange) }
            if !runs.isEmpty {
                HStack { Text("RECENT RUNS").chatFont(.badge.weight(.semibold)).tracking(1); Spacer(); Text("\(runs.count)").chatFont(.badge) }.foregroundStyle(.secondary)
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 10) {
                        ForEach(runs, id: \.run.id) { item in
                            Button { selected = item.run.id } label: {
                                VStack(alignment: .leading, spacing: 8) {
                                    HStack { Image(systemName: icon(item)); Text(status(item)).chatFont(.caption.weight(.medium)); Spacer(); Image(systemName: "chevron.right").chatFont(.micro) }
                                    Text(item.run.code).chatFont(.code).lineLimit(2).frame(maxWidth: .infinity, alignment: .leading)
                                }.padding(12).frame(width: 250).background(.secondary.opacity(0.07), in: RoundedRectangle(cornerRadius: 12))
                            }.buttonStyle(.plain)
                        }
                    }
                }
            }
        }.padding(.horizontal, 16).padding(.vertical, runs.isEmpty && error.isEmpty ? 0 : 10)
        .sheet(isPresented: Binding(get: { selected != nil }, set: { if !$0 { selected = nil } })) {
            if let item = runs.first(where: { $0.run.id == selected }) {
                NavigationStack {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 16) {
                            Label(status(item), systemImage: icon(item)).chatFont(.body.weight(.semibold))
                            Text(item.run.cwd).chatFont(.caption.monospaced).foregroundStyle(.secondary)
                            ExecutableCodeCard(part: .with { $0.kind = "code"; $0.language = item.run.language; $0.text = item.run.code })
                            if item.run.exitKnown { Text("Exit code \(item.run.exitCode)").chatFont(.caption.monospaced) }
                            if item.run.truncated { Text("Output truncated").chatFont(.caption).foregroundStyle(.orange) }
                            Text(item.run.output.isEmpty ? (item.run.state == "completed" ? String(localized: "No output") : String(localized: "Waiting for output…")) : item.run.output).chatFont(.codeSmall).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                            if !item.error.isEmpty { Text(item.error).chatFont(.caption).foregroundStyle(.orange) }
                            if item.canReturn { Button("Return result to conversation") { send(item.run.id) }.buttonStyle(.borderedProminent) }
                        }.padding(20)
                    }.navigationTitle("Execution result")
                    #if os(iOS)
                    .navigationBarTitleDisplayMode(.inline)
                    #endif
                    .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { selected = nil } } }
                }
            }
        }
    }
    private func status(_ item: Muster_App_CodeRunView) -> String {
        if item.delivery == "sent" { return String(localized: "Returned to conversation") }
        if item.delivery == "sending" { return String(localized: "Returning result…") }
        if item.delivery == "waiting" { return String(localized: "Waiting for agent to finish…") }
        if item.delivery == "unknown" { return String(localized: "Delivery unconfirmed") }
        if item.delivery == "rejected" { return String(localized: "Result not delivered") }
        if item.run.state == "completed" { return item.run.exitCode == 0 ? String(localized: "Completed") : String(localized: "Exited with error") }
        return item.run.state == "running" ? String(localized: "Running") : String(localized: "Outcome unavailable")
    }
    private func icon(_ item: Muster_App_CodeRunView) -> String {
        item.delivery == "sent" ? "arrow.turn.up.left" : item.run.state == "completed" ? "checkmark.circle" : "terminal"
    }
}
#endif
