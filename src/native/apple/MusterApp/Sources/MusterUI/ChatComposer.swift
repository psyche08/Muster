#if canImport(SwiftUI)
import ImageIO
import MusterCore
import SwiftUI
import UniformTypeIdentifiers
#if os(iOS)
import PhotosUI
import UIKit
#else
import AppKit
#endif

private struct ComposerAttachment: Identifiable {
    let id = UUID().uuidString
    let value: Muster_V1_AgentAttachment
    var thumbnail: CGImage? { rasterThumbnail(value.data, size: 256) }
}

func rasterThumbnail(_ data: Data, size: Int) -> CGImage? {
    guard let source = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
    return CGImageSourceCreateThumbnailAtIndex(source, 0, [
        kCGImageSourceCreateThumbnailFromImageAlways: true,
        kCGImageSourceCreateThumbnailWithTransform: true,
        kCGImageSourceThumbnailMaxPixelSize: size,
        kCGImageSourceShouldCacheImmediately: true,
    ] as CFDictionary)
}

struct ChatComposer: View {
    let core: MusterCore
    let chat: Muster_App_ChatView
    /// The device's voice settings, for the setup sheet the mic opens
    /// before a service is configured (ADR 0020).
    var voiceInput = Muster_V1_VoiceInputStatus()
    @State private var voiceSetup = false
    @State private var adjusting = false
    @Environment(\.colorScheme) private var scheme
    @Environment(\.conversationStyle) private var style
    @Environment(\.workspaceLayout) private var layout
    #if os(iOS)
    @Environment(\.keyboardDock) private var keyboardDock
    @ObservedObject private var keyboardPrefs = KeyboardPrefs.shared
    #endif
    @State private var text = ""
    @State private var draftRevision = ""
    @State private var composerRegistration: UUID?
    @State private var submittedRevision = ""
    @State private var attachments: [ComposerAttachment] = []
    @State private var importing = false
    @State private var importer = false
    @State private var error: String?
    @State private var preview: ComposerAttachment?
    @State private var submittedDraft = ""
    @StateObject private var voice = VoiceRecorder()
    /// The recording whose transcript this composer waits for.
    @State private var voiceID = ""
    /// Send was pressed while recording: send once the words are in.
    @State private var sendAfterVoice = false
    /// This composer, among those waiting for a recording (`VoiceSlot`).
    @State private var composerID = UUID()
    #if os(iOS)
    @State private var keyboardFocusRequest = 0
    @State private var photoPicker = false
    @State private var photos: [PhotosPickerItem] = []
    #endif
    private var palette: ChatPalette { ChatPalette(scheme: scheme, style: style) }
    #if os(macOS)
    @FocusState private var editorFocused: Bool
    #endif
    private var busy: Bool { chat.handoffBusy || chat.sending || chat.completing || importing }
    private var empty: Bool { text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && attachments.isEmpty }
    private var draftText: Binding<String> {
        Binding(get: { text }, set: { value in
            // AppKit may echo the same value when focus or enabled state
            // changes. Only a real edit invalidates the submitted revision.
            guard value != text else { return }
            text = value
            draftRevision = UUID().uuidString
        })
    }

    private var compact: Bool {
        #if os(iOS)
        true
        #else
        false
        #endif
    }

    private var showsSuggestion: Bool { text.isEmpty && chat.canComplete }
    private var showsTermAdjustment: Bool { chat.translationEnabled && !chat.autoTranslation.onDevice && !text.isEmpty }

