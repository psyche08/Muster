// A Mermaid part in the conversation: the offline-rendered image, a box of
// stable height while it renders, or the source as code with a caption when
// it cannot be drawn. Display only.
#if canImport(SwiftUI) && canImport(WebKit)
import MusterCore
import SwiftUI

struct MermaidDiagram: View {
    let part: Muster_App_MessagePart
    @Environment(\.colorScheme) private var scheme
    @Environment(\.conversationStyle) private var style
    @Environment(\.displayScale) private var displayScale
    @State private var finished: Finished?

    private struct Finished {
        let key: MermaidKey
        let outcome: MermaidOutcome
    }

    var body: some View {
        let key = MermaidKey(source: part.text, dark: scheme == .dark, width: style.columnWidth, scale: displayScale)
        let renderer = MermaidRenderer.shared
        switch renderer.cached(key) ?? (finished?.key == key ? finished?.outcome : nil) {
        case .image(let diagram)?:
            MermaidImageView(diagram: diagram, source: part.text)
        case .failed?:
            VStack(alignment: .leading, spacing: 6) {
                ExecutableCodeCard(part: part)
                Label("Diagram could not be rendered", systemImage: "exclamationmark.triangle")
                    .chatFont(.caption).foregroundStyle(.secondary)
            }
            .accessibilityIdentifier("mermaid-diagram-fallback")
        case nil:
            placeholder(reserved: renderer.reservedSize(key))
                .task(id: key) {
                    let outcome = await renderer.outcome(for: key, source: part.text)
                    finished = Finished(key: key, outcome: outcome)
                }
        }
    }

    /// The box a diagram keeps while it renders: its known shape when it was
    /// drawn before, else a height from the source's line count.
    @ViewBuilder
    private func placeholder(reserved: CGSize?) -> some View {
        let box = RoundedRectangle(cornerRadius: 12)
            .fill(ChatPalette(scheme: scheme, style: style).code)
            .overlay { ProgressView().controlSize(.small) }
            .accessibilityLabel("Rendering diagram")
            .accessibilityIdentifier("mermaid-diagram-pending")
        if let reserved, reserved.width > 0, reserved.height > 0 {
            box.aspectRatio(reserved, contentMode: .fit)
                .frame(maxWidth: reserved.width)
                .frame(maxWidth: .infinity, alignment: .leading)
        } else {
            box.frame(maxWidth: .infinity).frame(height: Self.estimatedHeight(part.text))
        }
    }

    static func estimatedHeight(_ source: String) -> CGFloat {
        let lines = source.split(separator: "\n", omittingEmptySubsequences: true).count
        return min(360, max(96, CGFloat(lines) * 28))
    }
}

private struct MermaidImageView: View {
    let diagram: MermaidImage
    let source: String

    var body: some View {
        Image(decorative: diagram.image, scale: CGFloat(diagram.image.width) / max(diagram.size.width, 1))
            .resizable()
            .interpolation(.high)
            .aspectRatio(diagram.size, contentMode: .fit)
            .frame(maxWidth: diagram.size.width)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement()
            .accessibilityLabel("Mermaid diagram")
            .accessibilityIdentifier("mermaid-diagram")
            .contextMenu {
                Button { copyToPasteboard(source) } label: {
                    Label("Copy diagram source", systemImage: "doc.on.doc")
                }
            }
    }
}
#endif
