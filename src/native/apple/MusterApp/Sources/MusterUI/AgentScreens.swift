// Agent sessions and the chat with one of them. Options shown for an
// interaction are exactly what the provider offered (SECURITY I7).
#if canImport(SwiftUI)
import MusterCore
import SwiftUI
import MarkdownUI

struct AgentsView: View {
    let core: MusterCore
    let agents: Muster_App_AgentsView
    let picker: Muster_App_DevicePickerView
    let shown: String
    @State private var creating = false

    init(core: MusterCore, vm: ViewModel) {
        self.core = core
        agents = vm.agents
        picker = vm.devicePicker
        shown = vm.screen == .chat ? "\(vm.chat.deviceID):\(vm.chat.session.id)" : ""
    }

    var body: some View {
        // Row actions/highlights must not capture this view's entire catalog.
        let core = core, shown = shown
        List {
            if !agents.newSession.devices.isEmpty {
                Button { creating = true } label: {
                    Label(agents.newSession.creating ? "Creating session…" : "New session", systemImage: "plus.bubble")
                }.disabled(agents.newSession.creating)
            }
            if agents.loading || agents.searching {
                HStack { ProgressView(); Text(agents.searching ? "Searching conversations…" : "Loading sessions…").foregroundStyle(.secondary) }
            }
            if !agents.loading && !agents.searching && agents.sections.allSatisfy({ $0.count == 0 }) {
                ContentUnavailableView(agents.query.isEmpty ? "No sessions" : "No matches", systemImage: agents.query.isEmpty ? "bubble.left.and.text.bubble.right" : "magnifyingglass", description: Text(agents.query.isEmpty ? "Codex and Claude sessions on this device show up here." : "Try another word from the title or conversation."))
            }
            ForEach(agents.errors + agents.searchNotices, id: \.self) { error in
                Label(error, systemImage: "info.circle").chatFont(.caption).foregroundStyle(.secondary)
            }
            if agents.searchHasMore {
                Button { core.agentCatalogAction(.searchMore, value: "") } label: {
                    Label("Search more conversations", systemImage: "magnifyingglass")
                }.disabled(agents.searching)
            }
            ForEach(agents.sections, id: \.key) { section in
                CatalogSessionGroup(core: core, section: section, shown: shown, searching: !agents.query.isEmpty)
            }
        }
        #if os(macOS)
        .background(ConversationKeys(target: .catalog))
        #endif
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(spacing: 0) {
                DeviceTabs(picker: picker, selected: agents.deviceID, select: { core.openAgents(device: $0) }, details: { core.selectDevice($0) })
            }
            .background(.bar)
        }
        .searchable(text: Binding(get: { agents.query }, set: { core.agentCatalogAction(.search, value: $0) }), prompt: "Search titles and conversations")
        .navigationTitle("")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .refreshable { core.openAgents(device: agents.deviceID) }
        .sheet(isPresented: $creating) {
            NewSessionSheet(core: core, form: agents.newSession,
                            draft: agents.hasNativeCreateDraft ? agents.nativeCreateDraft : nil)
        }
    }

}

private struct CatalogSessionGroup: View {
    let core: MusterCore
    let section: Muster_App_AgentCatalogSection
    let shown: String
    let searching: Bool
    var body: some View {
        Section {
            ForEach(section.rows, id: \.key) { row in
                CatalogSessionRow(core: core, row: row, displayMinute: Int(Date().timeIntervalSince1970 / 60))
                    .equatable()
                    .listRowBackground(shown == row.session.sourceKey ? Color.accentColor.opacity(0.15) : nil)
            }
            if section.expanded && section.hasMore_p {
                Button { core.agentCatalogAction(.loadMore, value: section.key) } label: {
                    HStack {
                        if section.loadingMore { ProgressView().controlSize(.small) }
                        Text(section.loadingMore ? "Loading…" : "Load more")
                    }
                }.disabled(section.loadingMore)
            }
            if section.expanded && section.count == 0 {
                Text("No sessions").chatFont(.caption).foregroundStyle(.secondary)
            }
        } header: {
            Button { core.agentCatalogAction(.toggleSection, value: section.key) } label: {
                HStack(spacing: 7) {
                    Image(systemName: section.expanded ? "chevron.down" : "chevron.right").chatFont(.micro)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(section.title).chatFont(.sidebarRow)
                        if !section.subtitle.isEmpty {
                            Text(section.subtitle).chatFont(.caption).foregroundStyle(.secondary)
                        }
                    }
                    Spacer()
                    Text("\(section.count)").chatFont(.caption).foregroundStyle(.secondary)
                }.contentShape(Rectangle())
            }.buttonStyle(.plain).textCase(nil).disabled(searching)
            .accessibilityLabel("\(section.title), \(section.count) sessions, \(section.expanded ? String(localized: "expanded") : String(localized: "collapsed"))")

        }
    }
}

struct CatalogSessionRow: View, Equatable {
    let core: MusterCore
    let row: Muster_App_AgentCatalogRow
    let displayMinute: Int
    /// The row key End process was confirmed for, captured when the
    /// confirmation opened (ADR 0019, ADR 0008).
    @State private var endingProcess: String?

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.core === rhs.core && lhs.row == rhs.row && lhs.displayMinute == rhs.displayMinute
    }

    var body: some View {
        HStack(alignment: .top, spacing: 6) {
            if row.depth > 0 {
                Rectangle().fill(Color.secondary.opacity(0.25)).frame(width: 1)
                    .padding(.leading, CGFloat(min(row.depth, 8) - 1) * 14 + 6)
            }
            Button { core.openAgent(row.session.id, device: row.session.deviceID) } label: {
                SessionRow(session: row.session, source: row.sourceLabel, launch: row.launchLabel,
                           activity: row.activity, activityHint: row.activityHint)
            }.buttonStyle(.plain)
            if row.expandable {
                Button { core.agentCatalogAction(.toggleFamily, value: row.key) } label: {
                    Image(systemName: row.expanded ? "chevron.down" : "chevron.right")
                        .chatFont(.caption).frame(width: 24, height: 28).contentShape(Rectangle())
                }.buttonStyle(.plain)
                    .accessibilityLabel(row.expanded ? "Collapse child conversations" : "Expand child conversations")
            }
        }
        .accessibilityIdentifier("agent-row-\(row.session.id)")
        .contextMenu {
            if row.canOrganize || row.canArchive { organizationActions }
            if row.canEndProcess {
                Button("End Process", systemImage: "power", role: .destructive) { endingProcess = row.key }
            }
            if !row.session.parentSessionID.isEmpty {
                Button { core.openAgent(row.session.parentSessionID, device: row.session.deviceID) } label: {
                    Label(row.session.parentTitle.isEmpty ? String(localized: "Parent conversation") : row.session.parentTitle, systemImage: "arrow.turn.up.left")
                }
            }
        }
        .endProcessConfirmation(key: $endingProcess, offered: row.canEndProcess ? row.key : "") { core.agentEndProcess($0) }
        #if os(iOS)
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            if row.canArchive {
                Button("Archive", role: .destructive) { perform(.archive) }.disabled(row.organizing)
            }
            if row.canOrganize {
                Button(row.session.pinned ? "Unpin" : "Pin") { perform(row.session.pinned ? .unpin : .pin) }.tint(.orange).disabled(row.organizing)
            }
        }
        #endif
    }
    private func perform(_ action: Muster_V1_AgentOrganizeRequest.Action) {
        core.agentOrganize(row.key, action: action)
    }
    @ViewBuilder private var organizationActions: some View {
        Group {
            if row.canOrganize {
                Button(row.session.pinned ? "Unpin" : "Pin", systemImage: row.session.pinned ? "pin.slash" : "pin") { perform(row.session.pinned ? .unpin : .pin) }
            }
            if row.canArchive {
                Button("Archive", systemImage: "archivebox", role: .destructive) { perform(.archive) }
            }
        }.disabled(row.organizing)
    }
}

