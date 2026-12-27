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
    readonly int top, topY, selection, selectionEnd;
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
        // RichEdit can display a fraction of a line or image. Preserve its offset in pixels.
        top = reader is RichTextBox ? reader.GetCharIndexFromPosition(new Point(2, 1))
            : Math.Max(0, reader.GetFirstCharIndexFromLine((int)Message(reader.Handle, 0x00CE, 0, 0)));
        if (reader is RichTextBox && !hold) top = FirstBlockInView(reader, top);
        topY = reader.GetPositionFromCharIndex(top).Y;
        selection = reader.SelectionStart;
        selectionEnd = selection + reader.SelectionLength;
        caretAtEnd = selection == selectionEnd && selection == reader.TextLength;
    }

    // The steps of a group whose end is at the top edge arrive above the text being read. The first
    // block that starts on screen stays, as on the Mac; without one, the line at the top does.
    int FirstBlockInView(TextBoxBase reader, int first)
    {
        var corner = new Point(Math.Max(2, reader.ClientSize.Width - 2), Math.Max(1, reader.ClientSize.Height - 1));
        int last = (int)ScrollPosition(reader.Handle, 0x00D7, 0, ref corner); // EM_CHARFROMPOS
        foreach (var block in blocks)
        {
            if (block.Start < first) continue;
            if (block.Start > last) break;
            if (reader.GetPositionFromCharIndex(block.Start).Y >= 0) return block.Start;
        }
        return first;
    }

    public static void End(TextBoxBase reader) =>
        Message(reader.Handle, 0x0115, 7, 0); // WM_VSCROLL, SB_BOTTOM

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
                return successor < 0 ? 0 : Math.Min(next[successor].Start, reader.TextLength);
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
        int anchor = Resolve(top, out _);
        if (reader is RichTextBox)
        {
            // A selection near the opposite end can put the anchor outside
            // RichEdit's coordinate range. Bring its line into view first.
            int first = (int)Message(reader.Handle, 0x00CE, 0, 0);
            int desired = reader.GetLineFromCharIndex(anchor);
            if (Math.Abs(desired - first) > reader.ClientSize.Height)
                Message(reader.Handle, 0x00B6, 0, desired - first);
            var position = Point.Empty;
            ScrollPosition(reader.Handle, 0x04DD, 0, ref position); // EM_GETSCROLLPOS
            position.Y = Math.Max(0, position.Y + reader.GetPositionFromCharIndex(anchor).Y - topY);
            ScrollPosition(reader.Handle, 0x04DE, 0, ref position); // EM_SETSCROLLPOS
        }
        else
        {
            int first = (int)Message(reader.Handle, 0x00CE, 0, 0); // EM_GETFIRSTVISIBLELINE
            int desired = reader.GetLineFromCharIndex(anchor);
            Message(reader.Handle, 0x00B6, 0, desired - first); // EM_LINESCROLL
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
