using System.Text;

namespace Muster.Windows;

/// <summary>
/// One row the core sent, placed on the grid (ADR 0015). The core counts a
/// row's text, its style runs and the cursor in characters (Unicode scalars,
/// not UTF-16 units), and says in <c>cell_widths</c> how many cells each one
/// takes: two for a wide character, none for a mark drawn with the character
/// before it. Units past the text are blank cells of one column each. A row
/// with no widths (every row from a core before archived ADR 0376) takes one cell per
/// character. The same layout as the Apple shell's <c>TerminalRowLayout</c>.
/// </summary>
internal sealed class TerminalRowLayout
{
    public static readonly TerminalRowLayout Empty = new("", ReadOnlySpan<byte>.Empty);

    /// <summary>The row's text.</summary>
    public string Text { get; }
    /// <summary>The cells the text takes.</summary>
    public int Cells { get; }
    /// <summary>The row's characters, as the core counts them.</summary>
    public int Count => widths.Length;
    // The UTF-16 offset of each character in Text, then the text's length.
    readonly int[] offsets;
    // The cells each character takes (0, 1 or 2), and the column it starts at;
    // a mark shares its base's.
    readonly int[] widths, columns;

    public TerminalRowLayout(string text, ReadOnlySpan<byte> cellWidths)
    {
        var offsets = new List<int>(text.Length + 1);
        var widths = new List<int>(text.Length);
        var columns = new List<int>(text.Length);
        int offset = 0, column = 0;
        foreach (var rune in text.EnumerateRunes())
        {
            int index = widths.Count;
            offsets.Add(offset);
            offset += rune.Utf16SequenceLength;
            int width = index < cellWidths.Length ? Math.Min((int)cellWidths[index], 2) : 1;
            widths.Add(width);
            columns.Add(width == 0 && index > 0 ? columns[index - 1] : column);
            column += width;
        }
        offsets.Add(text.Length);
        Text = text;
        Cells = column;
        this.offsets = offsets.ToArray();
        this.widths = widths.ToArray();
        this.columns = columns.ToArray();
    }

    /// <summary>The column of character <paramref name="index"/>; past the text, each is a blank cell.</summary>
    public int Column(int index) => index < Count ? columns[index] : Cells + (index - Count);

    /// <summary>The cells character <paramref name="index"/> takes (one past the text, at least one for a mark).</summary>
    public int Width(int index) => index < Count ? Math.Max(widths[index], 1) : 1;

    /// <summary>The index after character <paramref name="index"/> and the marks drawn on it.</summary>
    public int ClusterEnd(int index)
    {
        int end = index + 1;
        while (end < Count && widths[end] == 0) end++;
        return end;
    }

    /// <summary>Characters [<paramref name="first"/>, <paramref name="last"/>) of the text.</summary>
    public string Slice(int first, int last) => Text[offsets[first]..offsets[last]];

    /// <summary>
    /// Where the cursor on character <paramref name="index"/> is drawn, kept
    /// inside a grid of <paramref name="cols"/> columns: a cursor on a wide
    /// character covers both its cells.
    /// </summary>
    public (int Column, int Cells) Cursor(long index, int cols)
    {
        int grid = Math.Max(cols, 1);
        int at = (int)Math.Clamp(index, 0, Count + grid);
        // Past the grid, the cursor stands on the character drawn in the last
        // cells, covering all of them (both halves of a wide one).
        if (Column(at) + Width(at) > grid) at = CharacterAt(grid - 1);
        int cells = Math.Min(Width(at), grid);
        return (Math.Max(Math.Min(Column(at), grid - cells), 0), cells);
    }

    /// <summary>The character whose cells hold <paramref name="column"/> (for a mark, its base); past the text, the blank there.</summary>
    public int CharacterAt(int column)
    {
        for (int index = 0; index < Count; index++)
        {
            if (widths[index] == 0 && index > 0) continue;
            int start = columns[index];
            if (column >= start && column < start + Math.Max(widths[index], 1)) return index;
        }
        return Count + Math.Max(column - Cells, 0);
    }

    /// <summary>
    /// The characters a selection of columns [<paramref name="from"/>,
    /// <paramref name="to"/>) covers, with the marks on them; a wide character
    /// counts when either of its cells is selected.
    /// </summary>
    public string TextInColumns(int from, int to)
    {
        var text = new StringBuilder();
        int baseCells = 1;
        for (int index = 0; index < Count; index++)
        {
            // A mark covers the cells of the character it is drawn on.
            if (widths[index] > 0 || index == 0) baseCells = Math.Max(widths[index], 1);
            int start = columns[index];
            if (start < to && start + baseCells > from) text.Append(Text, offsets[index], offsets[index + 1] - offsets[index]);
        }
        return text.ToString();
    }

    /// <summary>
    /// The style run each unit of a row uses (the row's characters, then its
    /// blank cells): the index into <paramref name="lengths"/>, for at most
    /// <paramref name="limit"/> units and no further than the runs reach; any
    /// later unit has none.
    /// </summary>
    public static int[] UnitRuns(IReadOnlyList<int> lengths, int limit)
    {
        long total = 0;
        foreach (int length in lengths) total += Math.Max(length, 0);
        var units = new int[(int)Math.Min(Math.Max(limit, 0), total)];
        int unit = 0;
        for (int run = 0; run < lengths.Count && unit < units.Length; run++)
        {
            int end = (int)Math.Min((long)unit + Math.Max(lengths[run], 0), units.Length);
            for (; unit < end; unit++) units[unit] = run;
        }
        return units;
    }
}
