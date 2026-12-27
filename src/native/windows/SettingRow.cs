namespace Muster.Windows;

// One setting: its label beside its control, or above it where both do not fit.
internal sealed class SettingRow : Panel
{
    readonly Label label;
    readonly Control control;

    public SettingRow(string text, Control control)
    {
        this.control = control;
        label = new() { Text = text, UseMnemonic = false };
        Dock = DockStyle.Fill;
        AutoSize = true;
        Margin = Padding.Empty;
        Controls.AddRange([label, control]);
    }

    public void Rename(string text) => label.Text = text;

    // The height at this width; `move` also places both.
    int Fit(int width, bool move)
    {
        int side = LogicalToDeviceUnits(170), most = LogicalToDeviceUnits(240);
        bool beside = width >= side + most;
        int across = Math.Min(width, most), words = beside ? side : width;
        int text = label.GetPreferredSize(new Size(words, 0)).Height, field = control.GetPreferredSize(new Size(across, 0)).Height;
        int height = beside ? Math.Max(text, field) : text + field;
        if (move)
        {
            label.SetBounds(0, beside ? (height - text) / 2 : 0, words, text);
            control.SetBounds(beside ? side : 0, beside ? (height - field) / 2 : text, across, field);
        }
        return height + LogicalToDeviceUnits(4);
    }

    public override Size GetPreferredSize(Size proposedSize)
    {
        int width = Math.Min(proposedSize.Width > 1 ? proposedSize.Width : int.MaxValue, LogicalToDeviceUnits(170 + 240));
        return new(width, Fit(width, move: false));
    }

    protected override void OnLayout(LayoutEventArgs e)
    {
        base.OnLayout(e);
        if (ClientSize.Width > 0) Fit(ClientSize.Width, move: true);
    }
}

// A closed list on a page that scrolls. Windows would let the mouse wheel
// change its choice, which a settings page saves at once.
internal sealed class SettingPicker : ComboBox
{
    const int Command = 0x2111, SelectionCancelled = 10; // WM_REFLECT + WM_COMMAND, CBN_SELENDCANCEL

    int opened;
    bool cancelled;

    public SettingPicker() => DropDownStyle = ComboBoxStyle.DropDownList;

    /// <summary>A row was chosen: in the closed list, or as the one an open list closes on. Walking an open list
    /// with the arrow keys chooses nothing until then. A click can raise it twice.</summary>
    public event Action? Chosen;

    protected override void OnSelectedIndexChanged(EventArgs e)
    {
        base.OnSelectedIndexChanged(e);
        if (!DroppedDown && !cancelled) Chosen?.Invoke();
    }

    protected override void OnDropDownClosed(EventArgs e)
    {
        base.OnDropDownClosed(e);
        // After an arrow key Windows keeps the row on Escape, or when the focus leaves the open list.
        if (cancelled) SelectedIndex = opened;
        else if (SelectedIndex != opened) Chosen?.Invoke();
        cancelled = false;
    }

    protected override void WndProc(ref Message m)
    {
        if (m.Msg == Command && (m.WParam >> 16 & 0xFFFF) == SelectionCancelled) cancelled = true;
        base.WndProc(ref m);
    }

    protected override void OnMouseWheel(MouseEventArgs e)
    {
        base.OnMouseWheel(e);
        if (DroppedDown || e is not HandledMouseEventArgs wheel) return;
        var page = Parent;
        while (page is not (null or ChoicesPanel)) page = page.Parent;
        (page as ChoicesPanel)?.Wheel(wheel);
        wheel.Handled = true;
    }

    // The open list shows its choices whole, however narrow the page is.
    protected override void OnDropDown(EventArgs e)
    {
        base.OnDropDown(e);
        opened = SelectedIndex;
        cancelled = false;
        int widest = Items.Cast<object>().Select(item => TextRenderer.MeasureText(GetItemText(item), Font).Width).DefaultIfEmpty().Max();
        DropDownWidth = Math.Max(Width, widest + LogicalToDeviceUnits(8));
    }
}