    @ViewBuilder
    private var composerActions: some View {
        if showsSuggestion || showsTermAdjustment || (!compact && chat.hasAutoTranslation) {
            HStack(spacing: 12) {
                if showsSuggestion {
                    Button { core.composerComplete() } label: {
                        Label("Read suggestion", systemImage: "text.cursor")
                    }
                    .disabled(busy)
                    if chat.completing { ProgressView().controlSize(.small) }
                }
                #if os(macOS)
                ChatTranslationToggle(core: core, chat: chat)
                    .chatFont(.caption)
                #endif
                if showsTermAdjustment {
                    Button("Adjust term") { adjusting = true }.disabled(busy)
                        .chatFont(.caption)
                }
            }
        }
        if showsSuggestion && !chat.completionError.isEmpty {
            Text(chat.completionError).chatFont(.caption).foregroundStyle(.secondary)
        }
        if chat.translating {
            Label("Translating before sending…", systemImage: "character.bubble")
                .chatFont(.caption).foregroundStyle(.secondary)
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if chat.hasUnconfirmed { unconfirmed(chat.unconfirmed) }
            composerActions
            VStack(alignment: .leading, spacing: 12) {
                if !attachments.isEmpty {
                    ScrollView(.horizontal) {
                        HStack(spacing: 10) {
                            ForEach(attachments) { item in
                                attachment(item)
                            }
                        }.padding(4)
                    }
                }
                if compact {
                    editor.padding(.horizontal, 6).padding(.top, 6)
                    HStack(alignment: .center, spacing: 10) {
                        if acceptsAttachments { attachmentMenu }
                        #if os(iOS)
                        Menu {
                            Button("Muster 内置键盘") { keyboardPrefs.systemKeyboard = false; keyboardFocusRequest += 1 }
                            if keyboardDock == nil {
                                Button("系统键盘") { keyboardPrefs.systemKeyboard = true; keyboardFocusRequest += 1 }
                            }
                        } label: {
                            Image(systemName: "keyboard").frame(width: 44, height: 44)
                        }
                        .accessibilityLabel("选择键盘")
                        .disabled(busy)
                        #endif
                        handoffMenu
                        if showsModel {
                            modelMenu
                        } else {
                            Text(chat.providerLabel).chatFont(.control).foregroundStyle(.secondary).lineLimit(1)
                        }
                        Spacer(minLength: 0)
                        if busy { ProgressView().controlSize(.small) }
                        micButton
                        sendControl
                    }
                } else {
                    editor
                    controls
                }
            }
            .padding(compact ? 8 : 16)
            .background(palette.composer, in: RoundedRectangle(cornerRadius: compact ? 22 : style.composerRadius))
            .overlay(RoundedRectangle(cornerRadius: compact ? 22 : style.composerRadius)
                .stroke(palette.border.opacity(style == .claude ? 1 : 0.5)))
            if let error { Text(error).chatFont(.caption).foregroundStyle(.red).textSelection(.enabled) }
            if !chat.voice.error.isEmpty && !voice.recording && !chat.voice.transcribing {
                Label(chat.voice.error, systemImage: "mic.slash").chatFont(.caption)
                    .foregroundStyle(.red).textSelection(.enabled)
            }
        }
        .sheet(isPresented: $adjusting) {
            GlossarySheet(text: text) { source, english in
                core.send(.translationAction(.with {
                    $0.action = .addTerm; $0.device = chat.deviceID; $0.session = chat.session.id
                    $0.source = source; $0.english = english
                }))
            }
        }
        .fileImporter(isPresented: $importer, allowedContentTypes: [.data], allowsMultipleSelection: true) { result in
            switch result {
            case .success(let urls):
                importing = true
                Task { @MainActor in
                    defer { importing = false }
                    for url in urls {
                        do { try addFile(url) } catch { self.error = error.localizedDescription }
                    }
                }
            case .failure(let failure): error = failure.localizedDescription
            }
        }
        .onDrop(of: [.image, .fileURL], isTargeted: nil) { providers in
            guard !busy, acceptsAttachments else { return false }
            load(providers)
            return true
        }
        .onAppear {
            text = chat.draft.text; draftRevision = chat.draft.revision
            if draftRevision.isEmpty { draftRevision = UUID().uuidString }
            // Capture bindings, not the view/core. No callback runs on typing.
            let buffer = $text, revision = $draftRevision, key = chat.draft.key
            composerRegistration = core.composerDraft.register {
                .with { $0.key = key; $0.text = buffer.wrappedValue; $0.revision = revision.wrappedValue }
            }
            // A recording of this chat still being transcribed: this composer
            // waits for it too, behind any that waited first. Its words go
            // into the draft; it was not sent here, so nothing is sent for it.
            voiceID = VoiceSlot.inFlight(chat.voice); sendAfterVoice = false
            VoiceSlot.wait(for: voiceID, by: composerID)
        }
        .onDisappear {
            if let id = composerRegistration { core.composerDraft.unregister(id) }
            composerRegistration = nil
            VoiceSlot.release(voiceID, by: composerID)
            voice.cancel(); voiceID = ""; sendAfterVoice = false
        }
        .onChange(of: chat.voice) { _, answer in
            // Only this composer's own recording, once, when its answer is in.
            switch VoiceSlot.read(answer, waitingFor: voiceID) {
            case .wait:
                return
            case .discarded:
                // Nothing is sent on behalf of words that will not come.
                VoiceSlot.release(voiceID, by: composerID)
                voiceID = ""; sendAfterVoice = false
                error = String(localized: "The recording was discarded; try again.")
            case .arrived(let words):
                let takes = VoiceSlot.take(voiceID, by: composerID)
                voiceID = ""
                let thenSend = sendAfterVoice
                sendAfterVoice = false
                guard takes, !words.isEmpty else { return }
                let draft = appendTranscript(words)
                if thenSend { send(releasing: "", text: draft) }
            }
        }
        .onChange(of: chat.draft) { _, draft in
            // Older snapshots cannot overwrite newer keystrokes. Rust can
            // clear this exact revision when a send finishes after re-entry.
            if draft.revision == draftRevision {
                text = draft.text
            } else if !draftRevision.isEmpty, chat.handoffPreviousRevision == draftRevision {
                draftRevision = draft.revision
                text = draft.text
            }
        }
        .onChange(of: chat.sentDraftID) { _, receipt in
            guard !receipt.isEmpty, receipt == submittedDraft else { return }
            guard draftRevision == submittedRevision else { submittedDraft = ""; return }
            text = ""; attachments = []; submittedDraft = ""; error = nil
        }
        .sheet(item: $preview) { item in
            ImagePreviewSheet(data: item.value.data, title: item.value.name)
        }
        // On the composer, not on the setup mic: that button goes away the
        // moment voice input is ready, and a sheet whose presenter went away
        // could stay on screen with `voiceSetup` still set.
        .sheet(isPresented: $voiceSetup) {
            VoiceSetupSheet(core: core, status: voiceInput, ready: chat.voice.available, gatewayASR: chat.voice.gatewayAsr) {
                voiceSetup = false
            }
        }
        .onChange(of: chat.voice.available) { _, ready in
            if ready { voiceSetup = false }
        }
        #if os(iOS)
        .photosPicker(isPresented: $photoPicker, selection: $photos, matching: .images)
        .onChange(of: photos) { _, items in
            guard !busy else { return }
            importing = true
            Task { @MainActor in
                defer { importing = false; photos = [] }
                for item in items {
                    do {
                        if let data = try await item.loadTransferable(type: Data.self) {
                            let type = item.supportedContentTypes.first(where: { $0.conforms(to: .image) }) ?? .image
                            try add(data, name: "Photo.\(type.preferredFilenameExtension ?? "image")", type: type) // i18n: file name
                        }
                    } catch { self.error = error.localizedDescription }
                }
            }
        }
        #endif
    }

