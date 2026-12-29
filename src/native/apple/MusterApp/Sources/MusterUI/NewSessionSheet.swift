#if canImport(SwiftUI)
import MusterCore
import SwiftUI

/// The one way to start an agent session (ADR 0020): a device, any provider
/// it offers (a native CLI or a desktop app), a folder typed, picked from
/// recent folders, projects and environments, or browsed on that device,
/// and an optional model. Rust owns every choice; this view keeps only the
/// text being typed.
struct NewSessionSheet: View {
    let core: MusterCore
    let form: Muster_App_NewSessionView
    let draft: Muster_App_NativeCreate?
    @Environment(\.dismiss) private var dismiss
    @State private var directory = ""
    @State private var model = ""
    @State private var effort = ""
    @State private var prompt = ""
    @State private var gatewayHandle = ""
    @State private var autoTranslation: Bool?
    @State private var browsing = false
    @State private var restored = false
    @State private var restoringTarget = false
    @State private var search = ""

    private var device: Muster_App_NewSessionDevice? { form.devices.first { $0.deviceID == form.deviceID } }
    private var provider: Muster_App_NewSessionProvider? { device?.providers.first { $0.id == form.provider } }
    private var isCLI: Bool { provider?.kind == "cli" }
    private var ready: Bool {
        guard let provider, !form.creating, !form.autoTranslation.busy else { return false }
        let folder = directory.trimmingCharacters(in: .whitespaces)
        let typed = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        return !folder.isEmpty && (!provider.needsPrompt || !typed.isEmpty) && (gatewayHandle.isEmpty || form.gateways.contains { $0.handle == gatewayHandle })
    }

    private var modelInput: Binding<String> {
        Binding(get: { model }, set: { choice in
            if choice != model { effort = "" }
            model = choice
        })
    }

    private var effortChoices: [String] {
        form.modelChoices.first { $0.name == model }?.efforts ?? form.efforts
    }

    private var placesTitle: LocalizedStringKey {
        switch form.placeKind {
        case "project": "Codex projects"
        case "environment": "Claude environments"
        case "workspace": "Recent workspaces"
        default: "Recent folders"
        }
    }

    private var matches: [Muster_App_NewSessionPlace] {
        let query = search.trimmingCharacters(in: .whitespacesAndNewlines)
        return query.isEmpty ? form.places : form.places.filter {
            $0.name.localizedStandardContains(query) || $0.path.localizedStandardContains(query)
        }
    }

    @ViewBuilder private func choices(_ items: [Muster_App_NewSessionProvider]) -> some View {
        ForEach(items, id: \.id) { item in
            Button {
                core.newSessionSelect(device: form.deviceID, provider: item.id)
            } label: {
                Label(item.label, systemImage: item.id == form.provider ? "checkmark" :
                        item.kind == "app" ? "macwindow" : "terminal")
            }
        }
    }

