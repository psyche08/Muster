using System.Buffers.Binary;
using System.Text;
using Muster.App;

namespace Muster.Windows;

internal partial class TerminalGrid : ScrollableControl
{
    const TextFormatFlags DrawFlags = TextFormatFlags.NoPadding | TextFormatFlags.NoPrefix | TextFormatFlags.SingleLine;
    readonly Dictionary<(float, FontStyle), Font> fonts = new();
    float pointSize = 11f;
    readonly System.Windows.Forms.Timer resizeTimer = new() { Interval = 100 };
    TerminalView? view;
    Size cell, reported;
    Point? anchor, head;
    public event Action<Intent>? Intent;
    public event Action<string>? ClipboardError;

    public TerminalGrid()
    {
        Name = "TerminalGrid";
        AccessibleName = L.T("common_terminal");
        AccessibleDescription = L.T("terminal_grid_description");
        AccessibleRole = AccessibleRole.Text;
        BackColor = Color.Black;
        ForeColor = Color.White;
        TabStop = true;
        AutoScroll = true;
        SetStyle(ControlStyles.Selectable | ControlStyles.ResizeRedraw | ControlStyles.OptimizedDoubleBuffer |
                 ControlStyles.UserPaint | ControlStyles.AllPaintingInWmPaint, true);
        resizeTimer.Tick += (_, _) => { resizeTimer.Stop(); ReportSize(); };
    }

    protected override AccessibleObject CreateAccessibilityInstance() => new GridAccessibility(this);
    sealed class GridAccessibility(TerminalGrid grid) : ControlAccessibleObject(grid)
    {
        public override string? Value
        {
            get => grid.view == null ? "" : string.Join(Environment.NewLine, grid.view.Lines.Select(l => l.Text));
            set { }
        }
    }

    public void Display(TerminalView? next)
    {
        bool changed = next?.DeviceId != view?.DeviceId || next?.Session != view?.Session;
        if (changed)
        {
            anchor = head = null;
            ResetKeyboard();
            reported = Size.Empty;
            AutoScrollPosition = Point.Empty;
        }
        if (Equals(next, view)) return;
        if (next?.Resizable != view?.Resizable) reported = Size.Empty;
        bool layoutChanged = changed || next?.Resizable != view?.Resizable || next?.Cols != view?.Cols || next?.Rows != view?.Rows || next?.Ended != view?.Ended;
        view = next;
        if (next == null) { resizeTimer.Stop(); return; }
        BackColor = ThemeColor(next.Theme?.Background, Color.Black);
        ForeColor = ThemeColor(next.Theme?.Foreground, Color.White);
        if (layoutChanged) LayoutGrid();
        Invalidate();
        if (changed && Visible) Focus();
    }

    Font GridFont(float size, FontStyle style)
    {
        if (!fonts.TryGetValue((size, style), out var font))
            fonts[(size, style)] = font = new Font("Consolas", size, style);
        return font;
    }

    void LayoutGrid()
    {
        if (view == null || !IsHandleCreated || ClientSize.Width == 0) return;
        using var graphics = CreateGraphics();
        Size Measure(float size) => TextRenderer.MeasureText(graphics, "M", GridFont(size, FontStyle.Regular), Size.Empty, DrawFlags);
        pointSize = 11f;
        cell = Measure(pointSize);
        while (!view.Resizable && pointSize > 8 && (long)cell.Width * view.Cols > ClientSize.Width)
        {
            pointSize -= 0.5f;
            cell = Measure(pointSize);
        }
        var extent = view.Resizable ? Size.Empty : new Size(
            (int)Math.Min(view.Cols, 65535) * cell.Width, (int)Math.Min(view.Rows, 65535) * cell.Height);
        if (AutoScrollMinSize != extent) AutoScrollMinSize = extent;
        if (view.Resizable && !view.Ended && Viewport != reported && !resizeTimer.Enabled) resizeTimer.Start();
    }

    Size Viewport => new(Math.Max(20, ClientSize.Width / Math.Max(1, cell.Width)),
                         Math.Max(5, ClientSize.Height / Math.Max(1, cell.Height)));

    void ReportSize()
    {
        if (view is not { Resizable: true, Ended: false } || !Visible || cell.IsEmpty || ClientSize.IsEmpty) return;
        Size size = Viewport;
        if (size == reported) return;
        reported = size;
        Intent?.Invoke(new() { TerminalResize = new() { Cols = (uint)size.Width, Rows = (uint)size.Height } });
    }

    protected override void OnHandleCreated(EventArgs e) { base.OnHandleCreated(e); LayoutGrid(); }
    protected override void OnSizeChanged(EventArgs e) { base.OnSizeChanged(e); LayoutGrid(); }
    protected override void OnDpiChangedAfterParent(EventArgs e) { base.OnDpiChangedAfterParent(e); LayoutGrid(); Invalidate(); }