    /// Rust sets the limit to zero where attachments are not offered (desktop chats).
    private var acceptsAttachments: Bool { chat.attachmentCountLimit > 0 }

    @ViewBuilder private var handoffMenu: some View {
        if !chat.handoffPeer.isEmpty {
            Menu {
                Button(chat.handoffSave) {
                    core.send(.agentHandoff(.with { $0.action = .save; $0.peer = chat.handoffPeer }))
                }
                Button(chat.handoffReceive) {
                    core.send(.agentHandoff(.with { $0.action = .receive; $0.peer = chat.handoffPeer }))
                }
            } label: {
                Image(systemName: "arrow.left.arrow.right").frame(minWidth: 28, minHeight: 32)
            }
            .accessibilityLabel(chat.handoffReceive)
            .disabled(busy)
        }
    }

    /// The card's toolbar below the editor (ADR 0010).
    private var controls: some View {
        HStack(spacing: 12) {
            if acceptsAttachments { attachmentMenu }
            handoffMenu
            if showsModel {
                modelMenu
                effortMenu
            } else {
                Text(chat.providerLabel)
                    .chatFont(.control).foregroundStyle(palette.secondary)
            }
            Spacer(minLength: 0)
            if busy { ProgressView().controlSize(.small) }
            micButton
            sendControl
        }
    }

    private var options: Muster_V1_AgentChatOptions { chat.chatOptions }
    /// Rust names the model whenever it knows it, choosable or not.
    private var showsModel: Bool { chat.canChooseModel || !chat.currentModel.isEmpty }
    private var modelName: String { chat.currentModel.isEmpty ? String(localized: "Model") : chat.currentModel }
    /// The phone folds the effort into the model's menu and label.
    private var modelLabel: String {
        compact && !chat.currentEffort.isEmpty ? "\(modelName) · \(chat.currentEffort)" : modelName
    }

