// Start reviewing a pull request the engine has not seen. Usually a
// coding agent or a webhook sends pr.opened; this is the same by hand.
#if canImport(SwiftUI)
import ReviewAgentCore
import SwiftUI

@MainActor
struct NewReviewSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var project = ""
    @State private var number = ""
    @State private var title = ""
    @State private var requirement = ""
    @State private var working = false
    @State private var error: String?

    private var projects: [String] { model.overview?.projects ?? [] }
    private var prNumber: Int? { Int(number.trimmingCharacters(in: .whitespaces)).flatMap { $0 > 0 ? $0 : nil } }

    var body: some View {
        Form {
            if projects.isEmpty {
                Text("The config has no projects yet.")
                    .foregroundStyle(.secondary)
            } else {
                Picker("Project", selection: $project) {
                    ForEach(projects, id: \.self) { name in
                        Text(name).tag(name)
                    }
                }
            }
            TextField("Pull request number", text: $number)
            TextField("Title (optional)", text: $title)
            TextField("Requirement (optional)", text: $requirement)
                .help("Pull requests of the same requirement are reviewed with each other in view")
            if let error {
                Label(error, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.orange)
            }
        }
        .formStyle(.grouped)
        .frame(width: 440)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button("Cancel") { dismiss() }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button("Review") { submit() }
                    .disabled(working || project.isEmpty || prNumber == nil)
            }
        }
        .onAppear {
            if project.isEmpty { project = projects.first ?? "" }
        }
    }

    private func submit() {
        guard let pr = prNumber else { return }
        working = true
        Task {
            let opened = await model.openPR(project: project, number: pr, title: title, requirement: requirement)
            working = false
            if opened {
                dismiss()
            } else {
                error = model.lastError
            }
        }
    }
}
#endif
