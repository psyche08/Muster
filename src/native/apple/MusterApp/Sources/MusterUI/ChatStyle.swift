#if canImport(SwiftUI)
import MarkdownUI
import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

// A local rendering preference, independent of the session's agent/provider.
// It does not change Rust-owned messages, authorization or send state.
enum ConversationStyle: String, CaseIterable, Identifiable {
    case codex, claude, deepseek
    static let preferenceKey = "conversationStyle"
    var id: String { rawValue }
    var title: String {
        switch self {
        case .codex: return "Codex"
        case .claude: return "Claude"
        case .deepseek: return "DeepSeek"
        }
    }
    var columnWidth: CGFloat {
        switch self {
        case .codex: return 760
        case .claude: return 740
        case .deepseek: return 860
        }
    }
    var messageRadius: CGFloat {
        switch self {
        case .codex: return 20
        case .claude: return 12
        case .deepseek: return 20
        }
    }
    var composerRadius: CGFloat {
        switch self {
        case .codex: return 24
        case .claude: return 16
        case .deepseek: return 28
        }
    }
    /// The conversation body. Codex is the baseline token; the Claude look
    /// keeps its larger serif-sized body and the DeepSeek look DSH's tighter
    /// leading (ADR 0342).
    var body: ChatFont {
        switch self {
        case .codex: return .body
        case .claude: return ChatFont.body.scaled(1.125).lineHeight(1.575)
        case .deepseek: return ChatFont.body.lineHeight(1.5)
        }
    }
    /// The composer's editor text follows the body's scale.
    var composer: ChatFont {
        self == .claude ? ChatFont.composer.scaled(1.125) : .composer
    }
    // Claude matches Claude.app's new-chat composer (claude.ai i18n `ye34lid+ov`).
    // DeepSeek matches DeepSeek Harness's composer hint.
    var placeholder: String {
        switch self {
        case .codex: return String(localized: "Do anything")
        case .claude: return String(localized: "How can I help you today?")
        case .deepseek: return String(localized: "Message or run a task")
        }
    }
}

private struct ConversationStyleKey: EnvironmentKey {
    static let defaultValue = ConversationStyle.codex
}
extension EnvironmentValues {
    var conversationStyle: ConversationStyle {
        get { self[ConversationStyleKey.self] }
        set { self[ConversationStyleKey.self] = newValue }
    }
}

struct ConversationStyleButton: View {
    @Binding var expanded: Bool

    var body: some View {
        Button { expanded.toggle() } label: {
            Label("Style", systemImage: "paintpalette")
        }
        .accessibilityIdentifier("conversation-style-toggle")
        .accessibilityValue(expanded ? "Expanded" : "Collapsed")
        .help(expanded ? "Hide conversation styles" : "Show conversation styles")
    }
}

struct ConversationStylePicker: View {
    @AppStorage(ConversationStyle.preferenceKey) private var style = ConversationStyle.codex
    var body: some View {
        Picker("Conversation style", selection: $style) {
            ForEach(ConversationStyle.allCases) { Text($0.title).tag($0) }
        }
        .pickerStyle(.segmented)
        .frame(minWidth: 240, maxWidth: 360)
        .accessibilityIdentifier("conversation-style")
    }
}

// Presentation only. Provider messages and timeline grouping remain Rust-owned.
enum ChatStyle {
    #if os(macOS)
    static let inset: CGFloat = 24
    #else
    static let inset: CGFloat = 16
    #endif
}

// MARK: - Typography tokens

/// One typography role for the Agent-session surfaces: the session list, the
/// conversation, code and diffs, tool rows, cards, the composer and the
/// session header. macOS uses Codex desktop's default values (UI 14px, code
/// 12px; ADR 0342 has the source table). iOS keeps Dynamic Type: each role
/// names the text style it scales with, and its size is that style's size at
/// the user's setting, multiplied by `scale`.
///
/// Presentation only: a token never carries session, provider or send state.
struct ChatFont: Equatable {
    /// The macOS point size (Codex CSS pixels map 1:1 to points).
    let size: CGFloat
    /// The Dynamic Type style this role follows on iOS.
    let textStyle: Font.TextStyle
    var weight: Font.Weight = .regular
    var design: Font.Design = .default
    /// The line height as a multiple of the point size (CSS `line-height`).
    var lineHeightMultiple: CGFloat
    /// A style-specific enlargement over the role's base size.
    var scale: CGFloat = 1