    private func menuLabel(_ title: String, editable: Bool) -> some View {
        HStack(spacing: 4) {
            Text(title).lineLimit(1).truncationMode(.middle)
            if editable { Image(systemName: "chevron.down").font(.system(size: 9, weight: .semibold)) }
        }
        .chatFont(.control).foregroundStyle(palette.secondary)
        .frame(minHeight: compact ? 44 : 30)
        .contentShape(Rectangle())
    }

    private var modelMenu: some View {
        Menu {
            if chat.modelEditable {
                if options.models.isEmpty {
                    if chat.chatOptionsBusy {
                        Text("Loading models…")
                    } else {
                        // Desktop apps show their picker to be read, so they
                        // load when asked; CLI sessions load on open.
                        Button { core.chatOptionsLoad() } label: { Label("Load models", systemImage: "arrow.clockwise") }
                    }
                } else {
                    Section("Model") {
                        ForEach(options.models, id: \.name) { model in
                            Button { core.chatSetOptions(model: model.name) } label: {
                                if model.selected { Label(model.name, systemImage: "checkmark") } else { Text(model.name) }
                            }
                            .disabled(chat.chatOptionsBusy || model.selected)
                        }
                    }
                }
                if compact && !options.efforts.isEmpty {
                    Section("Effort") { effortChoices }
                }
            }
            if !options.note.isEmpty { Text(options.note) }
            if !chat.chatOptionsError.isEmpty { Text(chat.chatOptionsError) }
        } label: {
            menuLabel(modelLabel, editable: chat.modelEditable)
        }
        .menuStyle(.borderlessButton).menuIndicator(.hidden)
        .fixedSize(horizontal: !compact, vertical: false)
        .disabled(!chat.modelEditable || busy)
        .accessibilityLabel("Model: \(modelLabel)")
        .help(chat.modelEditable ? String(localized: "Choose the model") : (options.note.isEmpty ? String(localized: "Model") : options.note))
    }

    @ViewBuilder private var effortMenu: some View {
        if !compact && !options.efforts.isEmpty {
            Menu { effortChoices } label: {
                menuLabel(chat.currentEffort.isEmpty ? String(localized: "Effort") : chat.currentEffort, editable: chat.modelEditable)
            }
            .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
            .disabled(!chat.modelEditable || busy)
            .accessibilityLabel("Effort: \(chat.currentEffort.isEmpty ? String(localized: "default") : chat.currentEffort)")
            .help("Choose the reasoning effort")
        }
    }

    @ViewBuilder private var effortChoices: some View {
        ForEach(options.efforts, id: \.name) { effort in
            Button { core.chatSetOptions(effort: effort.name) } label: {
                if effort.selected { Label(effort.name, systemImage: "checkmark") } else { Text(effort.name) }
            }
            .disabled(chat.chatOptionsBusy || effort.selected)
        }
    }

    /// Shown once voice input is set up in Settings; Rust transcribes.
    @ViewBuilder private var micButton: some View {
        let side: CGFloat = compact ? 44 : 30
        if voice.recording {
            Button { voice.stop() } label: {
                HStack(spacing: 4) {
                    Image(systemName: "stop.circle.fill").foregroundStyle(.red)
                    if let start = voice.startedAt { Text(start, style: .timer).monospacedDigit() }
                }
                .chatFont(.control).frame(minWidth: side, minHeight: side).contentShape(Rectangle())
            }
            .buttonStyle(.plain).accessibilityLabel("Stop recording").help("Stop recording and transcribe")
        } else if chat.voice.transcribing {
            ProgressView().controlSize(.small).frame(width: side, height: side)
                .accessibilityLabel("Transcribing")
        } else if chat.voice.available {
            Button(action: startRecording) {
                Image(systemName: "mic").font(.system(size: 16))
                    .frame(width: side, height: side).contentShape(Rectangle())
            }
            .buttonStyle(.plain).foregroundStyle(palette.text).disabled(busy)
            .accessibilityLabel("Voice input").help("Voice input")
        } else if chat.voice.setup {
            // Not set up yet: the same mic opens the voice settings (the
            // sheet hangs off the composer, which outlives this button).
            Button { voiceSetup = true } label: {
                Image(systemName: "mic.badge.plus").font(.system(size: 16))
                    .frame(width: side, height: side).contentShape(Rectangle())
            }
            .buttonStyle(.plain).foregroundStyle(palette.text.opacity(0.7))
            .accessibilityLabel("Set up voice input").help("Set up voice input")
        }
    }

