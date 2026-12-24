// Copying from the terminal grid: the selected cells of the rows the core
// sent, in reading order whichever way the selection was dragged.
import XCTest
@testable import MusterCore

final class TerminalSelectionTests: XCTestCase {
    private func line(_ index: UInt32, _ text: String, widths: [UInt8] = []) -> Muster_V1_TerminalLine {
        Muster_V1_TerminalLine.with { $0.index = index; $0.text = text; $0.cellWidths = Data(widths) }
    }

    private var lines: [Muster_V1_TerminalLine] {
        [line(0, "$ ls -la   "), line(1, "total 8"), line(3, "README.md  src")]
    }

    func testOneRowSelectsItsColumns() {
        var selection = TerminalSelection(at: TerminalCell(row: 0, col: 2))
        selection.head = TerminalCell(row: 0, col: 3)
        XCTAssertEqual(selection.text(in: lines, columns: 80), "ls")
    }

    func testRowsAreJoinedTrimmedAndMissingRowsAreEmpty() {
        var selection = TerminalSelection(at: TerminalCell(row: 3, col: 5))
        selection.head = TerminalCell(row: 0, col: 2)  // dragged upwards
        XCTAssertEqual(selection.start, TerminalCell(row: 0, col: 2))
        XCTAssertEqual(selection.text(in: lines, columns: 80), "ls -la\ntotal 8\n\nREADME")
    }

    func testColumnsBeyondTheTextAndHighlightRanges() {
        var selection = TerminalSelection(at: TerminalCell(row: 1, col: 40))
        selection.head = TerminalCell(row: 1, col: 60)
        XCTAssertEqual(selection.text(in: lines, columns: 80), "")
        XCTAssertEqual(selection.columns(inRow: 1, columns: 80), 40..<61)
        XCTAssertNil(selection.columns(inRow: 2, columns: 80))
        selection.head = TerminalCell(row: 2, col: 0)
        XCTAssertEqual(selection.columns(inRow: 1, columns: 80), 40..<80)
        XCTAssertEqual(selection.columns(inRow: 2, columns: 80), 0..<1)
        XCTAssertFalse(selection.isEmpty)
        XCTAssertTrue(TerminalSelection(at: TerminalCell(row: 0, col: 0)).isEmpty)
    }

    func testWideCharactersAreSelectedByTheirCells() {
        let wide = line(0, "日本語 ok", widths: [2, 2, 2, 1, 1, 1])
        var selection = TerminalSelection(at: TerminalCell(row: 0, col: 0))
        selection.head = TerminalCell(row: 0, col: 2)
        XCTAssertEqual(selection.text(in: [wide], columns: 80), "日本", "a selected half takes the whole character")
        selection = TerminalSelection(at: TerminalCell(row: 0, col: 5))
        selection.head = TerminalCell(row: 0, col: 8)
        XCTAssertEqual(selection.text(in: [wide], columns: 80), "語 ok")
    }

    func testAMarkGoesWithTheCharacterItIsDrawnOn() {
        let marked = line(0, "cafe\u{301}!", widths: [1, 1, 1, 1, 0, 1])
        var selection = TerminalSelection(at: TerminalCell(row: 0, col: 3))
        selection.head = TerminalCell(row: 0, col: 4)
        XCTAssertEqual(selection.text(in: [marked], columns: 80), "e\u{301}!")
    }

    func testRowLayoutPlacesCharactersAndTheCursor() {
        let layout = TerminalRowLayout(text: "中a\u{301}b", cellWidths: [2, 1, 0, 1])
        XCTAssertEqual(layout.columns, [0, 2, 2, 3])
        XCTAssertEqual(layout.cells, 4)
        XCTAssertEqual(layout.column(ofCharacter: 3), 3)
        XCTAssertEqual(layout.column(ofCharacter: 6), 6, "past the text each character is one blank cell")
        XCTAssertEqual(layout.width(ofCharacter: 0), 2)
        // No widths (a core from before archived ADR 0376): one cell per character.
        XCTAssertEqual(TerminalRowLayout(text: "中a", cellWidths: []).columns, [0, 1])
        XCTAssertEqual(TerminalRowLayout(text: "a✓", cellWidths: []).cells, 2)
    }

    func testAColumnNamesTheCharacterDrawnThere() {
        let layout = TerminalRowLayout(text: "中e\u{0301}x", cellWidths: [2, 1, 0, 1])
        XCTAssertEqual(layout.character(atColumn: 0), 0)
        XCTAssertEqual(layout.character(atColumn: 1), 0, "the right half")
        XCTAssertEqual(layout.character(atColumn: 2), 1, "the mark's base")
        XCTAssertEqual(layout.character(atColumn: 3), 3)
        XCTAssertEqual(layout.character(atColumn: 6), 6, "a blank past the text")
    }

    func testAGridDrawnByCellNeedsOnlyItsCells() {
        // Three decomposed accents: 6 characters in 3 cells. The core sends
        // cols = 6 for clients that draw one character per column.
        let marks = line(0, "e\u{0301}e\u{0301}e\u{0301}", widths: [1, 0, 1, 0, 1, 0])
        XCTAssertEqual(TerminalRowLayout.gridColumns([marks], cols: 6, cursor: nil), 3)
        // A wider grid (an iTerm2 window) is kept.
        XCTAssertEqual(TerminalRowLayout.gridColumns([marks], cols: 80, cursor: nil), 80)
        // The cursor's cell counts (Ghostty puts it after the last row).
        XCTAssertEqual(TerminalRowLayout.gridColumns([marks], cols: 7, cursor: (6, 0)), 4)
        // A core that sends no widths is taken at its word.
        XCTAssertEqual(TerminalRowLayout.gridColumns([line(0, "abc")], cols: 3, cursor: nil), 3)
    }

    func testSelectingTheRightHalfKeepsTheMarksOfTheCharacter() {
        let emoji = line(0, "\u{2764}\u{FE0F}x", widths: [2, 0, 1])
        var selection = TerminalSelection(at: TerminalCell(row: 0, col: 1))
        selection.head = TerminalCell(row: 0, col: 2)
        XCTAssertEqual(selection.text(in: [emoji], columns: 80), "\u{2764}\u{FE0F}x")
    }
}