    func weight(_ weight: Font.Weight) -> ChatFont {
        var copy = self
        copy.weight = weight
        return copy
    }

    var monospaced: ChatFont {
        var copy = self
        copy.design = .monospaced
        return copy
    }

    func lineHeight(_ multiple: CGFloat) -> ChatFont {
        var copy = self
        copy.lineHeightMultiple = multiple
        return copy
    }

    func scaled(_ factor: CGFloat) -> ChatFont {
        var copy = self
        copy.scale = factor
        return copy
    }

    /// The point size at the given Dynamic Type setting. macOS has no
    /// Dynamic Type, so it always returns the Codex size.
    func pointSize(_ dynamicTypeSize: DynamicTypeSize = .large) -> CGFloat {
        #if os(iOS)
        let traits = UITraitCollection(preferredContentSizeCategory: UIContentSizeCategory(dynamicTypeSize))
        return UIFont.preferredFont(forTextStyle: textStyle.uiTextStyle, compatibleWith: traits).pointSize * scale
        #else
        return size * scale
        #endif
    }

    func font(_ dynamicTypeSize: DynamicTypeSize = .large) -> Font {
        .system(size: pointSize(dynamicTypeSize), weight: weight, design: design)
    }

    /// The extra space between lines that turns the font's natural line
    /// height into the token's line height.
    func lineSpacing(_ dynamicTypeSize: DynamicTypeSize = .large) -> CGFloat {
        let size = pointSize(dynamicTypeSize)
        return max(0, size * lineHeightMultiple - ChatFont.naturalLineHeight(size, design: design))
    }

    /// The same spacing in ems, for MarkdownUI's relative line spacing.
    func lineSpacingEm(_ dynamicTypeSize: DynamicTypeSize = .large) -> CGFloat {
        lineSpacing(dynamicTypeSize) / pointSize(dynamicTypeSize)
    }

    static func naturalLineHeight(_ size: CGFloat, design: Font.Design) -> CGFloat {
        #if os(macOS)
        let font = design == .monospaced
            ? NSFont.monospacedSystemFont(ofSize: size, weight: .regular)
            : NSFont.systemFont(ofSize: size)
        return font.ascender - font.descender + font.leading
        #else
        let font = design == .monospaced
            ? UIFont.monospacedSystemFont(ofSize: size, weight: .regular)
            : UIFont.systemFont(ofSize: size)
        return font.lineHeight
        #endif
    }
}

extension ChatFont {
    // Text. Codex: `text-size-chat` / MarkdownRoot, 14px, line-height 1.625.
    static let body = ChatFont(size: 14, textStyle: .body, lineHeightMultiple: 1.625)
    // Codex `text-size-chat-sm` and `text-sm`: 13px, line-height 1.25/0.875.
    static let secondary = ChatFont(size: 13, textStyle: .subheadline, lineHeightMultiple: 1.25 / 0.875)
    // Codex `text-xs`: 12px, line-height 1/0.75. Metadata, timestamps, chips.
    static let caption = ChatFont(size: 12, textStyle: .footnote, lineHeightMultiple: 1 / 0.75)
    // Codex `text-[11px] leading-[14px]`: badges and counters.
    static let badge = ChatFont(size: 11, textStyle: .caption, lineHeightMultiple: 14.0 / 11)
    // Codex `text-[10px] leading-none`: the smallest status marks.
    static let micro = ChatFont(size: 10, textStyle: .caption2, lineHeightMultiple: 1)

    // Code. Codex `text-size-code` and `--diffs-font-size`: SF Mono 12px,
    // `--diffs-line-height` 1.8.
    static let code = ChatFont(size: 12, textStyle: .subheadline, design: .monospaced, lineHeightMultiple: 1.8)
    // Codex `text-size-code-sm leading-5`: 11px on a 20px line (tool output).
    static let codeSmall = ChatFont(size: 11, textStyle: .footnote, design: .monospaced, lineHeightMultiple: 20.0 / 11)