    private func startRecording() {
        error = nil
        // Only Send pressed during this clip may send it.
        VoiceSlot.release(voiceID, by: composerID)
        voiceID = ""; sendAfterVoice = false
        let recorder = voice
        // Rust says whether this device recognizes the clip (ADR 0010).
        let onDevice = chat.voice.onDevice
        Task { @MainActor in
            do {
                try await recorder.start(onDevice: onDevice) { data in transcribe(data) }
            } catch {
                self.error = error.localizedDescription
            }
        }
    }

    private func transcribe(_ data: Data?) {
        guard let data else { sendAfterVoice = false; return }
        guard data.count >= VoiceRecorder.shortest else {
            sendAfterVoice = false
            error = String(localized: "The recording was too short.")
            return
        }
        let id = UUID().uuidString
        voiceID = id
        VoiceSlot.wait(for: id, by: composerID)
        core.voiceTranscribe(id: id, audio: data, mediaType: VoiceRecorder.mediaType)
    }

    /// The words go after what is already typed; returns the new draft.
    private func appendTranscript(_ spoken: String) -> String {
        let joined = text.isEmpty || text.last?.isWhitespace == true ? text + spoken : text + " " + spoken
        draftText.wrappedValue = joined
        return joined
    }

    private var attachmentMenu: some View {
        Menu {
            Button { importer = true } label: { Label("Add files", systemImage: "paperclip") }
            #if os(iOS)
            Button { photoPicker = true } label: { Label("Photo library", systemImage: "photo") }
            #endif
            Button { pasteImage() } label: { Label("Paste image", systemImage: "doc.on.clipboard") }
        } label: {
            Image(systemName: "plus").font(.system(size: 20))
                .frame(width: compact ? 44 : 30, height: compact ? 44 : 30)
        }
        .menuStyle(.borderlessButton).fixedSize().disabled(busy)
        .accessibilityLabel("Add attachment")
        .foregroundStyle(palette.text)
        .frame(minWidth: compact ? 44 : 30, minHeight: compact ? 44 : 30)
    }

    @ViewBuilder private var sendControl: some View {
        if chat.canInterrupt && empty && !chat.sending && !voice.recording {
            Button { core.agentInterrupt() } label: {
                Image(systemName: "stop.fill").font(.system(size: 13))
                    .frame(width: compact ? 44 : 32, height: compact ? 44 : 32)
                    .foregroundStyle(.white).background(style == .claude ? palette.accent : palette.action, in: RoundedRectangle(cornerRadius: style == .claude ? 8 : (style == .deepseek ? 16 : 18)))
            }.buttonStyle(.plain).accessibilityLabel("Stop")
        } else {
            Button(action: send) {
                Image(systemName: "arrow.up").font(.system(size: 17, weight: .semibold))
                    .frame(width: compact ? 44 : 32, height: compact ? 44 : 32)
                    .foregroundStyle(style == .claude || style == .deepseek ? Color.white : palette.canvas)
                    .background(palette.accent, in: RoundedRectangle(cornerRadius: style == .claude ? 8 : (style == .deepseek ? 16 : 18)))
            }
            .buttonStyle(.plain).disabled(sendBlocked)
            .opacity(sendBlocked ? 0.35 : 1)
            .keyboardShortcut(.return, modifiers: .command)
            .accessibilityLabel("Send message")
        }
    }

    /// The core's empty-composer hint, else the style's. When the provider
    /// suggests a next prompt, the core's hint is that suggestion (ADR 0010).
    private var placeholder: String {
        if !chat.composerPlaceholder.isEmpty { return chat.composerPlaceholder }
        return compact && style == .codex ? String(localized: "Follow up") : style.placeholder
    }

    /// The suggestion shows as ghost text in the empty composer.
    private var suggesting: Bool { text.isEmpty && !chat.composerSuggestion.isEmpty }

    /// Tab, or the accept control, copies the suggestion into the draft.
    @discardableResult private func acceptSuggestion() -> Bool {
        guard suggesting, !busy else { return false }
        draftText.wrappedValue = chat.composerSuggestion
        #if os(iOS)
        keyboardFocusRequest += 1
        #endif
        return true
    }

