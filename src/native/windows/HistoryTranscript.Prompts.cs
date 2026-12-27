using System.Runtime.InteropServices;

namespace Muster.Windows;

internal sealed partial class HistoryTranscript
{
    readonly List<(int Start, int Last)> prompts = [];
    int promptWidth;

    static int Across(ReadOnlySpan<char> text, Font font) => TextRenderer.MeasureText(text, font, Size.Empty,
        TextFormatFlags.SingleLine | TextFormatFlags.NoPrefix | TextFormatFlags.ExpandTabs | TextFormatFlags.NoPadding).Width;

    // RTF margins use twips. Reserve room for the native scrollbar even before
    // the reply grows long enough to need it, so earlier prompts keep wrapping.
    int PromptIndent(int start, int end, ILookup<int, TranscriptStyle> runs)
    {
        int available = Width - LogicalToDeviceUnits(32);
        int limit = Math.Max(1, Math.Min(LogicalToDeviceUnits(525 - 32),
            available - Math.Min(LogicalToDeviceUnits(76), available / 4)));
        int scrollbar = SystemInformation.VerticalScrollBarWidth;
        int width = 0;
        for (int i = start; i <= end && width < limit; i++)
        {
            int offset = 0;
            foreach (var line in lines[i].AsSpan().EnumerateLines())
            {
                if (line.Length > 1024) { width = limit; break; }
                // The Chinese of a prompt is formatted, so a line of it can be wider than its characters in the body's font.
                int from = offset, to = offset += line.Length + 1;
                var spans = runs[i].Where(s => s.Start < to && s.Start + s.Length > from).ToArray();
                var style = spans.Aggregate(TextStyle.Normal, (all, s) => all | s.Style);
                bool heading = style.HasFlag(TextStyle.Heading);
                using var wide = heading || style.HasFlag(TextStyle.Bold)
                    ? new Font(Font.FontFamily, Font.SizeInPoints + (heading ? 3 : 0), FontStyle.Bold) : null;
                var size = TextRenderer.MeasureText(line, wide ?? Font, Size.Empty,
                    TextFormatFlags.SingleLine | TextFormatFlags.NoPrefix | TextFormatFlags.ExpandTabs);
                int code = 0;
                foreach (var span in spans)
                {
                    if (!span.Style.HasFlag(TextStyle.Code)) continue;
                    int first = Math.Max(span.Start, from) - from;
                    var part = line[first..Math.Min(span.Start + span.Length - from, line.Length)];
                    code += Math.Max(0, Across(part, WorkspaceStyle.CodeFont) - Across(part, wide ?? Font));
                }
                width = Math.Max(width, size.Width + code);
                if (width >= limit) break;
            }
        }
        // RichEdit can place a short line precisely. Wrapped paragraphs need
        // a common leading edge so their last lines stay aligned on the left.
        if (start == end && width + scrollbar < limit && !lines[start].AsSpan().ContainsAny('\r', '\n')) return -1;
        return Math.Max(0, available - Math.Min(width + scrollbar, limit) + LogicalToDeviceUnits(16)) * 1440 / DeviceDpi;
    }

    List<Rectangle> VisiblePrompts()
    {
        int gap = LogicalToDeviceUnits(8);
        var result = new List<Rectangle>();
        int top = GetCharIndexFromPosition(Point.Empty);
        int bottom = GetCharIndexFromPosition(new Point(ClientSize.Width - 1, ClientSize.Height - 1));
        int length = TextLength;
        foreach (var (start, last) in prompts)
        {
            if (last < top) continue;
            if (start > bottom) break;
            var first = GetPositionFromCharIndex(start);
            // RichEdit reports the top of the line including paragraph spacing.
            // The next paragraph gives an exact bottom, even with fallback fonts.
            int end;
            if (last + 2 < length) end = GetPositionFromCharIndex(last + 2).Y - gap;
            else
            {
                int y = GetPositionFromCharIndex(last).Y;
                end = y + (first.Y == y ? LogicalToDeviceUnits(18) : 0) + Font.Height + LogicalToDeviceUnits(14);
            }
            result.Add(Rectangle.FromLTRB(Math.Max(0, first.X - LogicalToDeviceUnits(16)), first.Y + gap,
                ClientSize.Width - 1, end));
        }
        return result;
    }

    void DrawPrompts(Graphics graphics, List<Rectangle> bounds)
    {
        int radius = LogicalToDeviceUnits(20);
        foreach (var rect in bounds)
        {
            if (rect.Width <= 0 || rect.Height <= 0) continue;
            if (SystemInformation.HighContrast)
                graphics.DrawRoundedRectangle(SystemPens.WindowText, rect, new Size(radius * 2, radius * 2));
            else
                // Composite over native glyphs and selection. White becomes the Mac #f4f4f4 surface.
                WorkspaceStyle.FillRounded(graphics, rect, Color.FromArgb(11, Color.Black), radius);
        }
    }

    void PaintPrompts(List<Rectangle> bounds, nint printDC) =>
        BufferedClient.Paint(this, printDC, dc =>
        {
            var print = Message.Create(Handle, 0x0318, dc, 4); // WM_PRINTCLIENT, PRF_CLIENT
            base.WndProc(ref print);
        }, graphics => DrawPrompts(graphics, bounds));
}

internal static class BufferedClient
{
    [StructLayout(LayoutKind.Sequential, Size = 72)]
    struct PaintStruct { public nint Hdc; }

    [DllImport("user32.dll")]
    static extern nint BeginPaint(nint hwnd, out PaintStruct paint);
    [DllImport("user32.dll")]
    static extern bool EndPaint(nint hwnd, ref PaintStruct paint);

    // Paint native text and decoration together. Never tint the screen in place,
    // where partial invalidations would darken the same pixels repeatedly.
    public static void Paint(Control control, nint printDC, Action<nint> draw, Action<Graphics>? overlay = null)
    {
        var handle = control.Handle;
        PaintStruct paint = default;
        nint dc = printDC != 0 ? printDC : BeginPaint(handle, out paint);
        try
        {
            using var buffer = BufferedGraphicsManager.Current.Allocate(dc, control.ClientRectangle);
            var g = buffer.Graphics;
            g.Clear(control.BackColor);
            nint target = g.GetHdc();
            try { draw(target); }
            finally { g.ReleaseHdc(target); }
            overlay?.Invoke(g);
            buffer.Render(dc);
        }
        finally { if (printDC == 0) EndPaint(handle, ref paint); }
    }
}
