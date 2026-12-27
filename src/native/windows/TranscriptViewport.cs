using System.Runtime.InteropServices;

namespace Muster.Windows;

// Locations come from the projected blocks; offsets are native UTF-16 character positions.
internal readonly record struct TranscriptBlock(string Id, int Line, int Picture);
internal readonly record struct BlockOffset(string Id, int Start);

// Native Edit and RichEdit windows paint independently of the parent panel.
// Hold only the active reader while replacing and formatting its document.
internal readonly struct ReaderUpdate : IDisposable
{
    const uint SetRedraw = 0x000B;
    readonly TextBoxBase reader;
    readonly nint handle;

    [DllImport("user32.dll", EntryPoint = "SendMessageW")]
    static extern nint Message(nint hwnd, uint message, nint wParam, nint lParam);

    public ReaderUpdate(TextBoxBase reader)
    {
        this.reader = reader;
        handle = reader.IsHandleCreated && reader.Visible ? reader.Handle : 0;
        if (handle != 0) Message(handle, SetRedraw, 0, 0);
    }

    public void Dispose()
    {
        if (handle == 0 || !reader.IsHandleCreated || reader.Handle != handle) return;
        Message(handle, SetRedraw, 1, 0);
        reader.Invalidate();
    }
}

internal sealed class TranscriptViewport
{
    readonly List<BlockOffset> blocks;
    readonly (int Char, int Y) edge;
    readonly (string Block, int Y)? anchor;
    readonly int selection, selectionEnd;
    readonly bool atEnd, caretAtEnd, hold;

    [DllImport("user32.dll", EntryPoint = "SendMessageW")]
    static extern nint Message(nint hwnd, uint message, nint wParam, nint lParam);
    [DllImport("user32.dll", EntryPoint = "SendMessageW")]
    static extern nint ScrollPosition(nint hwnd, uint message, nint unused, ref Point position);

    // `hold`: the reader just opened something on screen, whose line stays where it is even at the tail.
    public TranscriptViewport(TextBoxBase reader, List<BlockOffset> previous, bool hold = false)
    {
        blocks = previous;
        this.hold = hold;
        atEnd = !JumpToLatest.CanScrollDown(reader);
        edge = TopEdge(reader);
        anchor = reader is RichTextBox && !hold ? FirstBlockInView(reader) : null;
        selection = reader.SelectionStart;
        selectionEnd = selection + reader.SelectionLength;
        caretAtEnd = selection == selectionEnd && selection == reader.TextLength;
    }

    /// <summary>The first character on screen. RichEdit can display a fraction of its line or image,
    /// so its offset is kept in pixels.</summary>
    public static (int Char, int Y) TopEdge(TextBoxBase reader)
    {
        int top = reader is RichTextBox ? reader.GetCharIndexFromPosition(new Point(2, 1))
            : Math.Max(0, reader.GetFirstCharIndexFromLine((int)Message(reader.Handle, 0x00CE, 0, 0)));
        return (top, reader.GetPositionFromCharIndex(top).Y);
    }

    // The steps of a group whose end is at the top edge arrive above the text being read. The first
    // block that starts on screen stays, as on the Mac. One that starts in the lower half does not:
    // then the block above it is being read, and a reply that still grows would push that text away.
    (string, int)? FirstBlockInView(TextBoxBase reader)
    {
        var corner = new Point(Math.Max(2, reader.ClientSize.Width - 2), Math.Max(1, reader.ClientSize.Height - 1));
        int last = (int)ScrollPosition(reader.Handle, 0x00D7, 0, ref corner); // EM_CHARFROMPOS
        foreach (var block in blocks)
        {
            if (block.Start < edge.Char) continue;
            if (block.Start > last) break;
            int y = reader.GetPositionFromCharIndex(block.Start).Y;
            if (y >= 0) return y <= reader.ClientSize.Height / 2 ? (block.Id, y) : null;
        }
        return null;
    }

    public static void End(TextBoxBase reader) =>
        Message(reader.Handle, 0x0115, 7, 0); // WM_VSCROLL, SB_BOTTOM

    public static void Page(TextBoxBase reader, bool up) =>
        Message(reader.Handle, 0x0115, up ? 2 : 3, 0); // SB_PAGEUP, SB_PAGEDOWN