    private var acceptControl: some View {
        Button { acceptSuggestion() } label: {
            #if os(iOS)
            Label("Use", systemImage: "arrow.right.to.line").chatFont(.control)
                .frame(minWidth: 44, minHeight: 32).contentShape(Rectangle())
            #else
            Label("Tab", systemImage: "arrow.right.to.line").chatFont(.badge)
                .padding(.horizontal, 6).padding(.vertical, 2)
                .overlay(Capsule().stroke(palette.border))
            #endif
        }
        .buttonStyle(.plain).foregroundStyle(.secondary)
        .accessibilityLabel("Use suggestion").help("Use suggestion (Tab)")
        .disabled(busy)
    }

    @ViewBuilder private var editor: some View {
        #if os(macOS)
        HStack(alignment: .top, spacing: 8) {
            TextField(placeholder, text: draftText, axis: .vertical)
                // Avoid SwiftUI recursively deriving the multiline field's AX label.
                .accessibilityLabel("Message")
                .chatFont(style.composer).textFieldStyle(.plain).lineLimit((style == .claude ? 1 : 3)...8)
                .frame(minHeight: style == .claude ? 28 : 60, alignment: .topLeading)
                .disabled(busy).onSubmit(send)
                .focused($editorFocused)
                .background(ConversationKeys(target: .composer(focused: editorFocused, paste: acceptsAttachments && !busy ? addPaste : nil)))
                .modifier(ComposerReturnKey(send: send))
                .onKeyPress(.tab, phases: .down) { _ in acceptSuggestion() ? .handled : .ignored }
                .onPasteCommand(of: [.image, .fileURL], perform: load)
            if suggesting { acceptControl }
        }
        #else
        HStack(alignment: .top, spacing: 6) {
            ZStack(alignment: .topLeading) {
                if text.isEmpty { Text(placeholder).chatFont(style.composer).lineLimit(2).foregroundStyle(.secondary).padding(.top, 1) }
                // Top and bottom: the keyboard is up from the start, below the crease.
                PasteTextEditor(text: draftText, disabled: busy, fontSize: style.composer.pointSize(), minimumHeight: compact ? 26 : (style == .claude ? 28 : 60),
                                inAppKeyboard: !keyboardPrefs.systemKeyboard, compactKeyboard: layout.flex, autoFocus: layout.flex, focusRequest: keyboardFocusRequest, dock: keyboardDock,
                                tab: { acceptSuggestion() }) { images in
                    for (index, data) in images.enumerated() {
                        do { try add(data, name: "Pasted image \(index + 1).png", type: .png) } // i18n: file name
                        catch { self.error = error.localizedDescription }
                    }
                }
            }.fixedSize(horizontal: false, vertical: true)
            if suggesting { acceptControl }
        }
        #endif
    }

    private func attachment(_ item: ComposerAttachment) -> some View {
        HStack(spacing: 8) {
            Button { if item.thumbnail != nil { preview = item } } label: {
                if let image = item.thumbnail {
                    Image(decorative: image, scale: 1).resizable().scaledToFill()
                        .frame(width: 64, height: 64).clipped().clipShape(RoundedRectangle(cornerRadius: 8))
                } else {
                    Image(systemName: "doc").font(.title2).frame(width: 40, height: 56)
                }
            }.buttonStyle(.plain).accessibilityLabel("Preview \(item.value.name)")
            VStack(alignment: .leading, spacing: 4) {
                Text(item.value.name).chatFont(.caption).lineLimit(1).frame(maxWidth: 150, alignment: .leading)
                Text(ByteCountFormatter.string(fromByteCount: Int64(item.value.data.count), countStyle: .file))
                    .chatFont(.badge).foregroundStyle(palette.secondary)
            }
            Button { attachments.removeAll { $0.id == item.id } } label: {
                Image(systemName: "xmark.circle.fill").foregroundStyle(palette.secondary)
            }.buttonStyle(.plain).disabled(busy).accessibilityLabel("Remove \(item.value.name)")
        }
        .padding(8).background(palette.canvas.opacity(0.65), in: RoundedRectangle(cornerRadius: 12))
    }

    /// While recording, Send ends the clip and sends once its words are in.
    private var sendBlocked: Bool { (empty && !voice.recording) || busy }

