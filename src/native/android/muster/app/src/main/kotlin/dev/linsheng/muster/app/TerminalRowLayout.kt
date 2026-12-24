package dev.linsheng.muster.app

import kotlin.math.max
import kotlin.math.min

/**
 * One row the core sent, placed on the grid (ADR 0015). The core counts a
 * row's text, its style runs and the cursor in characters (Unicode scalars,
 * not UTF-16 units), and says in `cell_widths` how many cells each one takes:
 * two for a wide character, none for a mark drawn with the character before
 * it. Units past the text are blank cells of one column each. A row with no
 * widths (every row from a core before archived ADR 0376) takes one cell per character.
 * The same layout as the Apple shell's `TerminalRowLayout`.
 */
class TerminalRowLayout(val text: String, cellWidths: ByteArray) {
    /** The row's characters, as the core counts them. */
    val count: Int
    /** The UTF-16 offset of each character in [text], then the text's length. */
    private val offsets: IntArray
    /** The cells each character takes: 0, 1 or 2. */
    private val widths: IntArray
    /** The column each character starts at; a mark shares its base's. */
    private val columns: IntArray
    /** The cells the text takes. */
    val cells: Int

    init {
        val n = text.codePointCount(0, text.length)
        val offsets = IntArray(n + 1)
        val widths = IntArray(n)
        val columns = IntArray(n)
        var offset = 0
        var column = 0
        for (index in 0 until n) {
            offsets[index] = offset
            offset += Character.charCount(text.codePointAt(offset))
            val width = if (index < cellWidths.size) min(cellWidths[index].toInt() and 0xff, 2) else 1
            widths[index] = width
            columns[index] = if (width == 0 && index > 0) columns[index - 1] else column
            column += width
        }
        offsets[n] = text.length
        count = n
        this.offsets = offsets
        this.widths = widths
        this.columns = columns
        cells = column
    }

    /** The column of character [index]; past the text, each is a blank cell. */
    fun column(index: Int): Int = if (index < count) columns[index] else cells + (index - count)

    /** The cells character [index] takes (one past the text, at least one for a mark). */
    fun width(index: Int): Int = if (index < count) max(widths[index], 1) else 1

    /** The UTF-16 offset in [text] where character [index] starts. */
    fun offset(index: Int): Int = offsets[min(max(index, 0), count)]

    /**
     * What to draw for this row's text, left to right, stopping at the first
     * character at or past column [cols]. One-cell characters next to each
     * other with the same style (`style` of their index) share a piece; a
     * wide character, or one with marks, is a piece of its own, so a glyph
     * wider or narrower than its cells never moves the characters after it.
     */
    fun pieces(cols: Int, style: (Int) -> Int): List<TerminalPiece> {
        val pieces = ArrayList<TerminalPiece>()
        // The open run of one-cell characters, added once it closes.
        var runFirst = -1
        var runEnd = 0
        var runColumn = 0
        var runCells = 0
        fun close() {
            if (runFirst < 0) return
            pieces.add(TerminalPiece(runFirst, runEnd, offsets[runFirst], offsets[runEnd], runColumn, runCells))
            runFirst = -1
        }
        var index = 0
        while (index < count) {
            val column = columns[index]
            if (column >= cols) break
            var end = index + 1
            while (end < count && widths[end] == 0) end++
            val width = max(widths[index], 1)
            val plain = width == 1 && end == index + 1
            if (plain && runFirst >= 0 && runColumn + runCells == column && style(runFirst) == style(index)) {
                runEnd = end
                runCells += 1
            } else {
                close()
                if (plain) {
                    runFirst = index
                    runEnd = end
                    runColumn = column
                    runCells = 1
                } else {
                    pieces.add(TerminalPiece(index, end, offsets[index], offsets[end], column, width))
                }
            }
            index = end
        }
        close()
        return pieces
    }

    /** The character whose cells hold [column] (for a mark, its base); past the text, the blank there. */
    fun characterAt(column: Int): Int {
        for (index in 0 until count) {
            if (widths[index] == 0 && index > 0) continue
            if (column >= columns[index] && column < columns[index] + max(widths[index], 1)) return index
        }
        return count + max(column - cells, 0)
    }

    /**
     * Where the cursor on character [index] is drawn, kept inside a grid of
     * [cols] columns: a cursor on a wide character covers both its cells.
     */
    fun cursor(index: Int, cols: Int): TerminalCursor {
        val grid = max(cols, 1)
        var at = min(max(index, 0), count + grid)
        // Past the grid, the cursor stands on the character drawn in the last
        // cells, covering all of them (both halves of a wide one).
        if (column(at) + width(at) > grid) at = characterAt(grid - 1)
        val cells = min(width(at), grid)
        return TerminalCursor(max(min(column(at), grid - cells), 0), cells)
    }

    companion object {
        /**
         * The style run each unit of a row uses (the row's characters, then
         * its blank cells): the index into [lengths], for at most [limit]
         * units and no further than the runs reach; any later unit has none.
         */
        fun unitRuns(lengths: List<Int>, limit: Int): IntArray {
            val total = lengths.fold(0L) { sum, length -> sum + max(length, 0) }
            val units = IntArray(min(max(limit, 0).toLong(), total).toInt())
            var unit = 0
            for ((run, length) in lengths.withIndex()) {
                val end = min(unit + max(length, 0), units.size)
                for (i in unit until end) units[i] = run
                unit = end
                if (unit >= units.size) break
            }
            return units
        }
    }
}

/**
 * Characters [first, last) of a row (a character and the marks drawn on it,
 * or a run of one-cell characters), drawn from [column] over [cells] cells;
 * [from] and [to] are their UTF-16 offsets in the row's text. They take the
 * style of character [first].
 */
data class TerminalPiece(val first: Int, val last: Int, val from: Int, val to: Int, val column: Int, val cells: Int)

/** The cursor's first column and the cells it covers. */
data class TerminalCursor(val column: Int, val cells: Int)