    // Markdown headings, relative to the body (Codex `Heading`): 1.5, 1.25,
    // 1.125 and 1 em, semibold, on 8, 7, 7 and 6 quarter-em lines.
    static let heading1 = ChatFont(size: 21, textStyle: .title2, weight: .semibold, lineHeightMultiple: 28.0 / 21)
    static let heading2 = ChatFont(size: 17.5, textStyle: .title3, weight: .semibold, lineHeightMultiple: 24.5 / 17.5)
    static let heading3 = ChatFont(size: 15.75, textStyle: .headline, weight: .semibold, lineHeightMultiple: 24.5 / 15.75)
    static let heading4 = ChatFont(size: 14, textStyle: .body, weight: .semibold, lineHeightMultiple: 1.5)

    // Surfaces.
    // Codex sidebar nav rows: `text-base`, 14px, line-height 1.5.
    static let sidebarRow = ChatFont(size: 14, textStyle: .body, lineHeightMultiple: 1.5)
    // Codex `text-conversation-title font-[510]`: 13px in the Electron window.
    static let sessionTitle = ChatFont(size: 13, textStyle: .headline, weight: .medium, lineHeightMultiple: 1.25 / 0.875)
    // Codex tool and command rows: chat size on a `chat + 8px` line.
    static let toolRow = ChatFont(size: 14, textStyle: .body, lineHeightMultiple: 22.0 / 14)
    // Codex composer: chat size on `--line-height-composer` (20px).
    static let composer = ChatFont(size: 14, textStyle: .body, lineHeightMultiple: 20.0 / 14)
    // Codex controls (`--control-font-size-md`, `--text-button-composer`):
    // 13px on an 18px line.
    static let control = ChatFont(size: 13, textStyle: .subheadline, lineHeightMultiple: 18.0 / 13)
    // Codex `text-heading-sm leading-6 font-semibold`: 18px on 24px, for a
    // screen's own title.
    static let screenTitle = ChatFont(size: 18, textStyle: .title2, weight: .semibold, lineHeightMultiple: 24.0 / 18)
}

private struct ChatFontModifier: ViewModifier {
    let token: ChatFont
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    func body(content: Content) -> some View {
        content
            .font(token.font(dynamicTypeSize))
            .lineSpacing(token.lineSpacing(dynamicTypeSize))
    }
}

extension View {
    /// Applies a typography token: its font and the line spacing that gives
    /// its line height.
    func chatFont(_ token: ChatFont) -> some View {
        modifier(ChatFontModifier(token: token))
    }
}

#if os(iOS)
private extension Font.TextStyle {
    var uiTextStyle: UIFont.TextStyle {
        switch self {
        case .largeTitle: return .largeTitle
        case .title: return .title1
        case .title2: return .title2
        case .title3: return .title3
        case .headline: return .headline
        case .subheadline: return .subheadline
        case .body: return .body
        case .callout: return .callout
        case .footnote: return .footnote
        case .caption: return .caption1
        case .caption2: return .caption2
        @unknown default: return .body
        }
    }
}
#endif