extension Muster_V1_AgentSession {
    var sourceKey: String { "\(deviceID):\(id)" }
}

extension View {
    /// Confirms End process (ADR 0008). `key` holds the row key captured
    /// when the confirmation opened; `offered` is the key Rust offers now,
    /// "" for none. Cancel is the default. The captured key is sent only
    /// while Rust still offers that same key, and a change to the offer
    /// closes the confirmation (ADR 0019). Rust checks the key again.
    func endProcessConfirmation(key: Binding<String?>, offered: String, end: @escaping (String) -> Void) -> some View {
        confirmationDialog("End this session's process?",
                           isPresented: Binding(get: { !(key.wrappedValue ?? "").isEmpty }, set: { if !$0 { key.wrappedValue = nil } }),
                           titleVisibility: .visible, presenting: key.wrappedValue) { captured in
            Button("End Process", role: .destructive) { if !captured.isEmpty, captured == offered { end(captured) } }
            Button("Cancel", role: .cancel) {}.keyboardShortcut(.defaultAction)
        } message: { _ in
            Text("The conversation is kept, and sending a message starts it again. Loops and scheduled tasks in this session stop.")
        }
        .onChange(of: offered) { _, now in
            if let captured = key.wrappedValue, captured != now { key.wrappedValue = nil }
        }
    }
}

/// The device switcher above Agents and Terminals (ADR 0020). Rust orders
/// the devices; a few show as chips, more as the current choice and a
/// searchable list grouped by presence.
struct DeviceTabs: View {
    let picker: Muster_App_DevicePickerView
    let selected: String
    let select: (String) -> Void
    let details: (String) -> Void
    @State private var listing = false

    private var current: Muster_App_DeviceChoice? { picker.devices.first { $0.deviceID == selected } }

    var body: some View {
        HStack(spacing: 8) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    // With many devices and one chosen, "All devices" shrinks to its
                    // icon so the chosen device and the list button both fit.
                    chip(String(localized: "All devices"), id: "*", symbol: "square.grid.2x2", online: nil,
                         compact: picker.overflow && current != nil)
                    if picker.overflow {
                        if let current { device(current) }
                    } else {
                        ForEach(picker.devices, id: \.deviceID) { device($0) }
                    }
                }
                .padding(.leading).padding(.vertical, 10)
                .padding(.trailing, picker.overflow ? 0 : 16)
            }
            if picker.overflow {
                Button { listing = true } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "list.bullet")
                        Text("\(picker.online)/\(picker.devices.count)").monospacedDigit()
                        Image(systemName: "chevron.down").font(.caption2.weight(.semibold))
                    }
                    .chatFont(.control.weight(.medium))
                    .padding(.horizontal, 10).padding(.vertical, 8)
                    .background(Color.secondary.opacity(0.1), in: Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Choose a device, \(picker.online) of \(picker.devices.count) online")
                .padding(.trailing)
                #if os(iOS)
                .sheet(isPresented: $listing) { list.presentationDetents([.medium, .large]) }
                #else
                .popover(isPresented: $listing, arrowEdge: .bottom) { list.frame(width: 320, height: 420) }
                #endif
            }
        }
        .frame(height: 58)
        .background(.bar)
    }

    private var list: some View {
        DevicePickerList(picker: picker, selected: selected, select: { id in
            listing = false
            select(id)
        }, details: { id in
            listing = false
            details(id)
        })
    }

    private func device(_ choice: Muster_App_DeviceChoice) -> some View {
        chip(choice.name, id: choice.deviceID, symbol: "desktopcomputer", online: choice.online)
            .contextMenu { Button("Device details") { details(choice.deviceID) } }
    }

    private func chip(_ name: String, id: String, symbol: String, online: Bool?, compact: Bool = false) -> some View {
        Button { select(id) } label: {
            HStack(spacing: 6) {
                Image(systemName: symbol)
                if !compact { Text(name).lineLimit(1) }
                if let online { Circle().fill(online ? Color.green : Color.secondary).frame(width: 5, height: 5) }
            }
            .chatFont(.control.weight(.medium))
            .padding(.horizontal, 12).padding(.vertical, 8)
            .foregroundStyle(selected == id ? Color.white : Color.primary)
            .background(selected == id ? Color.accentColor : Color.secondary.opacity(0.1), in: Capsule())
        }.buttonStyle(.plain)
        .accessibilityLabel(name)
        .accessibilityAddTraits(selected == id ? .isSelected : [])
    }
}

/// Every device, searchable, online ones first (Rust's order).
struct DevicePickerList: View {
    let picker: Muster_App_DevicePickerView
    let selected: String
    let select: (String) -> Void
    let details: (String) -> Void
    @State private var query = ""

    private var matches: [Muster_App_DeviceChoice] {
        let q = query.trimmingCharacters(in: .whitespaces)
        guard !q.isEmpty else { return picker.devices }
        return picker.devices.filter { $0.name.localizedCaseInsensitiveContains(q) || $0.detail.localizedCaseInsensitiveContains(q) }
    }

    var body: some View {
        NavigationStack {
            List {
                if query.isEmpty {
                    row(name: String(localized: "All devices"), detail: String(localized: "Sessions from every device"), id: "*", symbol: "square.grid.2x2", online: nil)
                }
                let online = matches.filter(\.online), offline = matches.filter { !$0.online }
                if !online.isEmpty {
                    Section("Online · \(online.count)") { ForEach(online, id: \.deviceID) { device($0) } }
                }
                if !offline.isEmpty {
                    Section("Offline · \(offline.count)") { ForEach(offline, id: \.deviceID) { device($0) } }
                }
                if matches.isEmpty {
                    Text("No device matches “\(query)”").foregroundStyle(.secondary)
                }
            }
            .searchable(text: $query, prompt: "Search devices")
            .navigationTitle("Devices")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
        }
    }

    private func device(_ choice: Muster_App_DeviceChoice) -> some View {
        row(name: choice.name, detail: choice.detail, id: choice.deviceID, symbol: "desktopcomputer", online: choice.online)
            .contextMenu { Button("Device details") { details(choice.deviceID) } }
            .swipeActions { Button("Details") { details(choice.deviceID) }.tint(.gray) }
    }

    private func row(name: String, detail: String, id: String, symbol: String, online: Bool?) -> some View {
        Button { select(id) } label: {
            HStack(spacing: 10) {
                Image(systemName: symbol).frame(width: 22)
                    .foregroundStyle(online == false ? Color.secondary : Color.primary)
                VStack(alignment: .leading, spacing: 2) {
                    Text(name).lineLimit(1)
                    Text(detail).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer()
                if selected == id { Image(systemName: "checkmark").foregroundStyle(Color.accentColor) }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected == id ? .isSelected : [])
    }
}

// Rendering must not introduce native DNS/network traffic outside Shared Rust.
// Remote images remain explicit links; ordinary Markdown links open on user tap.
struct ChatImageProvider: ImageProvider {
    func makeImage(url: URL?) -> some View {
        if let url, ["https", "http"].contains(url.scheme ?? "") {
            Link(destination: url) { Label("Image", systemImage: "photo") }
        } else { Label("Image", systemImage: "photo") }
    }
}
struct ChatInlineImageProvider: InlineImageProvider {
    func image(with url: URL, label: String) async throws -> Image { Image(systemName: "photo") }
}

struct TurnFooter: View {
    let message: Muster_V1_AgentMessage
    private var usage: Muster_V1_TurnUsage { message.usage }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            Divider()
            HStack {
                if message.tsUnix > 0 {
                    Text(Date(timeIntervalSince1970: TimeInterval(message.tsUnix)), format: .dateTime.month().day().hour().minute().second())
                } else { Text("End time unavailable") }
                Spacer()
                Text(usage.model).lineLimit(1)
            }
            Text(tokens).lineLimit(1).minimumScaleFactor(0.8)
            if usage.costKnown {
                Group {
                    if usage.costSource == "recorded" {
                        Text("Recorded $\(usage.costUsd, specifier: "%.5f") USD")
                    } else {
                        Text("Estimated $\(usage.costUsd, specifier: "%.5f") USD")
                    }
                }
                .help("API-equivalent cost; not subscription billing. Pricing snapshot: \(usage.pricingDate)")
            } else { Text("Cost unavailable") }
        }
        .chatFont(.caption).monospacedDigit().foregroundStyle(.secondary)
        .fixedSize(horizontal: false, vertical: true)
        .padding(.vertical, 8)
    }

