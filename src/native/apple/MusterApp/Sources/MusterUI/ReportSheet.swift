#if canImport(SwiftUI)
import MusterCore
import SwiftUI

/// Report a problem (ADR 0391). Rust owns the devices, sessions and every
/// step. The chosen device redacts its log tails and the chosen sessions and
/// returns them for review; nothing leaves that device until Publish files
/// the report as an issue in the owner's private repository.
struct ReportSheet: View {
    let core: MusterCore
    let report: Muster_App_ReportView
    @State private var chosen: Set<String> = []
    @State private var description = ""
    @State private var title = ""
    @State private var logs = true
    @State private var seeded = false

    private var prepared: Bool { !report.files.isEmpty }
    private var busy: Bool { report.preparing || report.submitting }

    var body: some View {
        NavigationStack {
            Form {
                if !report.issueURL.isEmpty {
                    filedSection
                } else if prepared {
                    reviewSections
                } else {
                    chooseSections
                }
                if !report.error.isEmpty {
                    Section { Text(report.error).foregroundStyle(.red) }
                }
            }
            .groupedForm()
            .navigationTitle("Report a problem")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(report.issueURL.isEmpty ? "Cancel" : "Done") { core.reportClose() }
                }
                ToolbarItem(placement: .confirmationAction) { primaryButton }
            }
            .onAppear {
                guard !seeded else { return }
                seeded = true
                chosen = Set(report.selected)
            }
        }
        #if os(macOS)
        .frame(minWidth: 520, minHeight: 560)
        #endif
    }

    @ViewBuilder
    private var primaryButton: some View {
        if busy {
            ProgressView()
        } else if !report.issueURL.isEmpty {
            EmptyView()
        } else if prepared {
            Button("Publish") { core.reportSubmit(title: title) }
                .disabled(title.trimmingCharacters(in: .whitespaces).isEmpty)
        } else {
            Button("Prepare") {
                core.reportPrepare(device: report.deviceID, sessions: report.sessions.map(\.id).filter(chosen.contains),
                                   description: description, logs: logs)
            }
            .disabled(report.deviceID.isEmpty || (chosen.isEmpty && !logs))
        }
    }

    @ViewBuilder
    private var chooseSections: some View {
        Section {
            if report.devices.isEmpty {
                Text("No device here takes problem reports yet. Update Muster on your Mac.")
                    .foregroundStyle(.secondary)
            } else {
                Picker("Device", selection: Binding(get: { report.deviceID }, set: { core.reportOpen(device: $0, sessions: []) })) {
                    ForEach(report.devices, id: \.deviceID) { Text($0.name).tag($0.deviceID) }
                }
            }
            Toggle("Include this device's logs", isOn: $logs)
        } footer: {
            Text("The device reads the last 1 MB of each Muster log and the chosen sessions, and redacts them before anything is shown here.")
        }
        Section("What went wrong") {
            TextField("Steps, what you expected, what happened", text: $description, axis: .vertical)
                .lineLimit(3...8)
        }
        Section {
            if report.sessions.isEmpty {
                Text("No sessions of this device are loaded. Open the device on the Agents screen to list them.")
                    .foregroundStyle(.secondary)
            }
            ForEach(report.sessions, id: \.id) { session in
                Button {
                    if chosen.contains(session.id) { chosen.remove(session.id) } else if chosen.count < 8 { chosen.insert(session.id) }
                } label: {
                    HStack {
                        Image(systemName: chosen.contains(session.id) ? "checkmark.circle.fill" : "circle")
                            .foregroundStyle(chosen.contains(session.id) ? Color.accentColor : .secondary)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(session.title.isEmpty ? String(localized: "Untitled session") : session.title).lineLimit(1)
                            Text(session.provider).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }
                .buttonStyle(.plain)
            }
        } header: {
            Text("Sessions with the problem")
        } footer: {
            Text("Up to 8. Each is included as text: messages, tool calls and results, shortened.")
        }
    }

    @ViewBuilder
    private var reviewSections: some View {
        Section {
            TextField("Title", text: $title)
        } header: {
            Text("Issue title")
        } footer: {
            Text("Publishing files an issue in your private reports repository with these files. Redaction removes keys, tokens, email addresses, your home folder and device names, but not everything you wrote: read the files first.")
        }
        Section("Files to publish") {
            ForEach(report.files, id: \.name) { file in
                DisclosureGroup {
                    // Up to 4,000 characters of long log lines: scroll both ways.
                    ScrollView([.horizontal, .vertical]) {
                        Text(file.excerpt)
                            .font(.system(.caption, design: .monospaced))
                            .textSelection(.enabled)
                            .fixedSize()
                    }
                    .frame(maxHeight: 240)
                } label: {
                    LabeledContent(file.name, value: ByteCountFormatter.string(fromByteCount: Int64(file.bytes), countStyle: .file))
                }
            }
        }
        Section {
            Button("Start over", role: .destructive) { core.reportOpen(device: report.deviceID, sessions: Array(chosen)) }
        }
    }

    @ViewBuilder
    private var filedSection: some View {
        Section {
            Label("Report filed", systemImage: "checkmark.seal")
            if let url = URL(string: report.issueURL) {
                Link(report.issueURL, destination: url)
            }
        } footer: {
            Text("The issue is in your private reports repository.")
        }
    }
}
#endif
