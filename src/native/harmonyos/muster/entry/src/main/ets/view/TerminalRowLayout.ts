// One terminal row the core sent, placed on the grid (ADR 0015). The core
// counts a row's text, its style runs and the cursor in characters (Unicode
// scalars, not UTF-16 units), and says in `cell_widths` how many cells each
// one takes: two for a wide character, none for a mark drawn with the
// character before it. Units past the text are blank cells of one column
// each. A row with no widths (every row from a core before archived ADR 0376) takes
// one cell per character. The same layout as the Apple shell's
// TerminalRowLayout.

/**
 * Characters [first, last) of a row (a character and the marks drawn on it,
 * or a run of one-cell characters), drawn from `column` over `cells` cells;
 * `from` and `to` are their UTF-16 offsets in the row's text. They take the
 * style of character `first`.
 */
export class TerminalPiece {
  first: number;
  last: number;
  from: number;
  to: number;
  column: number;
  cells: number;

  constructor(first: number, last: number, from: number, to: number, column: number, cells: number) {
    this.first = first;
    this.last = last;
    this.from = from;
    this.to = to;
    this.column = column;
    this.cells = cells;
  }
}

/** The cursor's first column and the cells it covers. */
export class TerminalCursor {
  column: number;
  cells: number;

  constructor(column: number, cells: number) {
    this.column = column;
    this.cells = cells;
  }
}

export class TerminalRowLayout {
  readonly text: string;
  /** The row's characters, as the core counts them. */
  readonly count: number;
  /** The cells the text takes. */
  readonly cells: number;
  /** The UTF-16 offset of each character in `text`, then the text's length. */
  private readonly offsets: number[];
  /** The cells each character takes: 0, 1 or 2. */
  private readonly widths: number[];
  /** The column each character starts at; a mark shares its base's. */
  private readonly columns: number[];

  constructor(text: string, cellWidths: Uint8Array | null | undefined) {
    const widthsIn: Uint8Array = cellWidths ?? new Uint8Array(0);
    const offsets: number[] = [];
    const widths: number[] = [];
    const columns: number[] = [];
    let offset = 0;
    let column = 0;
    while (offset < text.length) {
      const index = offsets.length;
      offsets.push(offset);
      const code = text.codePointAt(offset) ?? 0;
      offset += code > 0xffff ? 2 : 1;
      const width = index < widthsIn.length ? Math.min(widthsIn[index], 2) : 1;
      widths.push(width);
      columns.push(width === 0 && index > 0 ? columns[index - 1] : column);
      column += width;
    }
    offsets.push(text.length);
    this.text = text;
    this.count = widths.length;
    this.cells = column;
    this.offsets = offsets;
    this.widths = widths;
    this.columns = columns;
  }

  /** The column of character `index`; past the text, each is a blank cell. */
  column(index: number): number {
    return index < this.count ? this.columns[index] : this.cells + (index - this.count);
  }

  /** The cells character `index` takes (one past the text, at least one for a mark). */
  width(index: number): number {
    return index < this.count ? Math.max(this.widths[index], 1) : 1;
  }

  /** The UTF-16 offset in `text` where character `index` starts. */
  offset(index: number): number {
    return this.offsets[Math.min(Math.max(index, 0), this.count)];
  }

  /**
   * What to draw for this row's text, left to right, stopping at the first
   * character at or past column `cols`. One-cell characters next to each
   * other with the same style (`style` of their index) share a piece; a wide
   * character, or one with marks, is a piece of its own, so a glyph wider or
   * narrower than its cells never moves the characters after it.
   */
  pieces(cols: number, style: (unit: number) => number): TerminalPiece[] {
    const pieces: TerminalPiece[] = [];
    let open = false;
    let index = 0;
    while (index < this.count) {
      const column = this.columns[index];
      if (column >= cols) break;
      let end = index + 1;
      while (end < this.count && this.widths[end] === 0) end++;
      const width = Math.max(this.widths[index], 1);
      const plain = width === 1 && end === index + 1;
      const previous: TerminalPiece | undefined = pieces.length > 0 ? pieces[pieces.length - 1] : undefined;
      if (open && plain && previous !== undefined && previous.column + previous.cells === column &&
        style(previous.first) === style(index)) {
        previous.last = end;
        previous.to = this.offsets[end];
        previous.cells += 1;
      } else {
        pieces.push(new TerminalPiece(index, end, this.offsets[index], this.offsets[end], column, width));
      }
      open = plain;
      index = end;
    }
    return pieces;
  }

  /**
   * Where the cursor on character `index` is drawn, kept inside a grid of
   * `cols` columns: a cursor on a wide character covers both its cells.
   */
  cursor(index: number, cols: number): TerminalCursor {
    const grid = Math.max(cols, 1);
    let at = Math.min(Math.max(index, 0), this.count + grid);
    // Past the grid, the cursor stands on the character drawn in the last
    // cells, covering all of them (both halves of a wide one).
    if (this.column(at) + this.width(at) > grid) {
      at = this.characterAt(grid - 1);
    }
    const cells = Math.min(this.width(at), grid);
    return new TerminalCursor(Math.max(Math.min(this.column(at), grid - cells), 0), cells);
  }

  /** The character whose cells hold `column` (for a mark, its base); past the text, the blank there. */
  characterAt(column: number): number {
    for (let index = 0; index < this.count; index++) {
      if (this.widths[index] === 0 && index > 0) continue;
      const start = this.columns[index];
      if (column >= start && column < start + Math.max(this.widths[index], 1)) return index;
    }
    return this.count + Math.max(column - this.cells, 0);
  }
}

/**
 * The style run each unit of a row uses (the row's characters, then its
 * blank cells): the index into `lengths`, for at most `limit` units and no
 * further than the runs reach; any later unit has none.
 */
export function unitRuns(lengths: number[], limit: number): number[] {
  const units: number[] = [];
  for (let run = 0; run < lengths.length && units.length < limit; run++) {
    const end = Math.min(units.length + Math.max(lengths[run], 0), limit);
    while (units.length < end) units.push(run);
  }
  return units;
}