    /// Input, output and cache hit for the whole turn.
    private var tokens: String {
        let counts = String(localized: "input \(usage.inputTokens.formatted()) · Output \(usage.outputTokens.formatted())")
        if usage.tokensKnown {
            let hit = String(format: "%.1f%%", usage.cacheHitPercent)
            return usage.cacheHitKnown
                ? String(localized: "Turn \(counts) · Cache hit \(hit)")
                : String(localized: "Turn \(counts) · Cache hit unavailable")
        }
        if usage.requestCount > 0 { return String(localized: "Partial turn \(counts) · Cache hit unavailable") }
        return String(localized: "Token usage unavailable")
    }
}

struct SessionRow: View {
    let session: Muster_V1_AgentSession
    let source: String
    private var activityDescription: String {
        guard session.lastTurnUnix > 0, activity == session.lastTurnOutcome else { return activityHint }
        let date = Date(timeIntervalSince1970: TimeInterval(session.lastTurnUnix))
        return "\(activityHint) \(date.formatted(date: .abbreviated, time: .standard))"
    }

    /// Concrete originating client, projected by Shared Rust.
    var launch: String = ""
    var activity: String = ""
    var activityHint: String = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(session.title.isEmpty ? session.id : session.title)
                    .chatFont(.sidebarRow).lineLimit(1).truncationMode(.tail)
                    .help(session.title.isEmpty ? session.id : session.title)
                Spacer(minLength: 0)
                StateBadge(state: activity)
                    .labelStyle(.titleAndIcon)
                    .fixedSize(horizontal: true, vertical: false)
                    .help(activityDescription)
            }
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if !launch.isEmpty {
                    Text(launch)
                        .chatFont(.badge.weight(.medium))
                        .padding(.horizontal, 5)
                        // Drawn past the text so the row keeps its height.
                        .background(Capsule().fill(Color.secondary.opacity(0.15)).padding(.vertical, -1.5))
                        .fixedSize()
                        .accessibilityLabel("Started from \(launch)")
                        .accessibilityIdentifier("agent-launch-\(session.id)")
                }
                Text(source).lineLimit(1).layoutPriority(1)
                if !session.cwd.isEmpty {
                    Text(session.cwd).lineLimit(1).truncationMode(.middle)
                        .foregroundStyle(.tertiary).help(session.cwd)
                }
                Spacer(minLength: 0)
                if session.updatedUnix > 0 {
                    Text(relative(session.updatedUnix)).fixedSize().layoutPriority(1)
                        .accessibilityLabel("Last message \(relative(session.updatedUnix))")
                }
            }.chatFont(.caption).foregroundStyle(.secondary)
            if !session.searchSnippet.isEmpty {
                Text(session.searchSnippet).chatFont(.secondary).foregroundStyle(.secondary).lineLimit(3)
            }
        }
        .padding(.vertical, 3)
        .contentShape(Rectangle())
    }
}

struct StateBadge: View {
    let state: String
    var body: some View {
        switch state {
        case "active": Label("active", systemImage: "circle.fill").chatFont(.caption).foregroundStyle(.green)
        case "completed": Text("last turn completed").chatFont(.caption).foregroundStyle(.secondary)
        case "interrupted": Text("last turn interrupted").chatFont(.caption).foregroundStyle(.secondary)
        case "failed": Text("last turn failed").chatFont(.caption).foregroundStyle(.orange)
        case "unconfirmed": Text("unconfirmed").chatFont(.caption).foregroundStyle(.secondary)
        case "running": Label("working", systemImage: "circle.fill").chatFont(.caption).foregroundStyle(.green)
        case "waiting_approval": Label("needs you", systemImage: "hand.raised.fill").chatFont(.caption).foregroundStyle(.orange)
        case "idle": Text("idle").chatFont(.caption).foregroundStyle(.secondary)
        case "ended": Text("ended").chatFont(.caption).foregroundStyle(.secondary)
        default: Text("unknown").chatFont(.caption).foregroundStyle(.secondary)
        }
    }
}

func relative(_ unix: UInt64) -> String {
    guard unix > 0 else { return "" }
    let date = Date(timeIntervalSince1970: TimeInterval(unix))
    let formatter = RelativeDateTimeFormatter()
    formatter.unitsStyle = .abbreviated
    return formatter.localizedString(for: date, relativeTo: Date())
}

struct ChatView: View {
    #if os(iOS)
    @StateObject private var keyboardDock = KeyboardDock()
    #endif
    @State private var latestRequest = 0
    @State private var earlierRequest = 0
    @Environment(\.workspaceLayout) private var layout
    let core: MusterCore
    let terminal: Muster_App_TerminalView
    let chat: Muster_App_ChatView
    let voiceInput: Muster_V1_VoiceInputStatus
    @State private var showChatOptions = false
    /// The chat's `endProcessKey` when End process was chosen, captured as
    /// the confirmation opened (ADR 0019, ADR 0008).
    @State private var endingProcess: String?
    @State private var contentTab = "Conversation"
    @State private var atLatest = true
    @Environment(\.colorScheme) private var scheme
    @Environment(\.conversationStyle) private var style
    private var palette: ChatPalette { ChatPalette(scheme: scheme, style: style) }

    init(core: MusterCore, vm: ViewModel) {
        self.core = core
        chat = vm.chat
        terminal = vm.terminal
        voiceInput = vm.voiceInput
    }

