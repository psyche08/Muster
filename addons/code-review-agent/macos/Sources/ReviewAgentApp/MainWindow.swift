// The main window: the PRs under review on the left (one session per PR),
// the selected PR's session, findings and knowledge on the right.
#if canImport(SwiftUI)
import AppKit
import ReviewAgentCore
import SwiftUI

struct MainWindow: View {
    @Environment(AppModel.self) private var model
    @Environment(AppUI.self) private var ui

    var body: some View {
        @Bindable var ui = ui
        NavigationSplitView {
            ReviewList()
                .navigationSplitViewColumnWidth(min: 220, ideal: 270, max: 380)
        } detail: {
            DetailArea()
        }
        .toolbar {
            ToolbarItem(placement: .navigation) {
                Button {
                    ui.showNewReview = true
                } label: {
                    Label("New Review", systemImage: "plus")
                }
                .help("Start reviewing a pull request")
                .disabled(!model.isRunning)
            }
        }
        .sheet(isPresented: $ui.showNewReview) {
            NewReviewSheet()
                .environment(model)
        }
    }
}

@MainActor
struct ReviewList: View {
    @Environment(AppModel.self) private var model
    @Environment(AppUI.self) private var ui

    var body: some View {
        @Bindable var ui = ui
        let selection = Binding<String?>(get: { model.selectedKey }, set: { model.select($0) })
        List(selection: selection) {
            ForEach(reviews) { review in
                ReviewRow(review: review)
                    .tag(review.key)
            }
        }
        .searchable(text: $ui.search, placement: .sidebar, prompt: "Filter")
        .overlay {
            if model.isRunning && model.overview?.reviews.isEmpty == true {
                ContentUnavailableView("No reviews yet", systemImage: "text.bubble",
                                       description: Text("Open a pull request with New Review, or send the engine a pr.opened event."))
            }
        }
        .safeAreaInset(edge: .bottom) {
            EngineFooter()
        }
    }

    private var reviews: [ReviewSummary] {
        let all = model.overview?.reviews ?? []
        let query = ui.search.trimmingCharacters(in: .whitespaces)
        guard !query.isEmpty else { return all }
        return all.filter { review in
            [review.label, review.title, review.requirement ?? ""].contains { $0.localizedCaseInsensitiveContains(query) }
        }
    }
}

struct ReviewRow: View {
    let review: ReviewSummary

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 6) {
                Text(review.label)
                    .font(.headline)
                if review.running {
                    ProgressView()
                        .controlSize(.small)
                }
                Spacer(minLength: 4)
                if let verdict = review.verdict {
                    VerdictBadge(verdict: verdict)
                }
            }
            if !review.title.isEmpty {
                Text(review.title)
                    .lineLimit(2)
            }
            HStack(spacing: 8) {
                Text("\(review.open) open")
                if let requirement = review.requirement {
                    Text(requirement)
                }
                if review.status != "open" {
                    Text(Labels.status(review.status))
                }
            }
            .font(.caption)
            .foregroundStyle(.secondary)
        }
        .padding(.vertical, 3)
    }
}

/// Credits, queue and reviewers under the list.
struct EngineFooter: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            if let overview = model.overview {
                Text("Credits \(Format.money(overview.budget.spentUsd)) of \(Format.money(overview.budget.limitUsd))")
                HStack(spacing: 8) {
                    Text(overview.engines.joined(separator: " + "))
                    if overview.queued > 0 {
                        Text("\(overview.queued) queued")
                    }
                }
            }
            if let error = model.lastError {
                Label(error, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.orange)
                    .lineLimit(3)
                    .help(error)
            }
        }
        .font(.caption)
        .foregroundStyle(.secondary)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(10)
        .background(.bar)
    }
}

