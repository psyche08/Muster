import Foundation

/// One row the core sent, placed on the grid (ADR 0376). The core counts a
/// row's text, its style runs and the cursor in characters (Unicode
/// scalars), and says in `cell_widths` how many cells each one takes: two
/// for a wide character, none for a mark drawn with the character before it.
/// Units past the text are blank cells of one column each.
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
            if cellWidths.isEmpty { return Self.legacyWidth(scalars[index]) }
            return index < cellWidths.count ? min(Int(cellWidths[index]), 2) : 1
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

    /// The characters a selection of `range` columns covers, with any mark
    /// on them; a wide character counts when either of its cells is selected.
    public func text(inColumns range: Range<Int>) -> String {
        var view = String.UnicodeScalarView()
        for index in scalars.indices {
            let start = columns[index]
            if start < range.upperBound, start + max(widths[index], 1) > range.lowerBound {
                view.append(scalars[index])
            }
        }
        return String(view)
    }

    /// A core from before ADR 0376 sends no widths but omits the right half of
    /// a wide character from the text. These CJK ranges are within the
    /// core's own wide table, so a newer core that sends no widths (every
    /// character takes one cell) never has a character this calls wide.
    static func legacyWidth(_ scalar: Unicode.Scalar) -> Int {
        switch scalar.value {
        case 0x1100...0x115F, 0x2E80...0x303E, 0x3041...0x33FF, 0x3400...0x4DBF,
             0x4E00...0x9FFF, 0xA000...0xA4CF, 0xAC00...0xD7A3, 0xF900...0xFAFF,
             0xFE30...0xFE4F, 0xFF00...0xFF60, 0xFFE0...0xFFE6, 0x20000...0x2FFFD,
             0x30000...0x3FFFD:
            return 2
        default:
            return 1
        }
    }
}