    private var placePicker: some View {
        Section {
            HStack {
                Text(placesTitle).font(.headline)
                Spacer()
                if form.placesLoading {
                    ProgressView().controlSize(.small)
                } else {
                    Button {
                        if form.places.contains(where: { $0.path == directory }) { directory = "" }
                        search = ""
                        core.newSessionSelect(device: form.deviceID, provider: form.provider)
                    } label: {
                        Label("Refresh", systemImage: "arrow.clockwise").labelStyle(.iconOnly)
                    }
                    .buttonStyle(.borderless)
                    .accessibilityIdentifier("new-session-refresh")
                }
            }
            if !form.placesError.isEmpty {
                Label(form.placesError, systemImage: "exclamationmark.triangle").foregroundStyle(.secondary)
            } else if !form.placesLoading {
                if form.places.isEmpty {
                    Text("No saved locations for this provider").foregroundStyle(.secondary)
                } else {
                    if form.places.count > 5 || !search.isEmpty {
                        HStack {
                            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                            TextField("Search names or paths", text: $search).autocorrectionDisabled()
                        }
                    }
                    let visible = matches
                    if visible.isEmpty { Text("No matches").foregroundStyle(.secondary) }
                    ForEach(visible, id: \.path) { place in
                        Button { directory = place.path } label: {
                            PlaceRow(place: place, chosen: directory == place.path)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Picker("Device", selection: Binding(get: { form.deviceID }, set: { core.newSessionSelect(device: $0) })) {
                        ForEach(form.devices, id: \.deviceID) { d in
                            Text(d.isSelf ? String(localized: "\(d.name) (this device)") : d.name).tag(d.deviceID)
                        }
                    }
                    LabeledContent("Provider") {
                        Menu {
                            let items = device?.providers ?? []
                            let apps = items.filter { $0.kind == "app" }
                            let cli = items.filter { $0.kind == "cli" }
                            if !apps.isEmpty { Section("Desktop apps") { choices(apps) } }
                            if !cli.isEmpty { Section("Command line") { choices(cli) } }
                        } label: {
                            Label(provider?.label ?? "–", systemImage: isCLI ? "terminal" : "macwindow")
                        }
                        .accessibilityIdentifier("new-session-provider")
                    }
                }
                if provider != nil { placePicker }
                Section {
                    TextField("Absolute folder on \(device?.name ?? String(localized: "the device"))", text: $directory)
                        .font(.system(.body, design: .monospaced))
                        .autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        #endif
                        .accessibilityIdentifier("new-session-directory")
                    if form.canBrowse {
                        Button { browsing = true } label: {
                            Label("Browse folders on \(device?.name ?? String(localized: "the device"))", systemImage: "folder")
                        }
                    }
                } header: {
                    Text("Folder")
                }
                if !form.fixedTarget {
                    Section {
                        HStack {
                            TextField(form.selectsOrcaAgent ? "Orca Agent ID" : "Model (provider default)", text: modelInput)
                                .autocorrectionDisabled()
                                #if os(iOS)
                                .textInputAutocapitalization(.never)
                                #endif
                            if !form.models.isEmpty && gatewayHandle.isEmpty {
                                Menu {
                                    Button("Provider default") { modelInput.wrappedValue = "" }
                                    ForEach(form.models, id: \.self) { name in Button(name) { modelInput.wrappedValue = name } }
                                } label: {
                                    Label(form.selectsOrcaAgent ? "Orca Agent" : "Model", systemImage: "chevron.up.chevron.down")
                                        .labelStyle(.titleAndIcon)
                                }
                                .accessibilityIdentifier("new-session-model")
                                .accessibilityLabel(form.selectsOrcaAgent ? "Choose an Orca agent" : "Choose a model")
                            }
                        }
                        .disabled(!gatewayHandle.isEmpty)
                        if !form.efforts.isEmpty {
                            Picker("Effort", selection: $effort) {
                                Text("Provider default").tag("")
                                ForEach(effortChoices, id: \.self) { level in
                                    Text(verbatim: level).tag(level)
                                }
                            }
                            .pickerStyle(.menu)
                            .accessibilityIdentifier("new-session-effort")
                            .disabled(effortChoices.isEmpty)
                            .onChange(of: effortChoices) { _, levels in
                                if !levels.contains(effort) { effort = "" }
                            }
                        }
                        if isCLI {
                            Picker("Muster gateway", selection: $gatewayHandle) {
                                Text("Personal account").tag("")
                                ForEach(form.gateways, id: \.handle) { option in
                                    Text(verbatim: option.name + (option.external ? " · HTTPS" : " · LAN / VNet")).tag(option.handle)
                                }
                            }.accessibilityIdentifier("new-session-gateway")
                            if !form.gatewayError.isEmpty {
                                Text(verbatim: form.gatewayError).font(.footnote)
                            }
                        }
                    } header: {
                        Text(form.selectsOrcaAgent ? "Orca Agent" : "Model")
                    } footer: {
                        Text(form.selectsOrcaAgent
                             ? "Enter an installed agent ID, such as dsh, or leave blank for the Orca default. The Mac checks availability before creating the chat."
                             : !gatewayHandle.isEmpty
                             ? "This session uses the selected route and a private CLI profile."
                             : "Leave empty for the provider's own default. The list shows models this provider offered before.")
                    }
                }
                if form.hasAutoTranslation {
                    Section {
                        AutoTranslationToggle(status: form.autoTranslation, enabled: Binding(
                            get: { form.autoTranslation.available && (autoTranslation ?? form.autoTranslation.enabled) },
                            set: { autoTranslation = $0 }
                        ))
                    } footer: {
                        if form.autoTranslation.available {
                            Text("Choose draft and reply languages in Agent settings. Code and commands stay unchanged.")
                        }
                    }
                }
                if provider?.needsPrompt == true {
                    Section {
                        TextEditor(text: $prompt).frame(minHeight: 100)
                    } header: {
                        Text("First message")
                    } footer: {
                        if form.requiresUnlocked {
                            Text("Unlock the Mac before creating this session. The app must be ready to receive the first message.")
                        } else {
                            Text("Opens a new session in the app on that Mac and sends this message. Muster checks your Locked Use permission when that Mac is locked.")
                        }
                    }
                }
            }
            .groupedForm()
            .navigationTitle("New session")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .navigationDestination(isPresented: $browsing) {
                FolderBrowser(core: core, deviceID: form.deviceID, browser: form.browser) { chosen in
                    directory = chosen
                    browsing = false
                }
            }
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Create") {
                        core.createSession(device: form.deviceID, provider: form.provider,
                                           directory: directory.trimmingCharacters(in: .whitespaces),
                                           model: gatewayHandle.isEmpty ? model.trimmingCharacters(in: .whitespaces) : "",
                                           effort: effort, prompt: prompt, gatewayHandle: gatewayHandle,
                                           autoTranslation: form.autoTranslation.available ? (autoTranslation ?? form.autoTranslation.enabled) : nil)
                        dismiss()
                    }.disabled(!ready)
                }
            }
            .onAppear {
                guard !restored else { return }
                restored = true
                if let draft, form.devices.contains(where: { d in
                    d.deviceID == draft.deviceID && d.providers.contains { $0.id == draft.provider }
                }) {
                    restoringTarget = draft.deviceID != form.deviceID || draft.provider != form.provider
                    autoTranslation = draft.hasAutoTranslation ? draft.autoTranslation : nil
                    directory = draft.directory; prompt = draft.prompt; model = draft.model; effort = draft.effort
                    core.newSessionSelect(device: draft.deviceID, provider: draft.provider)
                } else {
                    core.newSessionSelect()
                }
            }
            .onChange(of: [form.deviceID, form.provider]) { _, _ in
                search = ""
                gatewayHandle = ""
                browsing = false
                defer { restoringTarget = false }
                if restoringTarget, draft?.deviceID == form.deviceID, draft?.provider == form.provider { return }
                autoTranslation = nil
                directory = ""
                model = ""
                effort = ""
            }
        }
        #if os(macOS)
        .frame(minWidth: 480, minHeight: 560)
        #endif
    }
}

