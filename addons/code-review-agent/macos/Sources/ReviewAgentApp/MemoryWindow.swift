// The team memory across reviews: what waits for approval, what is in
// use, what was archived, and the knowledge repository it syncs with.
#if canImport(SwiftUI)
import AppKit
import ReviewAgentCore
import SwiftUI

@MainActor
struct MemoryWindow: View {
    @Environment(AppModel.self) private var model
    @State private var filter: MemoryStatus = .pending

    var body: some View {
        VStack(spacing: 0) {
            if let repo = model.knowledgeRepo {
                KnowledgeRepoCard(repo: repo)
                Divider()
            }
            List {
                ForEach(shown) { memory in
                    MemoryRow(memory: memory, actions: actions, act: { status in
                        Task { await model.setMemory(memory.id, status: status) }
                    })
                }
            }
            .overlay {
                if shown.isEmpty {
                    ContentUnavailableView(emptyTitle, systemImage: "tray")
                }
            }
        }
        .navigationTitle("Memory")
        .toolbar {
            ToolbarItem(placement: .principal) {
                Picker("Show", selection: $filter) {
                    Text("Waiting for approval").tag(MemoryStatus.pending)
                    Text("Active").tag(MemoryStatus.active)
                    Text("Archived").tag(MemoryStatus.archived)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
            }
        }
        .onAppear {
            model.wantsMemories = true
            Task { await model.loadMemories() }
        }
        .onDisappear {
            model.wantsMemories = false
        }
    }

    private var shown: [Memory] {
        model.memories.filter { $0.status == filter.rawValue }
    }

    private var actions: [(LocalizedStringKey, MemoryStatus)] {
        switch filter {
        case .pending: return [("Approve", .active), ("Archive", .archived)]
        case .active: return [("Archive", .archived)]
        case .archived: return [("Restore", .active)]
        }
    }

    private var emptyTitle: LocalizedStringKey {
        switch filter {
        case .pending: return "Nothing waits for approval"
        case .active: return "No active memories"
        case .archived: return "Nothing archived"
        }
    }
}

/// The git repository the memory is shared through (knowledge.repo).
@MainActor
struct KnowledgeRepoCard: View {
    let repo: KnowledgeRepoStatus
    @Environment(AppModel.self) private var model
    @State private var working = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Label("Knowledge repository", systemImage: "books.vertical")
                    .font(.headline)
                Spacer()
                if working {
                    ProgressView()
                        .controlSize(.small)
                }
                Button("Sync Now") { run(.sync) }
                Button("Propose Now") { run(.propose) }
                    .help("Open a pull request with the memories the repository does not have yet")
            }
            .disabled(working)
            Text(verbatim: "\(repo.repo) @ \(repo.branch)")
                .font(.callout.monospaced())
                .textSelection(.enabled)
            HStack(spacing: 12) {
                if let synced = repo.syncedAt {
                    HStack(spacing: 4) {
                        Text("Synced")
                        TimeText(iso: synced)
                    }
                } else {
                    Text("Never synced")
                }
                Text("\(repo.notProposed) not proposed yet")
                if let proposal = repo.proposal {
                    if let link = proposal.url.flatMap({ URL(string: $0) }) {
                        Link(destination: link) {
                            Label("Open proposal", systemImage: "arrow.up.right.square")
                        }
                    } else {
                        Text("Proposal branch \(proposal.branch)")
                    }
                }
            }
            .font(.callout)
            .foregroundStyle(.secondary)
            if let error = repo.error {
                Label(error, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.orange)
                    .textSelection(.enabled)
            }
        }
        .padding(12)
    }

    private func run(_ action: KnowledgeAction) {
        working = true
        Task {
            await model.knowledge(action)
            working = false
        }
    }
}
#endif