struct ChatPalette {
    let scheme: ColorScheme
    var style: ConversationStyle = .codex
    private func color(_ light: UInt32, _ dark: UInt32) -> Color {
        let value = scheme == .dark ? dark : light
        return Color(.sRGB, red: Double((value >> 16) & 255) / 255,
                     green: Double((value >> 8) & 255) / 255,
                     blue: Double(value & 255) / 255, opacity: 1)
    }
    var canvas: Color {
        switch style {
        case .codex: return color(0xffffff, 0x212121)
        case .claude: return color(0xfaf9f5, 0x141414)
        case .deepseek: return color(0xffffff, 0x151517)
        }
    }
    var surface: Color {
        switch style {
        case .codex: return color(0xf4f4f4, 0x303030)
        case .claude: return color(0xf0eee6, 0x212121)
        case .deepseek: return color(0xf5f6f7, 0x2c2c2e)
        }
    }
    var userSurface: Color {
        switch style {
        case .codex:
            #if os(iOS)
            return color(0xedf2ff, 0x253454)
            #else
            return surface
            #endif
        case .claude:
            return surface
        case .deepseek:
            return color(0xedf3fe, 0x2c2c2e)
        }
    }
    var userText: Color {
        switch style {
        case .codex:
            #if os(iOS)
            return color(0x3456c5, 0xb7caff)
            #else
            return text
            #endif
        case .claude, .deepseek:
            return text
        }
    }
    var action: Color {
        switch style {
        case .codex, .claude: return color(0x3d63ed, 0x6285ff)
        case .deepseek: return color(0x4176e6, 0x7aaaff)
        }
    }
    var composer: Color {
        switch style {
        case .codex:
            #if os(iOS)
            return color(0xfafafa, 0x303030)
            #else
            return surface
            #endif
        case .claude:
            return color(0xffffff, 0x212121)
        case .deepseek:
            return color(0xffffff, 0x2c2c2e)
        }
    }
    var text: Color {
        switch style {
        case .codex: return color(0x171717, 0xececec)
        case .claude: return color(0x30302e, 0xe8e6df)
        case .deepseek: return color(0x0f1115, 0xf9fafb)
        }
    }
    var secondary: Color {
        switch style {
        case .codex: return color(0x6b6b6b, 0xa3a3a3)
        case .claude: return color(0x73726c, 0x9d9c95)
        case .deepseek: return color(0x81858c, 0xadb2b8)
        }
    }
    var border: Color {
        switch style {
        case .codex: return color(0xe5e5e5, 0x424242)
        case .claude: return color(0xd7d4cb, 0x50504e)
        case .deepseek: return color(0xe6e6e6, 0x313133)
        }
    }
    var code: Color {
        switch style {
        case .codex: return color(0xf7f7f7, 0x171717)
        case .claude: return color(0xf0eee6, 0x1b1b1a)
        case .deepseek: return color(0xf9fafb, 0x1b1b1c)
        }
    }
    var link: Color {
        switch style {
        case .codex: return color(0x2563eb, 0x8ab4f8)
        case .claude: return color(0x956043, 0xdda382)
        case .deepseek: return color(0x4176e6, 0x7aaaff)
        }
    }
    var accent: Color {
        switch style {
        case .codex: return text
        case .claude: return color(0xb65d3d, 0xd48a6a)
        case .deepseek: return color(0x4176e6, 0x7aaaff)
        }
    }
}

struct ChatMarkdown: View {
    let text: String
    @Environment(\.colorScheme) private var scheme
    @Environment(\.conversationStyle) private var style
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.conversationRendering) private var rendering
    private var palette: ChatPalette { ChatPalette(scheme: scheme, style: style) }
    private var bodyFont: ChatFont { style.body }
    /// One body em in points, for Codex's em-based block margins.
    private var bodyEm: CGFloat { bodyFont.pointSize(dynamicTypeSize) }

    var body: some View {
        if rendering == .raw {
            RawMessageText(text: text)
        } else {
            Markdown(text)
                .markdownTheme(theme)
                .markdownImageProvider(ChatImageProvider())
                .markdownInlineImageProvider(ChatInlineImageProvider())
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
        }
    }

    private var theme: Theme {
        Theme.basic
            .text {
                FontFamily(style == .claude ? .custom("Georgia") : .system(.default))
                FontSize(bodyFont.pointSize(dynamicTypeSize))
                FontWeight(.regular)
                ForegroundColor(palette.text)
                BackgroundColor(nil)
            }
            .strong { FontWeight(.semibold) }
            .link { ForegroundColor(palette.link) }
            .code {
                FontFamilyVariant(.monospaced)
                // Codex `InlineCode`: 0.92em.
                FontSize(.em(0.92))
                BackgroundColor(palette.surface)
            }
            .paragraph { configuration in
                configuration.label
                    .fixedSize(horizontal: false, vertical: true)
                    .relativeLineSpacing(.em(bodyFont.lineSpacingEm(dynamicTypeSize)))
                    // Codex separates paragraphs by four quarter-ems (1em).
                    .markdownMargin(top: 0, bottom: style == .claude ? 16 : (style == .deepseek ? 14 : bodyEm))
            }
            .heading1 { configuration in
                heading(configuration, .heading1, top: 1, bottom: 0.5)
            }
            .heading2 { configuration in
                heading(configuration, .heading2, top: 1, bottom: 0.25)
            }
            .heading3 { configuration in
                heading(configuration, .heading3, top: 1, bottom: 0.25)
            }
            .heading4 { configuration in
                heading(configuration, .heading4, top: 1, bottom: 0)
            }
            .codeBlock { configuration in
                ChatCodeBlock(configuration: configuration, palette: palette,
                              relativeSize: ChatFont.code.pointSize(dynamicTypeSize) / ChatFont.body.pointSize(dynamicTypeSize))
                    // Codex `CodeBlock`: five quarter-ems above and below.
                    .markdownMargin(top: bodyEm * 1.25, bottom: bodyEm * 1.25)
            }
            .blockquote { configuration in
                HStack(spacing: 12) {
                    RoundedRectangle(cornerRadius: 2).fill(palette.border).frame(width: 3)
                    configuration.label.markdownTextStyle { ForegroundColor(palette.secondary) }
                }
                .fixedSize(horizontal: false, vertical: true)
                .markdownMargin(top: 4, bottom: 12)
            }
            .table { configuration in
                configuration.label
                    // Codex tables use the small markdown size (0.875em).
                    .markdownTextStyle { FontSize(.em(0.875)) }
                    .markdownTableBorderStyle(.init(color: palette.border))
                    .markdownTableBackgroundStyle(.alternatingRows(.clear, palette.surface))
                    .markdownMargin(top: 4, bottom: 12)
            }
    }
}