private struct PlaceRow: View {
    let place: Muster_App_NewSessionPlace
    let chosen: Bool
    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: place.kind == "recent" ? "clock" : place.kind == "project" ? "folder" : "square.stack.3d.up")
                .frame(width: 20).foregroundStyle(chosen ? Color.accentColor : Color.secondary)
            VStack(alignment: .leading, spacing: 2) {
                Text(place.name).fontWeight(chosen ? .semibold : .regular).lineLimit(1)
                Text(place.path).font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            }
            Spacer()
            if chosen { Image(systemName: "checkmark").foregroundStyle(Color.accentColor) }
        }
        .contentShape(Rectangle())
    }
}

/// One folder on the chosen device at a time; Rust lists it (folder names
/// only) and keeps the listing.
private struct FolderBrowser: View {
    let core: MusterCore
    let deviceID: String
    let browser: Muster_App_NewSessionBrowser
    let choose: (String) -> Void

    var body: some View {
        List {
            if !browser.error.isEmpty {
                Label(browser.error, systemImage: "exclamationmark.triangle").foregroundStyle(.secondary)
            }
            if !browser.parent.isEmpty {
                Button { core.newSessionBrowse(device: deviceID, path: browser.parent) } label: {
                    Label("Up to \(folderName(browser.parent))", systemImage: "arrow.turn.left.up")
                }
            }
            ForEach(browser.entries, id: \.name) { entry in
                Button { core.newSessionBrowse(device: deviceID, path: entry.path) } label: {
                    HStack {
                        Image(systemName: "folder").foregroundStyle(Color.accentColor)
                        Text(entry.name).lineLimit(1)
                        if entry.repository {
                            Text("git").font(.caption2.monospaced()).padding(.horizontal, 5).padding(.vertical, 1)
                                .background(Color.secondary.opacity(0.15), in: Capsule())
                        }
                        Spacer()
                        Image(systemName: "chevron.right").font(.caption).foregroundStyle(.tertiary)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            if browser.truncated {
                Text("Only the first 500 folders are shown; type the path to go further.").font(.caption).foregroundStyle(.secondary)
            }
            if browser.entries.isEmpty && !browser.loading && browser.error.isEmpty && !browser.path.isEmpty {
                Text("No sub-folders").foregroundStyle(.secondary)
            }
        }
        .overlay { if browser.loading && browser.entries.isEmpty { ProgressView() } }
        .navigationTitle(browser.path.isEmpty ? String(localized: "Folders") : folderName(browser.path))
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .safeAreaInset(edge: .bottom) {
            VStack(spacing: 8) {
                Text(browser.path).font(.caption.monospaced()).foregroundStyle(.secondary)
                    .lineLimit(2).truncationMode(.middle).frame(maxWidth: .infinity, alignment: .leading)
                HStack {
                    if !browser.home.isEmpty && browser.home != browser.path {
                        Button { core.newSessionBrowse(device: deviceID, path: "") } label: { Label("Home", systemImage: "house") }
                    }
                    Spacer()
                    Button("Use this folder") { choose(browser.path) }
                        .buttonStyle(.borderedProminent)
                        .disabled(browser.path.isEmpty || browser.loading)
                }
            }
            .padding()
            .background(.bar)
        }
        .onAppear {
            if browser.path.isEmpty && !browser.loading { core.newSessionBrowse(device: deviceID, path: "") }
        }
    }

    private func folderName(_ path: String) -> String {
        let trimmed = path.trimmingCharacters(in: CharacterSet(charactersIn: "/\\"))
        return trimmed.split(whereSeparator: { $0 == "/" || $0 == "\\" }).last.map(String.init) ?? path
    }
}
#endif