    var body: some View {
        let core = core
        VStack(spacing: 0) {
            #if os(iOS)
            // The navigation bar keeps the title and the actions menu; the
            // compact header carries the chips and every view tab.
            SessionChromeHeader(model: chromeModel, selected: $contentTab, actions: chromeActions, compact: true)
            #else
            SessionChromeHeader(model: chromeModel, selected: $contentTab, actions: chromeActions)
            #endif
            ZStack {
                ConversationTabContent(active: contentTab == "Conversation") {
                    conversationPane(core: core)
                }

                if contentTab != "Conversation" { alternatePane(core: core) }
            }
        }
        #if os(iOS)
        .environment(\.keyboardDock, layout.flex ? keyboardDock : nil)
        #endif
        .environment(\.executeCode, { core.codeAction(.preview, id: $0) })
        .environment(\.translationAction, { action in
            var intent = action
            intent.device = chat.deviceID
            intent.session = chat.session.id
            core.send(.translationAction(intent))
        })
        .environment(\.loadWork, { core.agentLoadWork($0) })
        .environment(\.openTranscriptImage, { core.openTranscriptImage($0, preview: $1) })
        .sheet(isPresented: Binding(get: { chat.hasCodePreview }, set: { if !$0 { core.codeAction(.dismiss) } })) {
            CodeExecutionPreview(preview: chat.codePreview, cancel: { core.codeAction(.dismiss) }, run: {
                core.codeAction(.run, id: chat.codePreview.id); contentTab = "Terminal"
            })
        }
        .chatFont(style.body)
        .foregroundStyle(palette.text)
        .background(palette.canvas)
        .environment(\.openURL, OpenURLAction { url in
            if ["http", "https", "mailto"].contains(url.scheme ?? "") { return .systemAction }
            core.openFileLink(url.absoluteString)
            return .handled
        })
        #if os(iOS)
        .navigationTitle(chat.session.title.isEmpty ? String(localized: "Chat") : chat.session.title)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .onChange(of: "\(chat.deviceID):\(chat.session.id)") { _, _ in atLatest = true; contentTab = "Conversation" }
        // A message of the reader's own belongs on screen the moment Rust
        // admits it, even if they had scrolled up while the agent worked.
        .onChange(of: chat.timeline.last { $0.kind == "admitted_send" }?.id ?? "") { _, admitted in
            if !admitted.isEmpty { latestRequest += 1 }
        }
        .onChange(of: contentTab) { old, new in
            if new == "Terminal" { core.sessionTerminal(.start) }
            else if old == "Terminal" { core.sessionTerminal(.detach) }
        }
        .onDisappear { if contentTab == "Terminal" { core.sessionTerminal(.detach) } }
        .sheet(isPresented: $showChatOptions) {
            ChatOptionsSheet(core: core, chat: chat) { showChatOptions = false }
        }
        .endProcessConfirmation(key: $endingProcess, offered: chat.endProcessKey) { core.agentEndProcess($0) }
        #if os(iOS)
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Menu {
                    Text([chat.providerLabel, chat.session.deviceName].filter { !$0.isEmpty }.joined(separator: " · "))
                    ChatTranslationToggle(core: core, chat: chat)
                    subagentMenu
                    if chat.canBrowseFiles {
                        Button { core.openFiles() } label: { Label("Files", systemImage: "folder") }
                        Button { core.openGit() } label: { Label("Git", systemImage: "arrow.triangle.branch") }
                    }
                    if chat.canInterrupt {
                        Button { core.agentInterrupt() } label: { Label("Stop", systemImage: "stop.circle") }
                    }
                    if !chat.endProcessKey.isEmpty {
                        Button("End Process", systemImage: "power", role: .destructive) { endingProcess = chat.endProcessKey }
                    }
                    ConversationRawTextToggle()
                    Button { core.reportOpen(device: chat.session.deviceID, sessions: [chat.session.id]) } label: {
                        Label("Report a problem…", systemImage: "exclamationmark.bubble")
                    }
                } label: { Image(systemName: "ellipsis").accessibilityLabel("Conversation actions") }
            }
        }
        #endif
    }

    private var chromeModel: SessionChromeModel {
        var value = SessionChromeModel()
        value.title = chat.session.title.isEmpty ? chat.session.id : chat.session.title
        value.parentTitle = chat.session.parentSessionID.isEmpty ? "" : (chat.session.parentTitle.isEmpty ? String(localized: "Parent session") : chat.session.parentTitle)
        value.providerLabel = chat.providerLabel
        value.deviceName = chat.session.deviceName
        value.state = chat.session.state
        value.cwd = chat.session.cwd
        value.subagentCount = chat.session.subagents.count
        value.subsessionCount = chat.session.subsessions.count
        value.canInterrupt = chat.canInterrupt
        value.canChooseModel = chat.canChooseModel
        value.canBrowseFiles = chat.canBrowseFiles
        value.canCreateSideChat = chat.canCreateSideChat
        value.canEndSideChat = chat.canEndSideChat
        value.canEndProcess = !chat.endProcessKey.isEmpty
        value.terminalAvailable = chat.terminal.available
        return value
    }

    private var chromeActions: SessionChromeActions {
        SessionChromeActions(
            openParent: { core.openAgent(chat.session.parentSessionID, device: chat.deviceID) },
            stop: { core.agentInterrupt() },
            modelOptions: { showChatOptions = true },
            files: { core.openFiles() },
            git: { core.openGit() },
            sideChat: { core.sideChat(end: $0) },
            endProcess: { endingProcess = chat.endProcessKey }
        )
    }

    @ViewBuilder
    private func conversationPane(core: MusterCore) -> some View {
        VStack(spacing: 0) {
            Group {
            RecycledConversation(chat: chat,
                header: AnyView(conversationHeader(core: core)),
                interactions: AnyView(VStack(alignment: .leading, spacing: 14) { interactionCards(core: core) }),
                showsInteractions: !layout.flex,
                blockContent: { block in
                    if !block.message.questions.isEmpty {
                        return AnyView(transcriptQuestion(block.message, core: core))
                    }
                    return AnyView(ConversationBlock(block: block) { message, path in
                        core.openChange(summary: message, path: path)
                    })
                }, jumpToLatest: latestRequest, holdPosition: earlierRequest, atLatest: $atLatest,
                loadEarlier: { earlierRequest += 1; core.agentLoadEarlier() })
                #if os(macOS)
                .background(ConversationKeys(target: .transcript))
                #endif
                .overlay(alignment: .bottom) {
                    if !atLatest || chat.hasNewer_p {
                        Button { core.agentLoadEarlier(latest: true); latestRequest += 1 } label: {
                            Image(systemName: "arrow.down").font(.system(size: 19, weight: .medium))
                                .frame(width: 38, height: 38)
                                .background(.regularMaterial, in: Circle())
                                .overlay(Circle().stroke(palette.border, lineWidth: 0.5))
                        }
                        .buttonStyle(.plain).accessibilityLabel("Jump to latest")
                        .padding(.bottom, 8)
                    }
                }
            }
            .id("\(chat.deviceID):\(chat.session.id)")
            .frame(maxHeight: layout.flex ? layout.readingHeight : .infinity)
            if layout.flex { Color.clear.frame(height: layout.hingeHeight) }
            // Keep the composer at the same structural identity when the
            // keyboard changes available height. Reparenting it loses focus.
            lowerPane(core: core).fixedSize(horizontal: false, vertical: true)
            if layout.flex {
                ScrollView {
                    interactionCards(core: core)
                        .frame(maxWidth: style.columnWidth)
                        .padding(.horizontal, ChatStyle.inset)
                }
                .frame(maxHeight: chat.interactions.isEmpty ? 0 : 100)
                #if os(iOS)
                MusterKeyboard(target: keyboardDock.target.target(), compact: true, allowsHiding: false)
                    .frame(height: KeyboardMetrics.height(wide: true, compact: true, raw: false))
                    .disabled(chat.sending)
                    .accessibilityIdentifier("persistent-mac-keyboard")
                #endif
            }
        }
    }

    private func alternatePane(core: MusterCore) -> some View {
        VStack(spacing: 0) {
            if contentTab == "Terminal" {
                CodeRunHistory(runs: chat.codeRuns, error: chat.codeError) { core.codeAction(.return, id: $0) }
                SessionTerminalPane(core: core, workspace: chat.terminal, terminal: terminal)
            } else if contentTab == "Tracing" {
                SessionTraceScreen(chat: chat, loadEarlier: { core.agentLoadEarlier() })
            } else {
                RelatedSessionView(core: core, device: chat.deviceID,
                    sessions: contentTab == "Subagents" ? chat.session.subagents : chat.session.subsessions,
                    groups: contentTab == "Subagents" ? chat.subagentGroups : [],
                    title: contentTab)
            }
        }
    }

    @ViewBuilder
    private func conversationHeader(core: MusterCore) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            if chat.loading && chat.messageCount == 0 { ProgressView("Loading conversation…") }
            if !chat.loadError.isEmpty {
                Label(chat.loadError, systemImage: "wifi.exclamationmark").chatFont(.secondary).foregroundStyle(.secondary)
            }
            if !chat.loading && chat.messageCount == 0 && chat.loadError.isEmpty {
                Text(chat.session.transcriptNotice.isEmpty ? String(localized: "No messages yet") : chat.session.transcriptNotice)
                    .foregroundStyle(.secondary)
            }
            if chat.hasNewer_p {
                Button("Load newer") { core.agentLoadEarlier(newer: true) }.disabled(chat.loading)
                    .frame(maxWidth: .infinity)
            }
            if chat.hasEarlier_p {
                Button("Load earlier") {
                    earlierRequest += 1
                    core.agentLoadEarlier()
                }.frame(maxWidth: .infinity)
                    .disabled(chat.loading)
            }
        }
    }

    @ViewBuilder
    private var subagentMenu: some View {
        Menu {
            if chat.session.subagents.isEmpty {
                Text("No subagents")
            }
            ForEach(SubagentSection.of(chat.subagentGroups, in: chat.session.subagents)) { section in
                Section(section.title) {
                    ForEach(section.sessions, id: \.id) { child in
                        Button(child.title.isEmpty ? child.id : child.title) { core.openAgent(child.id, device: chat.deviceID) }
                    }
                }
            }
            if !chat.session.subsessions.isEmpty {
                Section("Sessions") {
                    ForEach(chat.session.subsessions, id: \.id) { child in
                        Button(child.title.isEmpty ? child.id : child.title) { core.openAgent(child.id, device: chat.deviceID) }
                    }
                }
            }
        } label: {
            Label("Subagents (\(chat.session.subagents.count))", systemImage: "person.2")
        }
        .accessibilityIdentifier("subagent-menu")
    }

    @ViewBuilder
    private func transcriptQuestion(_ message: Muster_V1_AgentMessage, core: MusterCore) -> some View {
        let id = "question-" + message.toolCallID
        if !layout.flex, let interaction = chat.interactions.first(where: { $0.id == "question:" + message.toolCallID }) {
            InteractionCard(interaction: interaction, inlineQuestion: true,
                            submitting: !chat.respondingInteraction.isEmpty,
                            error: chat.responseError, outcomeUnknown: chat.responseUnknown) { option, answers in
                core.agentRespond(interaction: interaction.id, option: option, answers: answers)
            }.id(id)
        } else {
            VStack(alignment: .leading, spacing: 9) {
                Label("Question", systemImage: "bubble.left.and.text.bubble.right").chatFont(.body.weight(.semibold))
                ForEach(message.questions, id: \.id) { question in
                    Text(question.prompt).textSelection(.enabled)
                    ForEach(question.options, id: \.id) { option in
                        Label(option.label, systemImage: "circle").foregroundStyle(.secondary)
                    }
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    /// The provider's questions and approvals: under the transcript, or in the lower pane of a stacked workspace.
    @ViewBuilder
    private func interactionCards(core: MusterCore) -> some View {
        let inline = layout.flex ? Set<String>() : Set(chat.timeline.compactMap { block in
            block.message.questions.isEmpty ? nil : "question:" + block.message.toolCallID
        })
        ForEach(chat.interactions.filter { !inline.contains($0.id) }, id: \.id) { interaction in
            InteractionCard(interaction: interaction,
                            compactWrapUp: chat.compactWrapUpIds.contains(interaction.id),
                            submitting: !chat.respondingInteraction.isEmpty,
                            error: chat.responseError, outcomeUnknown: chat.responseUnknown) { option, answers in
                core.agentRespond(interaction: interaction.id, option: option, answers: answers)
            }
            .id("interaction-\(interaction.id)")
        }
    }

    /// The Locked Use status, the queue and the composer.
    @ViewBuilder
    private func lowerPane(core: MusterCore) -> some View {
        if !chat.lockedUseStatus.isEmpty {
            HStack {
                ProgressView().controlSize(.small)
                Text(chat.lockedUseStatus).chatFont(.caption)
                Spacer()
                if chat.canCancelLockedUse { Button("Cancel") { core.cancelLockedUse() } }
            }.padding(8)
        }
        if !chat.queue.messages.isEmpty || !chat.queue.error.isEmpty {
            QueuedMessages(messages: chat.queue.messages,
                           submitting: chat.queue.submitting,
                           error: chat.queue.error, outcomeUnknown: chat.queue.outcomeUnknown) { id, option in
                core.agentRespond(interaction: id, option: option)
            }
            .frame(maxWidth: style.columnWidth)
            .padding(.horizontal, ChatStyle.inset)
        }
        // A desktop chat keeps its draft when the core moves it to
        // another Mac (every Mac shows the same conversation).
        if !chat.composerDisabledReason.isEmpty {
            #if os(macOS)
            ChatTranslationToggle(core: core, chat: chat)
                .padding(.horizontal, composerInset)
            #endif
            Label(chat.composerDisabledReason, systemImage: "eye").chatFont(.caption).foregroundStyle(.secondary).padding(12)
        } else {
            ChatComposer(core: core, chat: chat, voiceInput: voiceInput)
                .id(chat.session.mode == "chat" ? chat.session.id : "\(chat.deviceID):\(chat.session.id)")
                .frame(maxWidth: style.columnWidth)
                .padding(.horizontal, composerInset)
                .padding(.bottom, 8)
                .padding(.top, 8)
        }
    }

    private var composerInset: CGFloat {
        #if os(iOS)
        12
        #else
        ChatStyle.inset
        #endif
    }
}

// A timeline item owns one complete measured row, including summary footers.
// This prevents ForEach from flattening a summary into independently sized rows.
struct ConversationBlock: View {
    let block: Muster_App_ChatBlock
    var openChange: (String, String) -> Void = { _, _ in }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            switch block.kind {
            case "working": WorkingGroup(block: block)
            case "activity": ActivityGroup(block: block)
            case "reasoning": ReasoningRow(block: block)
            case "diff":
                ForEach(block.diffs, id: \.id) { SessionDiffCard(file: $0) }
            case "notice": SessionNotice(block: block)
            case "admitted_send": AdmittedSendRow(block: block)
            case "compact_context": CompactContext(message: block.message)
            case "provider_card":
                VStack(alignment: .leading, spacing: 8) {
                    Text(block.title).chatFont(.caption).foregroundStyle(.secondary)
                    MessageBubble(message: block.message, parts: block.parts)
                }
                .padding(12)
                .background(.quaternary.opacity(0.3), in: RoundedRectangle(cornerRadius: 12))
            case "summary":
                TurnChanges(message: block.message) { path in openChange(block.message.id, path) }
                if !block.changesOnly { TurnFooter(message: block.message) }
            default: TranslatedMessage(block: block)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .fixedSize(horizontal: false, vertical: true)
        .environment(\.transcriptDisclosurePath, [block.id])
    }
}

/// A message this app sent that the conversation does not account for yet.
/// Rust decides the state and its wording; this row only shows both, so a
/// message inserted while the agent works is never invisible.
struct AdmittedSendRow: View, Equatable {
    static func == (lhs: Self, rhs: Self) -> Bool { lhs.block == rhs.block }
    let block: Muster_App_ChatBlock
    @Environment(\.colorScheme) private var scheme
    @Environment(\.conversationStyle) private var style
    private var palette: ChatPalette { ChatPalette(scheme: scheme, style: style) }
    private var failed: Bool { block.tone == "failed" }
    private var attention: Bool { failed || block.tone == "attention" }

    var body: some View {
        VStack(alignment: .trailing, spacing: 4) {
            MessageBubble(message: block.message).opacity(failed ? 0.65 : 0.85)
            Label(block.title, systemImage: failed ? "exclamationmark.circle"
                : attention ? "clock.badge.questionmark" : "arrow.up.circle")
                .chatFont(.caption)
                .foregroundStyle(attention ? AnyShapeStyle(.orange) : AnyShapeStyle(palette.secondary))
                .padding(.trailing, 4)
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
        .accessibilityElement(children: .combine)
    }
}

private struct OpenTranscriptImageKey: EnvironmentKey {
    static let defaultValue: (Muster_V1_TranscriptImage, Data) -> Void = { _, _ in }
}

extension EnvironmentValues {
    var openTranscriptImage: (Muster_V1_TranscriptImage, Data) -> Void {
        get { self[OpenTranscriptImageKey.self] }
        set { self[OpenTranscriptImageKey.self] = newValue }
    }
}

private struct LoadWorkKey: EnvironmentKey { static let defaultValue: (String) -> Void = { _ in } }
extension EnvironmentValues {
    /// Asks Rust for a collapsed turn's steps by Worked block ID (ADR 0010).
    var loadWork: (String) -> Void {
        get { self[LoadWorkKey.self] }
        set { self[LoadWorkKey.self] = newValue }
    }
}

struct WorkingGroup: View {
    let block: Muster_App_ChatBlock
    @Environment(\.transcriptDisclosures) private var store
    @Environment(\.conversationStyle) private var style
    // Not private: a plain private stored property makes the synthesized
    // memberwise initializer private and unusable from other types.
    var disclosure = TranscriptDisclosure()
    private var expansion: Binding<Bool> {
        disclosure.binding(block.completed ? "worked" : "working", id: block.id, defaultValue: block.defaultExpanded)
    }
    private var expanded: Bool { expansion.wrappedValue }

    var body: some View {
        Group {
            if block.children.isEmpty && block.details.isEmpty {
                // A bare marker: nothing to disclose (ADR 0010).
                Group {
                    if style == .deepseek {
                        DeepSeekRowTitle(title: block.title, progress: turnProgress, expanded: false,
                                         running: !block.completed, disclosure: false)
                    } else {
                        Label {
                            HStack(spacing: 0) { Text(block.title).lineLimit(1); progressLabel }
                        } icon: { Image(systemName: "circle.dotted") }
                        .foregroundStyle(.secondary)
                    }
                }
                .accessibilityElement(children: .combine)
                .accessibilityLabel(TurnProgress.title(block, now: Date()))
            } else if style == .deepseek {
                deepseekGroup
            } else {
                workGroup
            }
        }
        .chatFont(.toolRow)
        .fixedSize(horizontal: false, vertical: true)
    }

    /// DSH's turn process: a quiet title with its chevron, the rows 6pt apart.
    private var deepseekGroup: some View {
        VStack(alignment: .leading, spacing: DeepSeekChat.titleGap) {
            Button { expansion.wrappedValue.toggle() } label: {
                DeepSeekRowTitle(title: block.title, progress: turnProgress, expanded: expanded, running: !block.completed)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(TurnProgress.title(block, now: Date()))
            .accessibilityValue(expanded ? "Expanded" : "Collapsed")
            if expanded {
                VStack(alignment: .leading, spacing: DeepSeekChat.rowGap) { rows }
            } else { preview }
        }
        .chatFont(.toolRow)
        .fixedSize(horizontal: false, vertical: true)
    }

    private var workGroup: some View {
        VStack(alignment: .leading, spacing: 12) {
            Button { expansion.wrappedValue.toggle() } label: {
                HStack(spacing: 8) {
                    Image(systemName: block.completed ? "checkmark.circle" : "circle.dotted")
                    Text(block.title).lineLimit(1)
                    progressLabel
                    Spacer(minLength: 0)
                    Image(systemName: expanded ? "chevron.down" : "chevron.right").chatFont(.caption)
                }.contentShape(Rectangle())
            }
            .buttonStyle(.plain).foregroundStyle(.secondary)
            .accessibilityLabel(TurnProgress.title(block, now: Date()))
            .accessibilityValue(expanded ? "Expanded" : "Collapsed")
            if expanded {
                VStack(alignment: .leading, spacing: 12) { rows }
            } else { preview }
        }
        .chatFont(.toolRow)
        .fixedSize(horizontal: false, vertical: true)
    }

    // The same disclosure opens the full group from any compact step.
    @ViewBuilder private var preview: some View {
        ForEach(block.stepPreview, id: \.id) { step in
            Button { expansion.wrappedValue = true } label: {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    switch step.status {
                    case "failed", "interrupted":
                        Image(systemName: "exclamationmark.circle").foregroundStyle(.orange)
                    case "completed":
                        Image(systemName: "checkmark.circle").foregroundStyle(.green)
                    case "running":
                        Image(systemName: "circle.dotted").foregroundStyle(Color.accentColor)
                    default:
                        Image(systemName: "circle").foregroundStyle(.secondary)
                    }
                    Text(verbatim: step.title).lineLimit(2).multilineTextAlignment(.leading)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
    }

    private var turnProgress: Muster_App_ChatTurnProgress? { block.hasProgress ? block.progress : nil }
    @ViewBuilder private var progressLabel: some View {
        if let turnProgress { TurnProgressLabel(progress: turnProgress) }
    }

    @ViewBuilder private var rows: some View {
        if store?.recyclesSteps(block.children.count) != true {
            ForEach(block.children, id: \.id) { WorkStep(child: $0) }
        }
        WorkDetails(block: block)
    }
}

struct WorkStep: View {
    let child: Muster_App_ChatBlock
    @Environment(\.transcriptDisclosurePath) private var path
    var disclosure = TranscriptDisclosure()

    var body: some View {
        let group = child.stepGroup
        if group.id.isEmpty {
            content
        } else {
            let open = disclosure.binding("merge", id: group.id, defaultValue: group.expanded)
            if !group.title.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    Button { open.wrappedValue.toggle() } label: {
                        HStack(spacing: 8) {
                            Label(group.title, systemImage: "square.stack.3d.up")
                            Spacer(minLength: 0)
                            Image(systemName: open.wrappedValue ? "chevron.down" : "chevron.right")
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain).chatFont(.toolRow).foregroundStyle(.secondary)
                    .accessibilityValue(open.wrappedValue ? "Expanded" : "Collapsed")
                    if open.wrappedValue { content.padding(.leading, 12) }
                }
            } else if open.wrappedValue {
                content.padding(.leading, 12)
            }
        }
    }

    @ViewBuilder private var content: some View {
        if child.kind == "activity" && child.hasStepGroup {
            ForEach(child.activityRows, id: \.id) { row in
                ToolActivityRow(row: row).environment(\.transcriptDisclosurePath, path + [child.id])
            }
        }
        else if child.kind == "activity" { ActivityGroup(block: child) }
        else if child.kind == "reasoning" { ReasoningRow(block: child) }
        else if child.kind == "notice" { Text(child.title).chatFont(.caption).foregroundStyle(.secondary) }
        else { TranslatedMessage(block: child) }
    }
}

/// An expanded Worked group whose steps are not loaded yet. Rust decides the
/// state; this asks for the steps when shown and offers a retry.
struct WorkDetails: View {
    let block: Muster_App_ChatBlock
    @Environment(\.loadWork) private var load

    var body: some View {
        switch block.details {
        case "unloaded", "loading":
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Loading steps…")
            }
            .chatFont(.caption).foregroundStyle(.secondary)
            .onAppear { if block.details == "unloaded" { load(block.id) } }
        case "failed":
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(block.detailsError).lineLimit(3)
                Button("Retry") { load(block.id) }
            }
            .chatFont(.caption).foregroundStyle(.secondary)
        default:
            EmptyView()
        }
    }
}

struct ActivityGroup: View, Equatable {
    static func == (lhs: Self, rhs: Self) -> Bool { lhs.block == rhs.block }
    let block: Muster_App_ChatBlock
    var expanded: Bool? = nil
    @Environment(\.transcriptDisclosurePath) private var disclosurePath
    @Environment(\.conversationStyle) private var style

    var disclosure = TranscriptDisclosure()
    private var expansion: Binding<Bool> { disclosure.binding("activity", id: block.id, defaultValue: expanded ?? block.defaultExpanded) }

    var body: some View {
        if block.presentation == .direct {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(block.activityRows, id: \.id) { row in
                    ToolActivityRow(row: row, direct: true)
                }
            }
        } else if style == .deepseek { deepseekBody } else { standardBody }
    }

    private var deepseekBody: some View {
        VStack(alignment: .leading, spacing: DeepSeekChat.rowGap) {
            Button { withAnimation(.easeInOut(duration: 0.18)) { expansion.wrappedValue.toggle() } } label: {
                DeepSeekRowTitle(systemImage: "terminal", title: block.title.isEmpty ? String(localized: "Tool activity") : block.title,
                                 expanded: expansion.wrappedValue)
            }
            .buttonStyle(.plain)
            .accessibilityValue(expansion.wrappedValue ? "Expanded" : "Collapsed")
            if expansion.wrappedValue {
                VStack(alignment: .leading, spacing: DeepSeekChat.rowGap) {
                    ForEach(block.activityRows, id: \.id) { ToolActivityRow(row: $0).environment(\.transcriptDisclosurePath, disclosurePath + [block.id]) }
                }
                .padding(.leading, DeepSeekChat.bodyIndent)
            }
        }
        .chatFont(.toolRow)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var standardBody: some View {
        VStack(alignment: .leading, spacing: 8) {
            Button { withAnimation(.easeInOut(duration: 0.18)) { expansion.wrappedValue.toggle() } } label: {
                HStack(spacing: 8) {
                    Image(systemName: "terminal").frame(width: 20)
                    Text(block.title.isEmpty ? String(localized: "Tool activity") : block.title).lineLimit(2)
                    Spacer(minLength: 0)
                    Image(systemName: expansion.wrappedValue ? "chevron.down" : "chevron.right").chatFont(.caption)
                }.contentShape(Rectangle()).padding(.vertical, 4)
            }
            .buttonStyle(.plain).foregroundStyle(.secondary)
            .accessibilityValue(expansion.wrappedValue ? "Expanded" : "Collapsed")
            if expansion.wrappedValue {
                ForEach(block.activityRows, id: \.id) { ToolActivityRow(row: $0).environment(\.transcriptDisclosurePath, disclosurePath + [block.id]) }
            }
        }
        .chatFont(.toolRow)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct ToolActivityRow: View {
    let row: Muster_App_ChatActivityRow
    var direct = false
    var expanded = false
    @Environment(\.colorScheme) private var scheme
    @Environment(\.conversationStyle) private var style
    private var palette: ChatPalette { ChatPalette(scheme: scheme, style: style) }
    private var symbol: String {
        switch row.category {
        case "read": "book"
        case "search": "magnifyingglass"
        default: "terminal"
        }
    }

    var disclosure = TranscriptDisclosure()
    private var expansion: Binding<Bool> { disclosure.binding("tool", id: row.id, defaultValue: expanded) }

    var body: some View {
        if direct {
            VStack(alignment: .leading, spacing: 5) {
                HStack {
                    Label(row.title, systemImage: symbol)
                    ToolStatus(status: row.status)
                }
                .foregroundStyle(.secondary).chatFont(.toolRow)
                if !row.detail.isEmpty && row.detail != row.title {
                    DeepSeekBoundedText(text: row.detail, maxHeight: 280)
                }
                if !row.output.isEmpty {
                    DeepSeekBoundedText(text: row.output, maxHeight: 280)
                }
            }
        } else if style == .deepseek { deepseekBody } else { standardBody }
    }

    private var deepseekBody: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button { withAnimation(.easeInOut(duration: 0.18)) { expansion.wrappedValue.toggle() } } label: {
                DeepSeekRowTitle(systemImage: symbol, title: row.title, status: row.status,
                                 expanded: expansion.wrappedValue)
            }
            .buttonStyle(.plain)
            .accessibilityValue(expansion.wrappedValue ? "Expanded" : "Collapsed")
            if expansion.wrappedValue {
                DeepSeekRowBody {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(row.category == "shell" ? String(localized: "Shell") : row.toolName)
                            .chatFont(.caption)
                        DeepSeekBoundedText(text: row.detail, maxHeight: DeepSeekChat.bodyMaxHeight / 2)
                        if !row.output.isEmpty {
                            Divider().opacity(0.6)
                            Text("Output").chatFont(.caption)
                            DeepSeekBoundedText(text: row.output, maxHeight: DeepSeekChat.bodyMaxHeight)
                        }
                    }
                }
            }
        }
        .chatFont(.toolRow)
    }

    private var standardBody: some View {
        VStack(alignment: .leading, spacing: 8) {
            Button { withAnimation(.easeInOut(duration: 0.18)) { expansion.wrappedValue.toggle() } } label: {
                HStack(spacing: 8) {
                    Image(systemName: symbol).frame(width: 20)
                    Text(row.title).lineLimit(2).truncationMode(.tail)
                    ToolStatus(status: row.status)
                    Spacer(minLength: 0)
                    Image(systemName: expansion.wrappedValue ? "chevron.down" : "chevron.right").chatFont(.caption)
                }.contentShape(Rectangle()).padding(.vertical, 3)
            }
            .buttonStyle(.plain).foregroundStyle(.secondary)
            .accessibilityValue(expansion.wrappedValue ? "Expanded" : "Collapsed")
            if expansion.wrappedValue {
                VStack(alignment: .leading, spacing: 12) {
                    Text(row.category == "shell" ? String(localized: "Shell") : row.toolName)
                        .foregroundStyle(.secondary)
                    ScrollView(.vertical) {
                        Text(row.detail).chatFont(.code)
                            .textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                    }.frame(maxHeight: 280)
                    if !row.output.isEmpty {
                        Text("Output").foregroundStyle(.secondary)
                        ScrollView(.vertical) {
                            Text(row.output).chatFont(.code)
                                .textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                        }.frame(maxHeight: 280)
                    }
                    Text(row.isResult ? "Output received" : "Arguments")
                        .chatFont(.caption).foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .trailing)
                }
                .padding(16).background(palette.code, in: RoundedRectangle(cornerRadius: 16))
                .overlay(RoundedRectangle(cornerRadius: 16).stroke(palette.border.opacity(0.5)))
            }
        }
        .chatFont(.toolRow)
    }
}

struct TurnChanges: View {
    let message: Muster_V1_AgentMessage
    var open: (String) -> Void = { _ in }
    var expanded = false

    var disclosure = TranscriptDisclosure()
    private var expansion: Binding<Bool> { disclosure.binding("changes", id: message.id, defaultValue: expanded) }

    var body: some View {
        if !message.usage.changes.isEmpty || message.usage.changesIncomplete {
            DisclosureGroup(isExpanded: expansion) {
                VStack(spacing: 0) {
                    if message.usage.changesIncomplete {
                        Text("Some recorded changes could not be displayed").chatFont(.caption).foregroundStyle(.secondary)
                    }
                    ForEach(message.usage.changes, id: \.path) { change in
                        Button { open(change.path) } label: {
                            HStack(spacing: 8) {
                                Image(systemName: change.kind == "delete" ? "doc.badge.minus" : "doc.text")
                                    .foregroundStyle(.secondary)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(change.openPath.isEmpty ? change.path : change.openPath).lineLimit(2).truncationMode(.middle)
                                    if !change.previousPath.isEmpty {
                                        Text("From \(change.previousPath)").chatFont(.caption).foregroundStyle(.secondary)
                                    }
                                }
                                Spacer(minLength: 4)
                                if change.countsKnown {
                                    Text("+\(change.additions)").foregroundStyle(.green)
                                    Text("−\(change.deletions)").foregroundStyle(.red)
                                } else {
                                    Text(change.kind.capitalized).foregroundStyle(.secondary)
                                }
                                Image(systemName: "chevron.right").chatFont(.micro).foregroundStyle(.tertiary)
                            }
                            .chatFont(.code)
                            .help("Recorded additions and removals across successful edits")
                            .padding(.vertical, 10).contentShape(Rectangle())
                        }.buttonStyle(.plain)
                        Divider()
                    }
                }.padding(.top, 4)
            } label: {
                Label("\(message.usage.changes.count) changed files", systemImage: "doc.on.doc")
                    .chatFont(.secondary.weight(.medium))
            }
            .padding(12)
            .background(Color.secondary.opacity(0.06), in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(Color.secondary.opacity(0.15)))
            .padding(.top, 10)
        }
    }
}

struct CompactContext: View, Equatable {
    static func == (lhs: Self, rhs: Self) -> Bool { lhs.message == rhs.message }
    let message: Muster_V1_AgentMessage
    var expanded = false

    var disclosure = TranscriptDisclosure()
    private var expansion: Binding<Bool> { disclosure.binding("context", id: message.id, defaultValue: expanded) }

    var body: some View {
        DisclosureGroup(isExpanded: expansion) {
            ChatMarkdown(text: message.text)
                .padding(.top, 8)
        } label: {
            Label("Compact context", systemImage: "text.alignleft")
                .chatFont(.secondary).foregroundStyle(.secondary)
        }
        .tint(.secondary)
        .padding(.vertical, 6)
    }
}

struct MessageBubble: View, Equatable {
    static func == (lhs: Self, rhs: Self) -> Bool { lhs.message == rhs.message && lhs.parts == rhs.parts }
    let message: Muster_V1_AgentMessage
    var parts: [Muster_App_MessagePart] = []
    @Environment(\.colorScheme) private var scheme
    @Environment(\.conversationStyle) private var style
    @Environment(\.conversationRendering) private var rendering
    private var palette: ChatPalette { ChatPalette(scheme: scheme, style: style) }
    private var isUser: Bool { message.role == "user" }

    var body: some View {
        HStack(alignment: .top) {
            if isUser { Spacer(minLength: style == .deepseek ? 56 : 76) }
            VStack(alignment: .leading, spacing: 4) {
                ForEach(message.previewJpegs.indices, id: \.self) { index in
                    if let image = rasterThumbnail(message.previewJpegs[index], size: 480) {
                        TranscriptImage(image: image, data: message.previewJpegs[index], reference: .with {
                            $0.messageID = message.id
                            $0.index = UInt32(index)
                            if message.imageSha256.indices.contains(index) { $0.sha256 = message.imageSha256[index] }
                        })
                    }
                }
                if (!isUser && rendering == .rendered && !parts.isEmpty) || MessagePartDisplay.usesParts(parts, rendering: rendering) {
                    ConversationText(text: message.text, parts: parts, isUser: isUser)
                } else if isUser {
                    Text(message.text).chatFont(style.body)
                        .foregroundStyle(palette.userText)
                        .textSelection(.enabled)
                } else {
                    ChatMarkdown(text: message.text)
                }
            }
            .padding(.horizontal, isUser ? 16 : 0)
            .padding(.vertical, isUser ? 10 : 0)
            .background(isUser ? palette.userSurface : Color.clear, in: RoundedRectangle(cornerRadius: style.messageRadius))
            // DSH caps the user's bubble at about 70% of its chat column.
            .frame(maxWidth: isUser && style == .deepseek ? DeepSeekChat.userMaxWidth : nil, alignment: .trailing)
            if !isUser { Spacer(minLength: 0) }
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.vertical, 8)
    }
}

/// One of Rust's subagent groups (`ChatView.subagentGroups`) with its rows.
struct SubagentSection: Identifiable {
    let id: String
    let title: String
    let sessions: [Muster_V1_AgentSession]

    /// The groups in Rust's order, each with the rows it names; a row it
    /// names that `sessions` no longer has is skipped.
    static func of(_ groups: [Muster_App_SubagentGroup], in sessions: [Muster_V1_AgentSession]) -> [SubagentSection] {
        let byID = Dictionary(sessions.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return groups.compactMap { group in
            let rows = group.sessionIds.compactMap { byID[$0] }
            return rows.isEmpty ? nil : SubagentSection(id: group.key, title: group.title, sessions: rows)
        }
    }
}

struct RelatedSessionView: View {
    let core: MusterCore
    let device: String
    let sessions: [Muster_V1_AgentSession]
    /// Rust's groups of `sessions` (the Subagents tab); without any the
    /// rows are listed as they come.
    var groups: [Muster_App_SubagentGroup] = []
    let title: String
    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 12) {
                if sessions.isEmpty { Text(title == "Subagents" ? String(localized: "No subagents") : String(localized: "No sessions")).foregroundStyle(.secondary).padding() }
                if groups.isEmpty {
                    ForEach(sessions, id: \.id) { row($0) }
                } else {
                    ForEach(SubagentSection.of(groups, in: sessions)) { section in
                        Text(section.title)
                            .chatFont(.secondary.weight(.semibold)).foregroundStyle(.secondary)
                            .padding(.horizontal, 12).padding(.top, 8)
                            .accessibilityAddTraits(.isHeader)
                            .accessibilityIdentifier("subagent-group-\(section.id)")
                        ForEach(section.sessions, id: \.id) { row($0) }
                    }
                }
            }.padding(12).frame(maxWidth: 1000).frame(maxWidth: .infinity)
        }.accessibilityIdentifier("related-sessions")
    }

    @ViewBuilder
    private func row(_ session: Muster_V1_AgentSession) -> some View {
        Button { core.openAgent(session.id, device: device) } label: {
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text(session.title.isEmpty ? session.id : session.title).multilineTextAlignment(.leading)
                    Spacer()
                    StateBadge(state: session.state)
                    Image(systemName: "chevron.right")
                }
                Text(session.relationship == "sidechat" ? "Side chat" : (session.relationship == "fork" ? "Fork" : (session.readOnly ? "Subagent · read only" : "Sub-session")))
                    .chatFont(.caption).foregroundStyle(.secondary)
            }.padding(12).frame(maxWidth: .infinity, alignment: .leading)
        }.buttonStyle(.plain)
        Divider()
    }
}