    private func send() {
        if voice.recording {
            sendAfterVoice = true
            voice.stop()
            return
        }
        send(releasing: "")
    }

    private func send(releasing token: String, text override: String? = nil) {
        let message = override ?? text
        let nothing = message.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && attachments.isEmpty
        guard !nothing && !busy else { return }
        submittedDraft = UUID().uuidString
        submittedRevision = draftRevision
        core.agentSend(message, attachments: attachments.map(\.value), draftID: submittedDraft,
                       releaseUnconfirmed: token)
    }

    private func unconfirmed(_ refusal: Muster_App_UnconfirmedSend) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("上一条消息还没有在 Mac 上确认送达").chatFont(.secondary.weight(.semibold))
            Text("重试将按正常流程发送输入框中的内容；忽略将关闭此提示。")
                .chatFont(.caption).fixedSize(horizontal: false, vertical: true)
            Text(refusal.message).chatFont(.badge).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
            HStack {
                Button("重试") { send(releasing: refusal.token) }
                    .buttonStyle(.borderedProminent).tint(.orange).controlSize(.small)
                    .disabled(empty || busy)
                Button("忽略") { core.ignoreAgentSend(token: refusal.token) }
                    .buttonStyle(.bordered).controlSize(.small).disabled(busy)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.orange.opacity(0.12), in: RoundedRectangle(cornerRadius: 14))
    }

    private func add(_ data: Data, name: String, type: UTType) throws {
        // Bound OS import memory using the core's advertised input limits.
        guard attachments.count < Int(chat.attachmentCountLimit),
              data.count + attachments.reduce(0, { $0 + $1.value.data.count }) <= Int(chat.attachmentBytesLimit) else {
            throw CocoaError(.fileReadTooLarge, userInfo: [NSLocalizedDescriptionKey: String(localized: "Up to \(chat.attachmentCountLimit) files, \(ByteCountFormatter.string(fromByteCount: Int64(chat.attachmentBytesLimit), countStyle: .file)) total.")])
        }
        let value = Muster_V1_AgentAttachment.with {
            $0.name = name; $0.mediaType = type.preferredMIMEType ?? "application/octet-stream"; $0.data = data
        }
        attachments.append(ComposerAttachment(value: value)); error = nil
    }

    private func addFile(_ url: URL) throws {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        let data = try handle.read(upToCount: Int(chat.attachmentBytesLimit) + 1) ?? Data()
        try add(data, name: url.lastPathComponent, type: UTType(filenameExtension: url.pathExtension) ?? .data)
    }

    private func load(_ providers: [NSItemProvider]) {
        guard !busy else { return }
        importing = true
        Task { @MainActor in
            defer { importing = false }
            for provider in providers {
                do {
                    if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
                        let data = try await representation(provider, UTType.fileURL.identifier)
                        guard let url = URL(dataRepresentation: data, relativeTo: nil), url.isFileURL else { continue }
                        try addFile(url)
                    } else if let identifier = provider.registeredTypeIdentifiers.first(where: { UTType($0)?.conforms(to: .image) == true }) {
                        var data = try await representation(provider, identifier)
                        let type = UTType(identifier) ?? .image
                        if type.conforms(to: .tiff),
                           let source = CGImageSourceCreateWithData(data as CFData, nil) {
                            // Screenshots often arrive as uncompressed TIFF on macOS.
                            // Encode those as PNG, preserving the original image dimensions.
                            let png = NSMutableData()
                            guard let destination = CGImageDestinationCreateWithData(png, UTType.png.identifier as CFString, 1, nil) else {
                                throw CocoaError(.fileReadCorruptFile)
                            }
                            CGImageDestinationAddImageFromSource(destination, source, 0, nil)
                            guard CGImageDestinationFinalize(destination) else { throw CocoaError(.fileReadCorruptFile) }
                            data = png as Data
                            try add(data, name: "Pasted image.png", type: .png) // i18n: file name
                        } else {
                            try add(data, name: "Pasted image.\(type.preferredFilenameExtension ?? "image")", type: type) // i18n: file name
                        }
                    }
                } catch { self.error = error.localizedDescription }
            }
        }
    }

    private func representation(_ provider: NSItemProvider, _ identifier: String) async throws -> Data {
        try await withCheckedThrowingContinuation { continuation in
            provider.loadDataRepresentation(forTypeIdentifier: identifier) { data, error in
                if let data { continuation.resume(returning: data) }
                else { continuation.resume(throwing: error ?? CocoaError(.fileReadUnknown)) }
            }
        }
    }

    private func pasteImage() {
        #if os(macOS)
        guard let data = ConversationKeys.image(on: .general) else {
            error = String(localized: "No image on the clipboard"); return
        }
        #else
        guard let data = UIPasteboard.general.image?.pngData() else { error = String(localized: "No image on the clipboard"); return }
        #endif
        addPaste(data)
    }

    private func addPaste(_ data: Data) {
        do { try add(data, name: "Pasted image.png", type: .png) } catch { self.error = error.localizedDescription } // i18n: file name
    }
}

