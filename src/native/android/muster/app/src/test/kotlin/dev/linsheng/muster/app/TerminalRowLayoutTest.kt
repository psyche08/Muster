package dev.linsheng.muster.app

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Test

/** Rows placed by the core's cell widths (ADR 0376), as the Apple shell's TerminalRowLayout tests them. */
class TerminalRowLayoutTest {
    private fun layout(text: String, vararg widths: Int) = TerminalRowLayout(text, ByteArray(widths.size) { widths[it].toByte() })
    private fun columns(row: TerminalRowLayout) = (0 until row.count).map { row.column(it) }
    private val plain = { _: Int -> -1 }

    @Test fun wideCharactersTakeTwoCellsAndMarksShareTheirBase() {
        val row = layout("中áb", 2, 1, 0, 1)
        assertEquals(4, row.count)
        assertEquals(listOf(0, 2, 2, 3), columns(row))
        assertEquals(4, row.cells)
        assertEquals(6, row.column(6))
        assertEquals(2, row.width(0))
        assertEquals(1, row.width(2))
        assertEquals(1, row.width(9))
    }

    @Test fun rowsWithoutWidthsTakeOneCellPerCharacter() {
        assertEquals(listOf(0, 1), columns(layout("中a")))
        assertEquals(2, layout("a✓").cells)
        // Missing trailing widths count as one cell each.
        assertEquals(listOf(0, 2, 3), columns(layout("中ab", 2)))
    }

    @Test fun charactersOutsideTheBasicPlaneAreOneCharacterOfTwoUtf16Units() {
        val row = layout("a🙂b", 1, 2, 1)
        assertEquals(3, row.count)
        assertEquals(listOf(0, 1, 3), columns(row))
        assertEquals(listOf(0, 1, 3, 4), (0..3).map { row.offset(it) })
        assertEquals("🙂", row.text.substring(row.offset(1), row.offset(2)))
    }

    @Test fun piecesJoinPlainCellsAndKeepWideCharactersAndMarksApart() {
        val row = layout("ab中cdéf", 1, 1, 2, 1, 1, 1, 0, 1)
        val pieces = row.pieces(80, plain)
        assertEquals(
            listOf(
                TerminalPiece(0, 2, 0, 2, 0, 2),  // "ab"
                TerminalPiece(2, 3, 2, 3, 2, 2),  // 中, over two cells
                TerminalPiece(3, 5, 3, 5, 4, 2),  // "cd"
                TerminalPiece(5, 7, 5, 7, 6, 1),  // e with its mark
                TerminalPiece(7, 8, 7, 8, 7, 1),  // "f", not joined to a cluster
            ),
            pieces,
        )
        assertEquals("é", row.text.substring(pieces[3].from, pieces[3].to))
    }

    @Test fun piecesSplitOnStyleAndUseUtf16Offsets() {
        val row = layout("🙂ab🙂c", 2, 1, 1, 2, 1)
        val runs = TerminalRowLayout.unitRuns(listOf(2, 3), 10)
        val pieces = row.pieces(80) { if (it < runs.size) runs[it] else -1 }
        assertEquals(
            listOf(
                TerminalPiece(0, 1, 0, 2, 0, 2),
                TerminalPiece(1, 2, 2, 3, 2, 1),  // a: run 0
                TerminalPiece(2, 3, 3, 4, 3, 1),  // b: run 1
                TerminalPiece(3, 4, 4, 6, 4, 2),
                TerminalPiece(4, 5, 6, 7, 6, 1),
            ),
            pieces,
        )
    }

    @Test fun piecesStopAtTheLastColumn() {
        val row = layout("ab中cd", 1, 1, 2, 1, 1)
        assertEquals(listOf(TerminalPiece(0, 2, 0, 2, 0, 2)), row.pieces(2, plain))
        assertEquals(TerminalPiece(2, 3, 2, 3, 2, 2), row.pieces(3, plain).last())
        assertEquals(TerminalPiece(3, 4, 3, 4, 4, 1), row.pieces(5, plain).last())
    }

    @Test fun styleUnitsPastTheTextAreBlankCells() {
        assertArrayEquals(intArrayOf(0, 0, 1, 1, 1), TerminalRowLayout.unitRuns(listOf(2, 3), 6))
        assertArrayEquals(intArrayOf(0, 0, 1), TerminalRowLayout.unitRuns(listOf(2, 3), 3))
        assertArrayEquals(intArrayOf(0, 0, 2), TerminalRowLayout.unitRuns(listOf(2, 0, 4), 3))
        // A bogus grid width never sizes the table: the runs do.
        assertEquals(131070, TerminalRowLayout.unitRuns(listOf(65535, 65535), Int.MAX_VALUE).size)
        val row = layout("中", 2)
        assertEquals(listOf(2, 3, 4), (1..3).map { row.column(it) })
    }

    @Test fun cursorCountsCharactersAndStaysInTheGrid() {
        val row = layout("中áb", 2, 1, 0, 1)
        assertEquals(TerminalCursor(0, 2), row.cursor(0, 80))
        assertEquals(TerminalCursor(2, 1), row.cursor(1, 80))
        assertEquals(TerminalCursor(3, 1), row.cursor(3, 80))
        assertEquals("just past the text", TerminalCursor(4, 1), row.cursor(4, 80))
        assertEquals(TerminalCursor(6, 1), row.cursor(6, 80))
        assertEquals(TerminalCursor(9, 1), row.cursor(40, 10))
        assertEquals(TerminalCursor(9, 1), row.cursor(Int.MAX_VALUE, 10))
        assertEquals(TerminalCursor(0, 2), row.cursor(-1, 10))
        assertEquals(TerminalCursor(8, 2), layout("abcdefgh中", 1, 1, 1, 1, 1, 1, 1, 1, 2).cursor(8, 10))
        assertEquals(TerminalCursor(7, 2), layout("abcdefgh中", 1, 1, 1, 1, 1, 1, 1, 1, 2).cursor(8, 9))
        assertEquals(TerminalCursor(5, 1), TerminalRowLayout("", ByteArray(0)).cursor(5, 80))
        // A cursor past a full row that ends in a wide character covers it.
        assertEquals(TerminalCursor(2, 2), layout("ab中", 1, 1, 2).cursor(3, 4))
    }
}
