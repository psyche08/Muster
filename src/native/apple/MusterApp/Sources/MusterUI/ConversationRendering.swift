// Rendered or raw conversation text: a local display preference beside the
// conversation style. It changes only how this shell draws message text; the
// messages, their parts and every send or authorization decision stay
// Rust-owned (`MessagePart` comes from muster-terminal's fence split).
#if canImport(SwiftUI)
import MusterCore
import SwiftUI

enum ConversationRendering: String, CaseIterable, Identifiable {
    /// Markdown through MarkdownUI, Mermaid fences as diagrams.
    case rendered
    /// Every message as its original source text, fences included.
    case raw
    static let preferenceKey = "conversationRendering"
    var id: String { rawValue }
    var title: String {
        switch self {
        case .rendered: return String(localized: "Rendered")
        case .raw: return String(localized: "Raw")
        }
    }
}

private struct ConversationRenderingKey: EnvironmentKey {
    static let defaultValue = ConversationRendering.rendered
}
extension EnvironmentValues {
    var conversationRendering: ConversationRendering {
        get { self[ConversationRenderingKey.self] }
        set { self[ConversationRenderingKey.self] = newValue }
    }
}

/// How one Rust-split message part is drawn. Any kind this shell does not
/// know shows as code, so a newer core never hides text.
enum MessagePartDisplay: Equatable {
    case markdown, code, diagram

    init(_ part: Muster_App_MessagePart, rendering: ConversationRendering) {
        switch part.kind {
        case "markdown": self = .markdown
        case "mermaid" where rendering == .rendered: self = .diagram
        default: self = .code
        }
    }

    /// Whether a message is drawn part by part. Raw text is always the whole
    /// message source; bilingual paragraphs keep their individual translations.
    static func usesParts(_ parts: [Muster_App_MessagePart], rendering: ConversationRendering) -> Bool {
        if rendering == .raw { return parts.first?.rawTranslation.isEmpty == false }
        return (parts.count > 1 || parts.contains { $0.kind != "markdown" || !$0.chinese.isEmpty || !$0.comparison.isEmpty })
    }
}

/// Settings → Displays, next to the conversation style.
struct ConversationRenderingPicker: View {
    @AppStorage(ConversationRendering.preferenceKey) private var rendering = ConversationRendering.rendered
    var body: some View {
        Picker("Message text", selection: $rendering) {
            ForEach(ConversationRendering.allCases) { Text($0.title).tag($0) }
        }
        .pickerStyle(.segmented)
        .frame(minWidth: 240, maxWidth: 360)
        .accessibilityIdentifier("conversation-rendering")
    }
}

/// The conversation's quick switch (the Mac session header's style menu and
/// the iPhone conversation menu): a checkmark while raw text is shown.
struct ConversationRawTextToggle: View {
    @AppStorage(ConversationRendering.preferenceKey) private var rendering = ConversationRendering.rendered
    var body: some View {
        Toggle(isOn: Binding(get: { rendering == .raw }, set: { rendering = $0 ? .raw : .rendered })) {
            Label("Show raw text", systemImage: "text.alignleft")
        }
        .accessibilityIdentifier("conversation-raw-text")
    }
}

/// A message's original source as plain, selectable body text.
struct RawMessageText: View {
    let text: String
    @Environment(\.conversationStyle) private var style
    var body: some View {
        Text(verbatim: text)
            .chatFont(style.body)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}
#endif
