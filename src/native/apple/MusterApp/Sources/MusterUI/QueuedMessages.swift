#if canImport(SwiftUI)
import SwiftUI
import MusterCore

/// The core supplies the queue, order, actions and outcomes. This view renders it.
struct QueuedMessages: View {
    let messages: [Muster_V1_PendingInteraction]
    let submitting: Bool
    let error: String
    let outcomeUnknown: Bool
    /// Answers a message with one of its options (Send now, Delete).
    let respond: (String, String) -> Void
    @State private var contentHeight: CGFloat = 82
    @Environment(\.colorScheme) private var scheme
    @Environment(\.conversationStyle) private var style
    private var palette: ChatPalette { ChatPalette(scheme: scheme, style: style) }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Label("待发消息 · \(messages.count)", systemImage: "text.line.first.and.arrowtriangle.forward")
                .chatFont(.caption.weight(.medium)).foregroundStyle(palette.secondary)
            ScrollView {
                VStack(spacing: 0) {
                    ForEach(messages, id: \.id) { message in
                        HStack(alignment: .center, spacing: 12) {
                            // Selectable Text already exposes its contents to AX. A label
                            // override can recurse through AppKit in optimized macOS builds.
                            Text(message.prompt)
                                .chatFont(.secondary).foregroundStyle(palette.text)
                                .lineLimit(3).frame(maxWidth: .infinity, alignment: .leading)
                                .textSelection(.enabled)
                            ForEach(message.actions, id: \.id) { action in
                                QueuedAction(action: action) { respond(message.id, action.id) }
                                    .chatFont(.control.weight(.medium)).buttonStyle(.bordered)
                                    .fixedSize(horizontal: true, vertical: false)
                                    .disabled(submitting || outcomeUnknown)
                            }
                        }
                        .padding(.vertical, 8)
                        if message.id != messages.last?.id { Divider() }
                    }
                }
                .background(GeometryReader { geometry in
                    Color.clear.preference(key: QueuedContentHeight.self, value: geometry.size.height)
                })
            }
            .onPreferenceChange(QueuedContentHeight.self) { contentHeight = $0 }
            // ScrollView has no intrinsic height inside the fixed-size composer.
            // Reserve a visible viewport even for one queued message.
            .frame(height: min(max(contentHeight, 1), 180))
            if !error.isEmpty {
                Label(error, systemImage: outcomeUnknown ? "clock.badge.questionmark" : "exclamationmark.circle")
                    .chatFont(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(12)
        .background(palette.canvas, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(palette.secondary.opacity(0.22)))
    }
}
/// One action the core offers for a queued message, under its label in this
/// app's language; a destructive one (Delete) is shown as a trash icon.
private struct QueuedAction: View {
    let action: Muster_V1_InteractionAction
    let perform: () -> Void

    var body: some View {
        if action.role == .destructive {
            Button(role: .destructive, action: perform) { Image(systemName: "trash") }
                .accessibilityLabel(action.label)
        } else {
            Button(action.label, action: perform)
        }
    }
}
private struct QueuedContentHeight: PreferenceKey {
    static let defaultValue: CGFloat = 82
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = nextValue() }
}
#endif