    static readonly Color[] Palette = {
        Color.Black, Color.DarkRed, Color.Green, Color.Olive, Color.FromArgb(55,86,170), Color.DarkMagenta, Color.DarkCyan, Color.Silver,
        Color.Gray, Color.Red, Color.Lime, Color.Yellow, Color.DodgerBlue, Color.Magenta, Color.Cyan, Color.White
    };
    static Color ThemeColor(uint? value, Color fallback) =>
        value is uint raw && (raw >> 24) == 1
            ? Color.FromArgb((int)(raw >> 16) & 255, (int)(raw >> 8) & 255, (int)raw & 255) : fallback;

    Color DecodeColor(uint raw, Color fallback, bool bold = false)
    {
        if ((raw >> 24) != 2) return ThemeColor(raw, fallback);
        int n = (int)(raw & 255);
        if (bold && n < 8 && view?.Theme?.BoldIsBright == true) n += 8;
        if (n < 16 && view?.Theme?.Palette is {} colors && n < colors.Count) return ThemeColor(colors[n], Palette[n]);
        if (n < 16) return Palette[n];
        if (n >= 232) { int shade = 8 + (n - 232) * 10; return Color.FromArgb(shade, shade, shade); }
        static int Channel(int i) => i == 0 ? 0 : 55 + 40 * i;
        n -= 16;
        return Color.FromArgb(Channel(n / 36), Channel(n / 6 % 6), Channel(n % 6));
    }

    void DrawGlyph(Graphics graphics, string text, Font font, Rectangle rect, Color color)
    {
        // System font fallback can choose a glyph wider than the cells the core gave it.
        if (!Ascii.IsValid(text))
        {
            int width = TextRenderer.MeasureText(graphics, text, font, Size.Empty, DrawFlags).Width;
            if (width > rect.Width)
            {
                float size = Math.Max(3f, MathF.Floor(2 * font.Size * rect.Width / width) / 2);
                font = GridFont(size, font.Style);
            }
        }
        TextRenderer.DrawText(graphics, text, font, rect, color, DrawFlags | TextFormatFlags.VerticalCenter);
    }

    /// <summary>A style run's colours and font, as its cells are drawn.</summary>
    readonly record struct CellStyle(Color Fg, Color Bg, Font Font);

    CellStyle Style(ReadOnlySpan<byte> run)
    {
        int flags = run[10];
        bool bold = (flags & 1) != 0;
        Color fg = DecodeColor(BinaryPrimitives.ReadUInt32BigEndian(run[2..]),
            bold ? ThemeColor(view?.Theme?.Bold, ForeColor) : ForeColor, bold);
        Color bg = DecodeColor(BinaryPrimitives.ReadUInt32BigEndian(run[6..]), BackColor);
        if ((flags & 8) != 0) (fg, bg) = (bg, fg);
        if ((flags & 16) != 0) fg = Color.FromArgb((fg.R + bg.R) / 2, (fg.G + bg.G) / 2, (fg.B + bg.B) / 2);
        FontStyle style = (FontStyle)(flags & 7);
        if ((flags & 32) != 0) style |= FontStyle.Strikeout;
        return new(fg, bg, GridFont(pointSize, style));
    }