/// The right side: the selected PR, or what the engine is doing.
struct DetailArea: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        switch model.phase {
        case .running:
            if let detail = model.detail {
                ReviewDetailView(detail: detail)
            } else if model.selectedKey != nil {
                ProgressView()
            } else if model.overview?.projects.isEmpty == true {
                NoProjectsView()
            } else {
                ContentUnavailableView("Select a pull request", systemImage: "text.bubble",
                                       description: Text("Each pull request has one session: its review rounds, your messages and the agent's answers."))
            }
        case .starting:
            ProgressView("Starting the engine…")
        case .stopped:
            ContentUnavailableView {
                Label("The engine is stopped", systemImage: "pause.circle")
            } actions: {
                Button("Start Engine") {
                    Task { await model.start() }
                }
            }
        case let .needsConfig(url):
            ConfigNeededView(config: url)
        case .missingEngine:
            ContentUnavailableView("No engine", systemImage: "shippingbox",
                                   description: Text("This build of Review Agent has no engine. Build the app with packaging/build_app.py, or set REVIEW_AGENT_ENGINE to a review-agent program."))
        case let .failed(text):
            EngineFailedView(text: text)
        }
    }
}

struct EngineFailedView: View {
    let text: String
    @Environment(AppModel.self) private var model

    var body: some View {
        ContentUnavailableView {
            Label("The engine is not running", systemImage: "exclamationmark.octagon")
        } description: {
            ScrollView {
                Text(text)
                    .font(.callout.monospaced())
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(maxHeight: 220)
        } actions: {
            HStack {
                Button("Restart Engine") {
                    Task { await model.restart() }
                }
                .buttonStyle(.borderedProminent)
                Button("Open Config") {
                    NSWorkspace.shared.open(model.setup.config)
                }
                if let log = model.setup.log {
                    Button("Open Log") {
                        NSWorkspace.shared.open(log)
                    }
                }
            }
            .fixedSize()
        }
    }
}

/// The engine runs but the config names no project yet.
struct NoProjectsView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        ContentUnavailableView {
            Label("Add your projects", systemImage: "folder.badge.plus")
        } description: {
            Text("The config has no projects yet. Add a [projects.<name>] table for each repository to review, then restart the engine.")
        } actions: {
            HStack {
                Button("Open Config") {
                    NSWorkspace.shared.open(model.setup.config)
                }
                Button("Restart Engine") {
                    Task { await model.restart() }
                }
            }
            .fixedSize()
        }
    }
}

/// No config file yet: write a starter one, or choose an existing file.
@MainActor
struct ConfigNeededView: View {
    let config: URL
    @Environment(AppModel.self) private var model
    @State private var language = ConfigNeededView.defaultLanguage

    var body: some View {
        ContentUnavailableView {
            Label("Set up Review Agent", systemImage: "gearshape")
        } description: {
            VStack(spacing: 8) {
                Text("There is no config at \(config.path) yet.")
                Text("Create a starter config, then add your projects to it. Or choose a config you already have.")
                if !model.commandOutput.isEmpty {
                    Text(model.commandOutput)
                        .font(.caption.monospaced())
                        .textSelection(.enabled)
                }
            }
        } actions: {
            VStack(spacing: 10) {
                HStack {
                    Text("Language of the reviews")
                    TextField("Language of the reviews", text: $language)
                        .labelsHidden()
                        .frame(width: 180)
                }
                HStack {
                    Button("Create Starter Config") {
                        Task { await model.createStarterConfig(language: language) }
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(model.commandRunning || language.trimmingCharacters(in: .whitespaces).isEmpty)
                    Button("Choose Config…") {
                        guard let url = ConfigFile.choose() else { return }
                        Preferences.setConfigPath(url)
                        Task { await model.useConfig(url) }
                    }
                }
            }
            .fixedSize()
        }
    }

    nonisolated static var defaultLanguage: String {
        switch Locale.current.language.languageCode?.identifier {
        case "zh": return "Simplified Chinese"
        case "ja": return "Japanese"
        default: return "English"
        }
    }
}

@MainActor
enum ConfigFile {
    static func choose() -> URL? {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        panel.message = String(localized: "Choose a review-agent.toml")
        guard panel.runModal() == .OK else { return nil }
        return panel.url
    }
}
#endif
