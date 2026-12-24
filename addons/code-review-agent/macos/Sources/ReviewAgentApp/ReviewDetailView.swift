// One PR: a header, then its session, findings or knowledge.
#if canImport(SwiftUI)
import ReviewAgentCore
import SwiftUI

struct ReviewDetailView: View {
    let detail: ReviewDetail
    @Environment(AppModel.self) private var model
    @Environment(AppUI.self) private var ui

    var body: some View {
        @Bindable var ui = ui
        VStack(spacing: 0) {
            ReviewHeader(detail: detail)
            Divider()
            switch ui.tab {
            case .session:
                SessionView(detail: detail)
            case .findings:
                FindingsView(detail: detail)
            case .knowledge:
                KnowledgeView(knowledge: detail.knowledge)
            }
        }
        .navigationTitle(detail.pr.project + "#" + String(detail.pr.number))
        .navigationSubtitle(detail.pr.title ?? "")
        .toolbar {
            ToolbarItem(placement: .principal) {
                Picker("View", selection: $ui.tab) {
                    Text("Session").tag(DetailTab.session)
                    Text("Findings").tag(DetailTab.findings)
                    Text("Knowledge").tag(DetailTab.knowledge)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
            }
            ToolbarItem {
                Button {
                    Task { await model.reviewNow() }
                } label: {
                    Label("Review Now", systemImage: "arrow.clockwise")
                }
                .help("Review the pull request again at its current head")
                .disabled(detail.busy)
            }
        }
    }
}

struct ReviewHeader: View {
    let detail: ReviewDetail

    var body: some View {
        HStack(spacing: 14) {
            Label(Format.shortSha(detail.pr.headSha), systemImage: "number")
                .help(detail.pr.headSha ?? "")
            if let base = detail.pr.baseRef {
                Label(base, systemImage: "arrow.triangle.branch")
            }
            if let author = detail.pr.author, !author.isEmpty {
                Label(author, systemImage: "person")
            }
            if let requirement = detail.pr.requirement {
                Label(requirement, systemImage: "link")
            }
            Text(Labels.status(detail.pr.state))
            Spacer()
            if detail.busy {
                ProgressView()
                    .controlSize(.small)
                Text("Working…")
            }
        }
        .font(.callout)
        .foregroundStyle(.secondary)
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
    }
}
#endif
