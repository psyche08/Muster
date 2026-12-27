using System.Windows.Forms.Layout;

namespace Muster.Windows;

// A choice whose consequence stays on screen under it, not in a tooltip: it
// widens what this PC trusts. The box changes only when Rust reports the new
// state.
internal sealed class NotedSwitch : TableLayoutPanel
{
    readonly CheckBox box;
    readonly Label note;
    bool ready;

    public event Action<bool>? Toggled;

    public NotedSwitch(string name, string text, string explanation)
    {
        Name = name + "Setting";
        Dock = DockStyle.Top;
        AutoSize = true;
        Margin = Padding.Empty;
        ColumnCount = 1;
        ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        box = new() { Name = name, Text = text, AccessibleDescription = explanation,
            AutoCheck = false, AutoSize = true, Margin = Padding.Empty };
        note = new() { Name = name + "Note", Text = explanation,
            AutoSize = true, ForeColor = WorkspaceStyle.Muted, Margin = Padding.Empty,
            Padding = new Padding(LogicalToDeviceUnits(18), 0, 0, LogicalToDeviceUnits(8)) };
        box.Click += (_, _) => { if (ready) Toggled?.Invoke(!box.Checked); };
        Controls.Add(box, 0, 0);
        Controls.Add(note, 0, 1);
    }

    // Null where the choice does not exist; `ready` is false while a change
    // could not start.
    public void Display(bool? on, bool ready)
    {
        Visible = on != null;
        box.Checked = on == true;
        this.ready = ready;
        // Disabling the focused box would hand the keyboard to another control.
        box.Enabled = ready || box.Focused;
    }
}

// The choices above a page's text, one under the other. In a small window they
// scroll rather than push the text and the buttons under them off the page.
internal sealed class ChoicesPanel : Panel
{
    readonly TableLayoutPanel rows = new() { ColumnCount = 1, Margin = Padding.Empty,
        AutoSize = true, AutoSizeMode = AutoSizeMode.GrowAndShrink };

    public ChoicesPanel(params Control[] choices)
    {
        Dock = DockStyle.Top;
        AutoSize = true;
        AutoScroll = true;
        Visible = false;
        rows.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        for (int row = 0; row < choices.Length; row++) rows.Controls.Add(choices[row], 0, row);
        Controls.Add(rows);
    }

    // The mouse wheel over a control that does not take it.
    internal void Wheel(HandledMouseEventArgs e) => OnMouseWheel(e);

    // A switch comes into view with the explanation under it, which the keyboard cannot reach by itself.
    protected override Point ScrollToControl(Control activeControl) =>
        base.ScrollToControl(activeControl.Parent as NotedSwitch ?? activeControl);

    int Needed(int width) => rows.GetPreferredSize(new Size(width, 0)).Height;

    public override Size GetPreferredSize(Size proposedSize) =>
        new(proposedSize.Width, Math.Min(Needed(proposedSize.Width), (Parent?.ClientSize.Height ?? int.MaxValue) / 2));

    protected override void OnLayout(LayoutEventArgs levent)
    {
        // A page that no longer scrolls goes back to its top first: AutoScroll counts the way it was scrolled as content.
        if (VScroll && Needed(Width) <= Height) AutoScrollPosition = Point.Empty;
        base.OnLayout(levent);
        // One pass can leave the bar of the size before it.
        if (VScroll != Needed(Width) > Height) base.OnLayout(levent);
    }

    public override LayoutEngine LayoutEngine => Placement.Instance;

    // Makes room for the scroll bar from the height there is, not from the bar that
    // is already shown: AutoScroll alone keeps a bar that it no longer needs.
    sealed class Placement : LayoutEngine
    {
        public static readonly Placement Instance = new();

        public override bool Layout(object container, LayoutEventArgs layoutEventArgs)
        {
            var panel = (ChoicesPanel)container;
            var width = panel.Width;
            var cut = panel.Needed(width) > panel.Height;
            if (cut) width -= SystemInformation.GetVerticalScrollBarWidthForDpi(panel.DeviceDpi);
            panel.rows.SetBounds(0, cut ? panel.AutoScrollPosition.Y : 0, width, panel.Needed(width));
            return true;
        }
    }
}