    /// <summary>
    /// One character (with the marks drawn on it) or one blank, over its cells
    /// from <paramref name="column"/>: each cell's background, then the glyph
    /// across all of them, so a wide character sits on its two cells.
    /// </summary>
    void DrawCells(PaintEventArgs e, int y, int row, int column, int cells, string text, CellStyle style)
    {
        var rect = new Rectangle(AutoScrollPosition.X + column * cell.Width, y, cells * cell.Width, cell.Height);
        if (rect.Left >= e.ClipRectangle.Right || rect.Right <= e.ClipRectangle.Left) return;
        bool selected = false;
        for (int i = 0; i < cells; i++)
        {
            bool cellSelected = Selected(column + i, row);
            selected |= cellSelected;
            Color background = cellSelected ? ThemeColor(view?.Theme?.Selection, SystemColors.Highlight) : style.Bg;
            if (background.ToArgb() != BackColor.ToArgb())
            {
                using var brush = new SolidBrush(background);
                e.Graphics.FillRectangle(brush, new Rectangle(rect.X + i * cell.Width, y, cell.Width, cell.Height));
            }
        }
        if (text != " " || style.Font.Underline || style.Font.Strikeout)
            DrawGlyph(e.Graphics, text, style.Font, rect, selected ? SystemColors.HighlightText : style.Fg);
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        base.OnPaint(e);
        if (view == null || cell.IsEmpty) return;
        Point origin = AutoScrollPosition;
        int cols = (int)Math.Min(view.Cols, 65535);
        var plain = new CellStyle(ForeColor, BackColor, GridFont(pointSize, FontStyle.Regular));
        foreach (var line in view.Lines)
        {
            if (line.Index >= view.Rows || line.Index > 65535) continue;
            int y = origin.Y + (int)line.Index * cell.Height;
            if (y + cell.Height <= e.ClipRectangle.Top || y >= e.ClipRectangle.Bottom) continue;
            // The core places every character (ADR 0015): text, style runs and
            // the cursor count characters, cell_widths gives their cells.
            var layout = new TerminalRowLayout(line.Text, line.CellWidths.Span);
            var styles = line.Styles.Span;
            var runs = new CellStyle[styles.Length / 11];
            var lengths = new int[runs.Length];
            for (int i = 0; i < runs.Length; i++)
            {
                var run = styles.Slice(i * 11, 11);
                lengths[i] = BinaryPrimitives.ReadUInt16BigEndian(run);
                runs[i] = Style(run);
            }
            var units = TerminalRowLayout.UnitRuns(lengths, layout.Count + cols);
            CellStyle StyleOf(int unit) => unit < units.Length ? runs[units[unit]] : plain;
            int row = (int)line.Index;
            for (int index = 0; index < layout.Count;)
            {
                int column = layout.Column(index), end = layout.ClusterEnd(index);
                if (column >= cols) break;
                DrawCells(e, y, row, column, layout.Width(index), layout.Slice(index, end), StyleOf(index));
                index = end;
            }
            // Blank cells past the text, styled or not, to the grid's edge.
            for (int unit = layout.Count; layout.Column(unit) < cols; unit++)
                DrawCells(e, y, row, layout.Column(unit), 1, " ", StyleOf(unit));
        }
        if (!view.Ended && !view.CursorHidden && cols > 0 && view.CursorY < view.Rows && view.CursorY <= 65535)
        {
            // Never past the grid, whatever position the core sent.
            var line = view.Lines.FirstOrDefault(l => l.Index == view.CursorY);
            var layout = line == null ? TerminalRowLayout.Empty : new TerminalRowLayout(line.Text, line.CellWidths.Span);
            var (column, cells) = layout.Cursor(view.CursorX, cols);
            var rect = new Rectangle(origin.X + column * cell.Width, origin.Y + (int)view.CursorY * cell.Height,
                                     cells * cell.Width - 1, cell.Height - 1);
            using var pen = new Pen(ThemeColor(view.Theme?.Cursor, Color.Silver));
            switch (view.Theme?.CursorShape)
            {
                case "bar": e.Graphics.DrawLine(pen, rect.Left, rect.Top, rect.Left, rect.Bottom); break;
                case "underline": e.Graphics.DrawLine(pen, rect.Left, rect.Bottom, rect.Right, rect.Bottom); break;
                default: e.Graphics.DrawRectangle(pen, rect); break;
            }
        }
    }

    static int Compare(Point a, Point b) => a.Y == b.Y ? a.X.CompareTo(b.X) : a.Y.CompareTo(b.Y);
    bool Selected(int col, int row)
    {
        if (anchor is not {} a || head is not {} b || a == b) return false;
        if (Compare(a,b) > 0) (a,b) = (b,a);
        var p = new Point(col, row);
        return Compare(a,p) <= 0 && Compare(p,b) <= 0;
    }
    Point CellAt(Point p) => new(Math.Clamp((p.X - AutoScrollPosition.X) / Math.Max(1, cell.Width), 0, Math.Max(0, (int)Math.Min(view!.Cols, 65535) - 1)),
                                 Math.Clamp((p.Y - AutoScrollPosition.Y) / Math.Max(1, cell.Height), 0, Math.Max(0, (int)Math.Min(view.Rows, 65535) - 1)));

    protected override void OnMouseDown(MouseEventArgs e)
    {
        base.OnMouseDown(e);
        if (view != null && e.Button == MouseButtons.Left) { Focus(); Capture = true; head = anchor = CellAt(e.Location); Invalidate(); }
    }
    protected override void OnMouseMove(MouseEventArgs e)
    {
        base.OnMouseMove(e);
        if (view != null && Capture && e.Button == MouseButtons.Left) { head = CellAt(e.Location); Invalidate(); }
    }
    protected override void OnMouseUp(MouseEventArgs e)
    {
        base.OnMouseUp(e);
        if (e.Button == MouseButtons.Left) { Capture = false; if (view != null && anchor != null) head = CellAt(e.Location); Invalidate(); }
    }
    internal string SelectedText()
    {
        if (anchor is not {} a || head is not {} b || a == b || view == null) return "";
        if (Compare(a,b) > 0) (a,b) = (b,a);
        var lines = new string[b.Y - a.Y + 1];
        foreach (var line in view.Lines.Where(l => l.Index >= a.Y && l.Index <= b.Y))
        {
            // By cell: a wide character counts when either half is selected.
            int first = line.Index == a.Y ? a.X : 0;
            int end = line.Index == b.Y ? b.X + 1 : (int)Math.Min(view.Cols, 65535);
            lines[(int)line.Index - a.Y] = new TerminalRowLayout(line.Text, line.CellWidths.Span).TextInColumns(first, end).TrimEnd(' ');
        }
        return string.Join(Environment.NewLine, lines);
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing) { resizeTimer.Dispose(); foreach (var font in fonts.Values) font.Dispose(); }
        base.Dispose(disposing);
    }
}