private struct SessionTerminalPane: View {
    let core: MusterCore
    let workspace: Muster_App_SessionTerminalView
    @State private var desktopAttach = false
    let terminal: Muster_App_TerminalView
    #if os(iOS)
    @ObservedObject private var keyboardPrefs = KeyboardPrefs.shared
    #endif
    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 4) {
                    Label(workspace.attached ? "Connected" : "Workspace terminal", systemImage: "terminal")
                        .chatFont(.secondary.weight(.semibold))
                    Text(workspace.cwd).chatFont(.caption.monospaced).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                }
                Spacer(minLength: 0)
                if workspace.busy { ProgressView().controlSize(.small) }
                else if !workspace.attached { Button("Connect") { core.sessionTerminal(.start) }.buttonStyle(.bordered).disabled(!workspace.available) }
                Menu {
                    if !terminal.desktopAttachCommand.isEmpty && !terminal.ended {
                        ForEach(terminal.nativeSources, id: \.source) { source in
                            Button("Open in \(source.label)") {
                                core.terminalCreate(source: source.source, attachManaged: true)
                            }
                        }
                        Button("Copy desktop connection command…") { desktopAttach = true }
                        Divider()
                    }
                    Button("Disconnect") { core.sessionTerminal(.detach) }.disabled(!workspace.attached)
                    Button("Restart terminal") { core.sessionTerminal(.restart) }.disabled(!workspace.canRestart)
                    Button("End terminal", role: .destructive) { core.sessionTerminal(.end) }.disabled(!workspace.canEnd)
                } label: { Image(systemName: "ellipsis.circle").frame(width: 36, height: 36) }
            }.padding(.horizontal, 16).padding(.vertical, 10)
            if !workspace.error.isEmpty { Text(workspace.error).chatFont(.caption).foregroundStyle(.red).padding(8) }
            if workspace.attached || terminal.ended {
                TerminalGridView(terminal: terminal, core: core).id(terminal.session)
                #if os(iOS)
                KeyBar(core: core, canPaste: terminal.canPaste, showsKeys: keyboardPrefs.terminalSystemKeyboard)
                #endif
                Text(terminal.status).chatFont(.caption).padding(4)
            } else { Spacer(); Text(workspace.busy ? "Starting terminal…" : "Not connected").foregroundStyle(.secondary); Spacer() }
        }.accessibilityIdentifier("session-terminal")
        .sheet(isPresented: $desktopAttach) { DesktopTerminalAttachSheet(terminal: terminal) }
    }
}

#endif
