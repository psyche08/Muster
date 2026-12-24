// What the engine knows around a PR: the PR's own context, other PRs of
// the same requirement, earlier PRs on the same files, and the memories
// the review used.
#if canImport(SwiftUI)
import ReviewAgentCore
import SwiftUI

struct KnowledgeView: View {
    let knowledge: Knowledge

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                if let pr = knowledge.pr {
                    ContextCard(context: pr)
                }
                if !knowledge.siblings.isEmpty {
                    Text("Same requirement")
                        .font(.headline)
                    ForEach(knowledge.siblings, id: \.label) { context in
                        ContextCard(context: context)
                    }
                }
                if !knowledge.earlier.isEmpty {
                    Text("Earlier pull requests on the same files")
                        .font(.headline)
                    ForEach(knowledge.earlier, id: \.label) { context in
                        ContextCard(context: context)
                    }
                }
                Text("Memories for this project")
                    .font(.headline)
                if knowledge.memories.isEmpty {
                    Text("None yet.")
                        .foregroundStyle(.secondary)
                }
                ForEach(knowledge.memories) { memory in
                    MemoryRow(memory: memory)
                }
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .overlay {
            if knowledge.pr == nil && knowledge.memories.isEmpty {
                ContentUnavailableView("Nothing kept yet", systemImage: "books.vertical",
                                       description: Text("Knowledge is kept after each completed round."))
            }
        }
    }
}

struct ContextCard: View {
    let context: PrContext

    var body: some View {
        GroupBox {
            VStack(alignment: .leading, spacing: 6) {
                if !context.summary.isEmpty {
                    richText(context.summary)
                        .textSelection(.enabled)
                }
                if let design = context.design, design.applies {
                    DesignView(design: design)
                }
                if !context.files.isEmpty {
                    Text(context.files.joined(separator: ", "))
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                        .lineLimit(3)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(4)
        } label: {
            HStack(spacing: 6) {
                Text(context.label)
                    .font(.headline)
                Text(context.title)
                if let verdict = context.verdict {
                    VerdictBadge(verdict: verdict)
                }
                Spacer()
                if let state = context.state {
                    Text(Labels.status(state))
                        .foregroundStyle(.secondary)
                }
            }
        }
    }
}

/// One memory: its kind, text, scope and origin; with actions in the Memory window.
struct MemoryRow: View {
    let memory: Memory
    var actions: [(LocalizedStringKey, MemoryStatus)] = []
    var act: (MemoryStatus) -> Void = { _ in }

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Badge(text: Labels.memoryKind(memory.kind), color: .accentColor)
            VStack(alignment: .leading, spacing: 3) {
                Text(memory.content)
                    .textSelection(.enabled)
                HStack(spacing: 8) {
                    Text(verbatim: "M\(memory.id)")
                    Text(memory.scope)
                    Text(Labels.memorySource(memory.source))
                    Text("used \(memory.hits) times")
                    if let proposal = memory.proposal, !proposal.isEmpty {
                        Text("proposed in \(proposal)")
                    }
                }
                .font(.caption)
                .foregroundStyle(.secondary)
            }
            Spacer()
            ForEach(Array(actions.enumerated()), id: \.offset) { _, action in
                Button(action.0) { act(action.1) }
            }
        }
        .padding(.vertical, 4)
    }
}
#endif
