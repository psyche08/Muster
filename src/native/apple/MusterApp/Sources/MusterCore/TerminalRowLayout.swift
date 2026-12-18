import Foundation

/// One row the core sent, placed on the grid (ADR 0015). The core counts a
/// row's text, its style runs and the cursor in characters (Unicode
/// scalars), and says in `cell_widths` how many cells each one takes: two
/// for a wide character, none for a mark drawn with the character before it.
/// Units past the text are blank cells of one column each. A row with no
/// widths (every row from a core before archived ADR 0376) takes one cell per
/// character, as released clients draw it.
public struct TerminalRowLayout: Sendable {
    /// The row's characters, as the core counts them.
    public let scalars: [Unicode.Scalar]
    /// The cells each character takes: 0, 1 or 2.
    public let widths: [Int]
    /// The column each character starts at; a mark shares its base's.
    public let columns: [Int]
    /// The cells the text takes.
    public let cells: Int

    public init(_ line: Muster_V1_TerminalLine) {
        self.init(text: line.text, cellWidths: [UInt8](line.cellWidths))
    }

    public init(text: String, cellWidths: [UInt8]) {
        let scalars = Array(text.unicodeScalars)
        let widths = scalars.indices.map { index in
            index < cellWidths.count ? min(Int(cellWidths[index]), 2) : 1
        }
        var columns: [Int] = []
        columns.reserveCapacity(scalars.count)
        var column = 0
        for (index, width) in widths.enumerated() {
            columns.append(width == 0 && index > 0 ? columns[index - 1] : column)
            column += width
        }
        self.scalars = scalars
        self.widths = widths
        self.columns = columns
        cells = column
    }

    /// The column of character `index`; past the text, each is a blank cell.
    public func column(ofCharacter index: Int) -> Int {
        index < columns.count ? columns[index] : cells + (index - scalars.count)
    }

    /// The cells character `index` takes (one past the text).
    public func width(ofCharacter index: Int) -> Int {
        index < widths.count ? max(widths[index], 1) : 1
    }

    /// The character whose cells hold `column` (for a mark, its base); past
    /// the text, the blank there.
    public func character(atColumn column: Int) -> Int {
        for index in scalars.indices where widths[index] > 0 || index == 0 {
            if column >= columns[index], column < columns[index] + max(widths[index], 1) {
                return index
            }
        }
        return scalars.count + max(column - cells, 0)
    }

    /// The columns a grid the client cannot resize needs. `cols` may count
    /// the widest row's characters, for clients that draw one character per
    /// column (ADR 0015); a client that draws by cell needs only the cells:
    /// the widest row's text and styled blanks, and the cursor's cell.
    public static func gridColumns(
        _ lines: [Muster_V1_TerminalLine], cols: Int, cursor: (x: Int, y: Int)?
    ) -> Int {
        var characters = 0, cells = 0
        for line in lines {
            let layout = TerminalRowLayout(line)
            let units = TerminalStyleRun.decode(line.styles).reduce(0) { $0 + $1.length }
            let blanks = max(units - layout.scalars.count, 0)
            characters = max(characters, layout.scalars.count + blanks)
            cells = max(cells, layout.cells + blanks)
            if let cursor, cursor.y == Int(line.index) {
                characters = max(characters, cursor.x + 1)
                cells = max(cells, layout.column(ofCharacter: cursor.x) + layout.width(ofCharacter: cursor.x))
            }
        }
        if characters > cells, cols == characters { return max(cells, 1) }
        return max(cols, 1)
    }

    /// The characters a selection of `range` columns covers, with the marks
    /// on them; a wide character counts when either of its cells is selected.
    public func text(inColumns range: Range<Int>) -> String {
        var view = String.UnicodeScalarView()
        var baseCells = 1
        for index in scalars.indices {
            // A mark covers the cells of the character it is drawn on.
            if widths[index] > 0 || index == 0 { baseCells = max(widths[index], 1) }
            let start = columns[index]
            if start < range.upperBound, start + baseCells > range.lowerBound {
                view.append(scalars[index])
            }
        }
        return String(view)
    }
}
