#if os(macOS)
import AppKit
import SwiftUI
import XCTest
@testable import MusterUI

@MainActor
final class ComposerReturnKeyTests: XCTestCase {
    func testImagePastePrefersPNGAndLeavesTextAlone() throws {
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        board.setString("text", forType: .string)
        XCTAssertNil(ConversationKeys.image(on: board))
        let bitmap = try XCTUnwrap(NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 1, pixelsHigh: 1,
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
            bytesPerRow: 4, bitsPerPixel: 32))
        let png = try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
        board.setData(png, forType: .png)
        XCTAssertEqual(ConversationKeys.image(on: board), png)
    }

    func testHomeEndAndExtendedSelection() {
        let editor = NSTextView(frame: NSRect(x: 0, y: 0, width: 400, height: 140))
        editor.string = "first\nsecond\nlast"
        editor.setSelectedRange(NSRange(location: 9, length: 0))
        XCTAssertTrue(ConversationKeys.move(115, flags: [], editor: editor))
        XCTAssertEqual(editor.selectedRange().location, 6)
        XCTAssertTrue(ConversationKeys.move(119, flags: .shift, editor: editor))
        XCTAssertEqual(editor.selectedRange(), NSRange(location: 6, length: 6))
        XCTAssertTrue(ConversationKeys.move(119, flags: .command, editor: editor))
        XCTAssertEqual(editor.selectedRange().location, 17)
        XCTAssertFalse(ConversationKeys.move(115, flags: .option, editor: editor))
    }

    func testShiftReturnReplacesSelectionWithNativeNewlineWithoutSending() {
        let editor = NSTextView()
        editor.isFieldEditor = true
        editor.string = "before selected after"
        editor.setSelectedRange(NSRange(location: 7, length: 8))
        var sends = 0
        XCTAssertEqual(ComposerReturnKey.handle(.shift, editor: editor) { sends += 1 }, .handled)
        XCTAssertEqual(editor.string, "before \n after")
        XCTAssertEqual(editor.selectedRange(), NSRange(location: 8, length: 0))
        XCTAssertEqual(sends, 0)
    }

    func testPlainReturnSendsOnceWithoutEditingAndLeavesOtherShortcutsNative() {
        let editor = NSTextView()
        editor.string = "a draft"
        editor.setSelectedRange(NSRange(location: 2, length: 3))
        var sends = 0
        XCTAssertEqual(ComposerReturnKey.handle([], editor: editor) { sends += 1 }, .handled)
        XCTAssertEqual(sends, 1)
        XCTAssertEqual(editor.string, "a draft")
        XCTAssertEqual(editor.selectedRange(), NSRange(location: 2, length: 3))
        for modifiers: EventModifiers in [.command, .option, .control, [.command, .shift]] {
            XCTAssertEqual(ComposerReturnKey.handle(modifiers, editor: editor) { sends += 1 }, .ignored)
        }
        XCTAssertEqual(sends, 1)
    }

    func testMarkedTextRetainsReturnForInputMethodConfirmation() {
        let editor = NSTextView()
        editor.setMarkedText("zhong", selectedRange: NSRange(location: 5, length: 0),
                             replacementRange: NSRange(location: NSNotFound, length: 0))
        XCTAssertTrue(editor.hasMarkedText())
        var sends = 0
        for modifiers: EventModifiers in [[], .shift] {
            XCTAssertEqual(ComposerReturnKey.handle(modifiers, editor: editor) { sends += 1 }, .ignored)
        }
        XCTAssertTrue(editor.hasMarkedText())
        XCTAssertEqual(editor.string, "zhong")
        XCTAssertEqual(sends, 0)
    }
}
#endif