    public void Restore(TextBoxBase reader, List<BlockOffset> next, bool latestPage)
    {
        int Resolve(int index, out bool survived)
        {
            int old = blocks.FindLastIndex(b => b.Start <= index);
            survived = old < 0;
            if (old < 0) return Math.Min(index, reader.TextLength);
            int current = next.FindIndex(b => b.Id == blocks[old].Id);
            if (current < 0)
            {
                // When a bounded history window drops this row, read from the first
                // surviving successor. A discarded selection must not highlight a new row.
                var remaining = blocks.Skip(old + 1).Select(b => b.Id).ToHashSet();
                int successor = next.FindIndex(b => remaining.Contains(b.Id));
                if (successor < 0)
                {
                    // A row at the end that another one replaces: read on after the last one that stays.
                    var before = blocks.Take(old).Select(b => b.Id).ToHashSet();
                    successor = next.FindLastIndex(b => before.Contains(b.Id)) + 1;
                    if (successor == next.Count) return reader.TextLength;
                }
                return Math.Min(next[successor].Start, reader.TextLength);
            }
            survived = true;
            int baseOffset = Math.Min(next[current].Start, reader.TextLength);
            int limit = current + 1 < next.Count ? Math.Min(next[current + 1].Start, reader.TextLength) : reader.TextLength;
            return baseOffset + Math.Min(index - blocks[old].Start, limit - baseOffset);
        }

        int start = Resolve(selection, out bool startSurvived);
        int end = Resolve(selectionEnd, out bool endSurvived);
        bool prepended = blocks.Count > 0 && next.FindIndex(b => b.Id == blocks[0].Id) > 0;
        bool follow = atEnd && latestPage && !prepended && !hold;
        if (follow && caretAtEnd) reader.Select(reader.TextLength, 0);
        else reader.Select(start, startSurvived && endSurvived ? Math.Max(0, end - start) : 0);
        if (follow)
        {
            End(reader);
            return;
        }
        // The row at the end can go while the text above it is read: a sent message once the provider
        // has it, or the note that someone is needed.
        int first = anchor is {} a ? next.FindIndex(b => b.Id == a.Block) : -1;
        var (place, y) = first >= 0 ? (Math.Min(next[first].Start, reader.TextLength), anchor!.Value.Y)
            : (Resolve(edge.Char, out bool stays), stays ? edge.Y : Math.Max(0, edge.Y)); // another row starts with a whole line
        if (reader is RichTextBox)
        {
            // A selection near the opposite end can put the anchor outside
            // RichEdit's coordinate range. Bring its line into view first.
            int top = (int)Message(reader.Handle, 0x00CE, 0, 0);
            int desired = reader.GetLineFromCharIndex(place);
            if (Math.Abs(desired - top) > reader.ClientSize.Height)
                Message(reader.Handle, 0x00B6, 0, desired - top);
            var position = Point.Empty;
            ScrollPosition(reader.Handle, 0x04DD, 0, ref position); // EM_GETSCROLLPOS
            position.Y = Math.Max(0, position.Y + reader.GetPositionFromCharIndex(place).Y - y);
            ScrollPosition(reader.Handle, 0x04DE, 0, ref position); // EM_SETSCROLLPOS
        }
        else
        {
            int top = (int)Message(reader.Handle, 0x00CE, 0, 0); // EM_GETFIRSTVISIBLELINE
            int desired = reader.GetLineFromCharIndex(place);
            Message(reader.Handle, 0x00B6, 0, desired - top); // EM_LINESCROLL
        }
    }

    public static List<BlockOffset> PlainOffsets(List<TranscriptBlock> blocks, List<string> lines)
    {
        var result = new List<BlockOffset>(blocks.Count);
        int length = 0, block = 0;
        for (int line = 0; line <= lines.Count; line++)
        {
            while (block < blocks.Count && blocks[block].Line == line)
                result.Add(new(blocks[block++].Id, length));
            if (line < lines.Count && lines[line].Length > 0)
                length += lines[line].Length + Environment.NewLine.Length;
        }
        // The plain reader joins nonempty lines without a trailing CRLF.
        int last = Math.Max(0, length - Environment.NewLine.Length);
        for (int i = result.Count - 1; i >= 0 && result[i].Start > last; i--)
            result[i] = result[i] with { Start = last };
        return result;
    }
}