#if os(iOS)
// UIKit is used only for its native paste event; Rust owns validation and send.
struct PasteTextEditor: UIViewRepresentable {
    @Binding var text: String
    let disabled: Bool
    let fontSize: CGFloat
    let minimumHeight: CGFloat
    /// The Muster keyboard as the view's input view (Settings), compact below a half-fold crease.
    var inAppKeyboard = false
    var compactKeyboard = false
    var autoFocus = false
    var focusRequest = 0
    var dock: KeyboardDock? = nil
    /// A hardware Tab in the empty field; true when it was used (ADR 0010).
    var tab: (() -> Bool)? = nil
    let images: ([Data]) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(self) }
    func makeUIView(context: Context) -> PasteTextView {
        let view = PasteTextView()
        view.delegate = context.coordinator
        view.backgroundColor = .clear
        view.textContainerInset = .zero
        view.textContainer.lineFragmentPadding = 0
        view.keyboardDismissMode = .interactive
        view.accessibilityLabel = String(localized: "Message")
        return view
    }
    func updateUIView(_ view: PasteTextView, context: Context) {
        context.coordinator.parent = self
        if view.text != text {
            view.text = text
            view.selectedRange = NSRange(location: (text as NSString).length, length: 0)
        }
        view.isEditable = !disabled
        view.images = images
        view.font = UIFontMetrics.default.scaledFont(for: .systemFont(ofSize: fontSize))
        view.adjustsFontForContentSizeCategory = true
        view.textColor = .label
        context.coordinator.keyboard.attach(to: view, systemKeyboard: !inAppKeyboard, enterLabel: "换行", compact: compactKeyboard, // i18n: sentinel, never shown (MusterKeyboard.returnHint)
                                            submit: nil, multiline: true, changed: { [weak view, weak coordinator = context.coordinator] in
                                                if let view { coordinator?.textViewDidChange(view) }
                                            }, dock: dock)
        if autoFocus && !context.coordinator.focused {
            context.coordinator.focused = true
            view.requestKeyboardFocus()
        }
        if context.coordinator.focusRequest != focusRequest {
            context.coordinator.focusRequest = focusRequest
            view.requestKeyboardFocus()
        }
        view.restoreKeyboardFocus()
        if !autoFocus { context.coordinator.focused = false }
    }
    func sizeThatFits(_ proposal: ProposedViewSize, uiView: PasteTextView, context: Context) -> CGSize? {
        let width = proposal.width ?? 300
        let height = uiView.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height
        return CGSize(width: width, height: min(160, max(minimumHeight, height)))
    }
    final class Coordinator: NSObject, UITextViewDelegate {
        var parent: PasteTextEditor
        let keyboard = KeyboardAttachment()
        var focused = false
        var focusRequest = 0
        init(_ parent: PasteTextEditor) { self.parent = parent }
        func textViewDidChange(_ textView: UITextView) { parent.text = textView.text }
        func textView(_ textView: UITextView, shouldChangeTextIn range: NSRange, replacementText text: String) -> Bool {
            // Tab in the empty field accepts the suggested prompt instead.
            !(text == "\t" && textView.text.isEmpty && parent.tab?() == true)
        }
    }
}

final class PasteTextView: KeyboardTextView {
    var images: (([Data]) -> Void)?
    override func paste(_ sender: Any?) {
        guard isEditable else { return }
        if UIPasteboard.general.hasImages {
            let data = (UIPasteboard.general.images ?? []).compactMap { $0.pngData() }
            if !data.isEmpty { images?(data); return }
        }
        super.paste(sender)
    }
    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        if action == #selector(paste(_:)), isEditable, UIPasteboard.general.hasImages { return true }
        return super.canPerformAction(action, withSender: sender)
    }
}
#endif

#endif
