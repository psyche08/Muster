namespace Muster.Windows;

// Find, wrap and copy above the text of a SourcePreview. All of it works on the loaded text only.
internal sealed class PreviewTools : UserControl
{
    readonly RichTextBox source;
    readonly TextBox find = new() { Name = "PreviewFind", AccessibleName = L.T("preview_find"), PlaceholderText = L.T("preview_find"),
        Anchor = AnchorStyles.Left | AnchorStyles.Right };
    readonly Label count = new() { Name = "PreviewMatches", AutoSize = true, Anchor = AnchorStyles.Left,
        Font = WorkspaceStyle.SecondaryFont, ForeColor = WorkspaceStyle.Muted };
    readonly CheckBox wrap = new() { Name = "PreviewWrap", Text = L.T("preview_wrap"), AutoSize = true, Anchor = AnchorStyles.Left,
        Font = WorkspaceStyle.SecondaryFont };
    readonly TableLayoutPanel row = new() { Dock = DockStyle.Fill, RowCount = 1 };
    readonly Button previous, next;
    readonly ToolTip tips = new();
    readonly List<int> matches = [];
    int current;
    string text = "";
    public event Action? Copy, Wrapped;

    public PreviewTools(RichTextBox source)
    {
        this.source = source;
        Dock = DockStyle.Top;
        Height = LogicalToDeviceUnits(38);
        BackColor = WorkspaceStyle.Canvas;
        Padding = new Padding(LogicalToDeviceUnits(2), 0, LogicalToDeviceUnits(2), 0);
        find.MaximumSize = new Size(LogicalToDeviceUnits(320), 0);
        row.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
        void Add(Control control, SizeType size = SizeType.AutoSize)
        {
            row.ColumnStyles.Add(new ColumnStyle(size, 100));
            row.Controls.Add(control, row.ColumnCount++, 0);
        }
        Button Tool(string name, string label, string? hint, Action act)
        {
            var button = new WorkspaceButton { Name = name, Text = label, AccessibleName = hint ?? label,
                BackColor = WorkspaceStyle.Canvas, Anchor = AnchorStyles.Left };
            button.Click += (_, _) => act();
            if (hint != null) tips.SetToolTip(button, hint);
            Add(button);
            return button;
        }
        row.ColumnCount = 0;
        Add(find, SizeType.Percent);
        Add(count);
        previous = Tool("PreviewPrevious", "↑", L.T("preview_previous_match"), () => Step(-1));
        next = Tool("PreviewNext", "↓", L.T("preview_next_match"), () => Step(1));
        Add(wrap);
        Tool("PreviewCopy", L.T("preview_copy"), null, () => Copy?.Invoke());
        Controls.Add(row);
        find.TextChanged += (_, _) => Search();
        find.KeyDown += (_, e) =>
        {
            if (e.KeyData is not (Keys.Enter or (Keys.Shift | Keys.Enter))) return;
            e.SuppressKeyPress = true;
            Step(e.Shift ? -1 : 1);
        };
        wrap.CheckedChanged += (_, _) =>
        {
            // The reader keeps its place, although the change makes a new native window.
            var place = new TranscriptViewport(source, []);
            source.WordWrap = wrap.Checked;
            place.Restore(source, [], latestPage: false);
            Wrapped?.Invoke();
        };
        Search();
    }

    /// <summary>Starts over with another text, as the reader shows it.</summary>
    public void Display(string next)
    {
        text = next;
        if (find.TextLength > 0) find.Clear(); else Search();
    }

    void Search()
    {
        matches.Clear();
        current = 0;
        string wanted = find.Text;
        // A linguistic match can differ in length from the words, and then the wrong text is selected.
        if (wanted.Length > 0)
            for (int at = text.IndexOf(wanted, StringComparison.OrdinalIgnoreCase); at >= 0;
                 at = at + wanted.Length <= text.Length ? text.IndexOf(wanted, at + wanted.Length, StringComparison.OrdinalIgnoreCase) : -1)
                matches.Add(at);
        Reveal();
    }

    /// <summary>Goes to another match and starts again past the last one.</summary>
    public void Step(int by)
    {
        if (matches.Count == 0) return;
        current = (current + by + matches.Count) % matches.Count;
        Reveal();
    }

    void Reveal()
    {
        count.Text = find.TextLength == 0 ? "" : $"{(matches.Count == 0 ? 0 : current + 1)}/{matches.Count}";
        previous.Enabled = next.Enabled = matches.Count > 0;
        if (matches.Count == 0) return;
        source.Select(matches[current], find.TextLength);
        source.ScrollToCaret();
    }

    public void Find()
    {
        find.Focus();
        find.SelectAll();
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing) tips.Dispose();
        base.Dispose(disposing);
    }
}