extension ChatMarkdown {
    /// A Codex heading: the token's size and weight relative to the body, its
    /// line height, and margins in body ems.
    fileprivate func heading(_ configuration: BlockConfiguration, _ token: ChatFont,
                             top: CGFloat, bottom: CGFloat) -> some View {
        let em = token.size / ChatFont.body.size
        // The heading renders at `em` body sizes, so its spacing is measured
        // against that size rather than the token's iOS text style.
        let size = bodyEm * em
        let natural = ChatFont.naturalLineHeight(size, design: token.design)
        let lineSpacing = max(0, size * token.lineHeightMultiple - natural) / size
        return configuration.label
            .relativeLineSpacing(.em(lineSpacing))
            .markdownTextStyle { FontSize(.em(em)); FontWeight(token.weight) }
            .markdownMargin(top: bodyEm * top, bottom: bodyEm * bottom)
    }
}

// Keep the action outside the horizontal scroll view so it stays at the
// visible top-right edge. Copy MarkdownUI's complete source, never the label.
private struct ChatCodeBlock: View {
    let configuration: CodeBlockConfiguration
    let palette: ChatPalette
    /// The code token's size over the body's (Codex: 12px under 14px).
    let relativeSize: CGFloat
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var copyFeedback: UUID?

    private var buttonSize: CGFloat {
        #if os(iOS)
        44
        #else
        28
        #endif
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Spacer(minLength: 0)
                Button {
                    copyToPasteboard(configuration.content)
                    copyFeedback = UUID()
                } label: {
                    Label(copyFeedback == nil ? "Copy" : "Copied",
                          systemImage: copyFeedback == nil ? "doc.on.doc" : "checkmark")
                        .labelStyle(.iconOnly)
                        .font(.system(size: 14))
                        .frame(width: buttonSize, height: buttonSize)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .foregroundStyle(palette.secondary)
                .help(copyFeedback == nil ? "Copy code" : "Copied")
                .accessibilityIdentifier("code-block-copy")
            }
            .padding(.top, 4)
            .padding(.trailing, 4)
            ScrollView(.horizontal) {
                configuration.label
                    .markdownTextStyle {
                        FontFamilyVariant(.monospaced)
                        FontSize(.em(relativeSize))
                        BackgroundColor(nil)
                    }
                    .relativeLineSpacing(.em(ChatFont.code.lineSpacingEm(dynamicTypeSize)))
                    .padding(.horizontal, 14)
                    .padding(.bottom, 14)
            }
        }
        .background(palette.code, in: RoundedRectangle(cornerRadius: 12))
        .task(id: copyFeedback) {
            guard copyFeedback != nil else { return }
            do { try await Task.sleep(for: .seconds(2)) }
            catch { return }
            copyFeedback = nil
        }
        .onChange(of: configuration.content) { copyFeedback = nil }
    }
}

#endif
