#if canImport(SwiftUI)
import MusterCore
import SwiftUI

extension Muster_App_WorkDisplay.Group {
    var label: String { name.isEmpty ? defaultName : name }
}

struct MergeGroupSettings: View {
    let core: MusterCore
    @ObservedObject var model: MusterModel
    let groups: [Muster_App_WorkDisplay.Group]

    private struct Selection: Identifiable {
        let group: Muster_App_WorkDisplay.Group
        var id: Int { group.id.rawValue }
    }
    @State private var selection: Selection?

    var body: some View {
        Section {
            ForEach(groups.filter { !$0.inactive }, id: \.id) { group in
                Button { selection = Selection(group: group) } label: {
                    HStack {
                        Label { Text(verbatim: group.label) } icon: { Image(systemName: "square.3.layers.3d") }
                            .foregroundStyle(.primary).lineLimit(1)
                        Spacer()
                        if group.heading.isEmpty {
                            Text("Name and count").foregroundStyle(.secondary)
                        } else if group.heading == "{name}" {
                            Text("Name only").foregroundStyle(.secondary)
                        } else {
                            Text(verbatim: group.heading).font(.caption.monospaced())
                                .foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                        }
                        Image(systemName: "chevron.right").font(.caption).foregroundStyle(.tertiary)
                    }.contentShape(Rectangle())
                }.buttonStyle(.plain)
                .accessibilityIdentifier("merge-group-edit-\(group.id.rawValue)")
            }
            if let slot = groups.first(where: \.inactive) {
                Button { selection = Selection(group: slot) } label: {
                    Label("Add group", systemImage: "plus")
                }.buttonStyle(.borderless)
            }
        } header: {
            Text("Group headings")
        } footer: {
            Text("Choose a group to edit its name, heading and initial display.")
        }
        .sheet(item: $selection) { item in
            MergeGroupEditor(core: core, model: model, group: item.group)
        }
    }
}

private struct MergeGroupEditor: View {
    typealias Record = Muster_App_WorkDisplay.Group
    typealias Presentation = Muster_App_WorkDisplay.Presentation
    let core: MusterCore
    @ObservedObject var model: MusterModel
    let creating: Bool
    @State private var draft: Record
    @State private var removing = false
    @Environment(\.dismiss) private var dismiss

    init(core: MusterCore, model: MusterModel, group: Record) {
        self.core = core
        self.model = model
        creating = group.inactive
        var copy = group
        copy.inactive = false
        _draft = State(initialValue: copy)
    }

    // A response to an earlier keystroke cannot validate a newer draft.
    private var preview: Muster_App_GroupPreview? {
        let result = model.vm.groupPreview
        return result.hasDraft && result.draft == draft ? result : nil
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Group name", text: $draft.name, prompt: Text(verbatim: draft.defaultName))
                    Picker("Initial display", selection: $draft.presentation) {
                        Text("Use group default").tag(Presentation.unspecified)
                        Text("Expanded").tag(Presentation.expanded)
                        Text("Collapsed").tag(Presentation.collapsed)
                    }
                }
                Section {
                    TextField("Heading format", text: $draft.heading, prompt: Text("Name and count"), axis: .vertical)
                        .font(.body.monospaced()).lineLimit(1...5).autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        #endif
                    HStack {
                        Menu("Presets") {
                            Button("Name and count") { draft.heading = "" }
                            Button("Name only") { draft.heading = "{name}" }
                            Button("Message types") { draft.heading = "{types} · {count}" }
                            Button("If / else") { draft.heading = "{if commands}{name} · {commands}{else}{types}{end}" }
                        }
                        Menu("Insert variable") {
                            ForEach(["name", "types", "count", "reasoning", "updates", "commands",
                                     "searches", "reads", "tools", "completed"], id: \.self) { key in
                                Button { draft.heading += "{\(key)}" } label: { Text(verbatim: "{\(key)}") }
                            }
                        }
                    }
                } header: {
                    Text("Heading")
                } footer: {
                    Text("Enter fixed text or combine variables. Type variables count steps. Use {types} for their names and {count} for the total.")
                }
                Section {
                    if let preview {
                        if preview.error.isEmpty {
                            Label { Text(verbatim: preview.example) } icon: { Image(systemName: "square.3.layers.3d") }
                        } else {
                            Text(verbatim: preview.error).foregroundStyle(.red)
                        }
                    } else {
                        ProgressView().controlSize(.small)
                    }
                } header: {
                    Text("Preview")
                } footer: {
                    Text("Sample completed group with one reasoning step, two commands and one search.")
                }
                Section {
                    DisclosureGroup("Conditional headings") {
                        Text("Use a count or compare it with a number. A nonzero value is true. The else branch is optional.")
                        Text(verbatim: "{if commands > 1}{commands} × {name}{else}{types}{end}")
                            .font(.callout.monospaced()).textSelection(.enabled)
                        Text("Use {completed} for finished turns. Double braces print literal braces.")
                    }
                    if !creating {
                        Button("Delete group", role: .destructive) { removing = true }
                            .confirmationDialog("Delete this group and keep its messages separate?", isPresented: $removing) {
                                Button("Delete group", role: .destructive) {
                                    var deleted = draft
                                    deleted.inactive = true
                                    save(deleted)
                                }
                            }
                    }
                }
            }
            .groupedForm()
            .navigationTitle(creating ? Text("Add group") : Text("Edit group"))
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") { save(draft) }.disabled(preview?.error.isEmpty != true)
                }
            }
        }
        #if os(macOS)
        .frame(minWidth: 490, idealWidth: 525, minHeight: 510, idealHeight: 580)
        #endif
        .onChange(of: draft, initial: true) { _, value in
            core.send(.setWorkDisplay(.with { $0.group = value; $0.preview = true }))
        }
        .onDisappear { core.send(.setWorkDisplay(.with { $0.preview = true })) }
    }

    private func save(_ group: Record) {
        core.send(.setWorkDisplay(.with { $0.group = group }))
        dismiss()
    }
}
#endif
