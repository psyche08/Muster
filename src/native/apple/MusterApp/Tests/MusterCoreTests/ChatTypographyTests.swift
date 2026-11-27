// The Agent-session typography tokens keep Codex desktop's default values on
// macOS (ADR 0342). Each expectation names the Codex CSS it comes from.
#if canImport(SwiftUI) && os(macOS)
import SwiftUI
import XCTest
@testable import MusterUI

final class ChatTypographyTests: XCTestCase {
    private func assertToken(_ token: ChatFont, size: CGFloat, lineHeight: CGFloat,
                             weight: Font.Weight = .regular, design: Font.Design = .default,
                             file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertEqual(token.pointSize(), size, accuracy: 0.001, file: file, line: line)
        XCTAssertEqual(token.size * token.lineHeightMultiple, lineHeight, accuracy: 0.01, file: file, line: line)
        XCTAssertEqual(token.weight, weight, file: file, line: line)
        XCTAssertEqual(token.design, design, file: file, line: line)
    }

    func testTextRolesMatchCodexDesktopDefaults() {
        // `text-size-chat leading-relaxed`: the 14px UI size at 1.625.
        assertToken(.body, size: 14, lineHeight: 22.75)
        // `text-size-chat-sm` / `text-sm`: 13px at 1.25/0.875.
        assertToken(.secondary, size: 13, lineHeight: 18.571)
        // `text-xs`: 12px at 1/0.75.
        assertToken(.caption, size: 12, lineHeight: 16)
        assertToken(.badge, size: 11, lineHeight: 14)
        assertToken(.micro, size: 10, lineHeight: 10)
    }

    func testCodeRolesMatchCodexDesktopDefaults() {
        // `text-size-code` and `--diffs-font-size` 12px, `--diffs-line-height` 1.8.
        assertToken(.code, size: 12, lineHeight: 21.6, design: .monospaced)
        // `text-size-code-sm leading-5`.
        assertToken(.codeSmall, size: 11, lineHeight: 20, design: .monospaced)
    }

    func testSurfaceRolesMatchCodexDesktopDefaults() {
        assertToken(.sidebarRow, size: 14, lineHeight: 21)
        // `text-conversation-title font-[510]` is 13px in the Electron window.
        assertToken(.sessionTitle, size: 13, lineHeight: 18.571, weight: .medium)
        // Command rows: `calc(var(--codex-chat-font-size) + 8px)`.
        assertToken(.toolRow, size: 14, lineHeight: 22)
        // `--line-height-composer: calc(var(--spacing) * 5)`.
        assertToken(.composer, size: 14, lineHeight: 20)
        assertToken(.control, size: 13, lineHeight: 18)
        assertToken(.screenTitle, size: 18, lineHeight: 24, weight: .semibold)
    }

    func testMarkdownHeadingsAreCodexMultiplesOfTheBody() {
        // `Heading`: 1.5, 1.25, 1.125 and 1em on 8, 7, 7 and 6 quarter-ems.
        let quarter = ChatFont.body.size / 4
        assertToken(.heading1, size: 21, lineHeight: quarter * 8, weight: .semibold)
        assertToken(.heading2, size: 17.5, lineHeight: quarter * 7, weight: .semibold)
        assertToken(.heading3, size: 15.75, lineHeight: quarter * 7, weight: .semibold)
        assertToken(.heading4, size: 14, lineHeight: quarter * 6, weight: .semibold)
    }

    func testLineSpacingTurnsTheNaturalLineIntoTheTokenLine() {
        let token = ChatFont.body
        let natural = ChatFont.naturalLineHeight(token.pointSize(), design: token.design)
        XCTAssertEqual(natural + token.lineSpacing(), 22.75, accuracy: 0.01)
        XCTAssertEqual(token.lineSpacingEm() * token.pointSize(), token.lineSpacing(), accuracy: 0.001)
        // A line height below the font's own never turns into negative spacing.
        XCTAssertEqual(ChatFont.micro.lineSpacing(), 0)
    }

    func testConversationStylesKeepTheirDocumentedDeltas() {
        XCTAssertEqual(ConversationStyle.codex.body, .body)
        XCTAssertEqual(ConversationStyle.claude.body.pointSize(), 15.75, accuracy: 0.001)
        XCTAssertEqual(ConversationStyle.claude.composer.pointSize(), 15.75, accuracy: 0.001)
        XCTAssertEqual(ConversationStyle.deepseek.body.lineHeightMultiple, 1.5)
        XCTAssertEqual(ConversationStyle.deepseek.composer, .composer)
    }
}
#endif
