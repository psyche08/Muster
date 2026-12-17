using Muster.App;

namespace Muster.Windows;

// Agents and Terminals use the same device order and overflow decision.
internal sealed class DeviceTabs : Panel
{
    readonly WorkspaceButton pickerButton = new() { Name = "DevicePicker", Capsule = true,
        BackColor = WorkspaceStyle.Track, ForeColor = WorkspaceStyle.Ink, AutoSize = false };
    readonly List<WorkspaceButton> choices = [];
    DevicePickerView? picker;
    string selected = "";
    public event Action<string>? Chosen;

    public DeviceTabs()
    {
        Dock = DockStyle.Top;
        AccessibleName = L.T("device_list");
        Controls.Add(pickerButton);
        pickerButton.Click += (_, _) =>
        {
            if (picker != null) DeviceMenu.Show(pickerButton, picker, selected, id => Chosen?.Invoke(id));
        };
    }

    public void Display(DevicePickerView? next, string id)
    {
        Visible = next is { Devices.Count: > 0 };
        if (next == null || next.Devices.Count == 0) { picker = null; return; }
        if (Equals(picker, next) && id == selected) return;
        SuspendLayout();
        selected = id;
        picker = next;
        pickerButton.AccessibleName = DeviceMenu.Label(next, id);
        pickerButton.Text = pickerButton.AccessibleName + "  ▾";
        foreach (var choice in choices) choice.Dispose();
        choices.Clear();
        void Add(string key, string text, DeviceChoice? device)
        {
            bool active = key == id || key == "*" && id == "";
            var button = new WorkspaceButton { Text = text, Tag = key, Capsule = true, Online = device?.Online,
                AccessibleDescription = device?.Detail, AutoSize = false,
                BackColor = active ? WorkspaceStyle.Selected : WorkspaceStyle.Track,
                ForeColor = active ? WorkspaceStyle.SelectedText : WorkspaceStyle.Ink };
            button.Click += (_, _) => Chosen?.Invoke(key);
            choices.Add(button);
            Controls.Add(button);
        }
        Add("*", L.T("device_all"), null);
        foreach (var device in next.Devices)
            if (!next.Overflow || device.DeviceId == id) Add(device.DeviceId, device.Name, device);
        ResumeLayout(true);
    }

    protected override void OnLayout(LayoutEventArgs e)
    {
        base.OnLayout(e);
        if (picker == null) return;
        int gap = LogicalToDeviceUnits(6);
        int height = Math.Max(pickerButton.Font.Height + LogicalToDeviceUnits(10), LogicalToDeviceUnits(32));
        Height = height + LogicalToDeviceUnits(14);
        int x = 0;
        foreach (var button in choices)
        {
            int width = TextRenderer.MeasureText(button.Text, button.Font).Width +
                LogicalToDeviceUnits(button.Online == null ? 26 : 30);
            button.SetBounds(x, 0, width, height);
            x += width + gap;
        }
        bool fits = x - gap <= ClientSize.Width;
        int pickerWidth = ClientSize.Width;
        if (picker.Overflow)
        {
            string count = L.F("device_online_count", picker.Online, picker.Devices.Count) + "  ▾";
            int countWidth = TextRenderer.MeasureText(count, pickerButton.Font).Width + LogicalToDeviceUnits(20);
            fits = x + countWidth <= ClientSize.Width;
            if (fits) pickerWidth = countWidth;
            pickerButton.Text = fits ? count : pickerButton.AccessibleName + "  ▾";
        }
        foreach (var button in choices) button.Visible = fits;
        pickerButton.Visible = !fits || picker.Overflow;
        pickerButton.SetBounds(fits ? ClientSize.Width - pickerWidth : 0, 0, pickerWidth, height);
    }
}

// The device switcher above Agents and Terminals (ADR 0389). Rust orders the
// devices (this one, online, offline) and says when there are too many for a
// menu; then a searchable list grouped by presence opens instead.
internal static class DeviceMenu
{
    internal static Color Presence(bool online) => online ? Color.FromArgb(52, 168, 83) : Color.FromArgb(150, 150, 150);
    static readonly Lazy<Bitmap> online = new(() => Dot(true)), offline = new(() => Dot(false));

    static Bitmap Dot(bool online)
    {
        var image = new Bitmap(16, 16);
        using var graphics = Graphics.FromImage(image);
        using var brush = new SolidBrush(Presence(online));
        graphics.SmoothingMode = System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
        graphics.FillEllipse(brush, 5, 5, 6, 6);
        return image;
    }

    internal static string Label(DevicePickerView? picker, string selected) =>
        L.F("device_filter", selected is "" or "*" ? L.T("device_all")
            : picker?.Devices.FirstOrDefault(d => d.DeviceId == selected)?.Name ?? selected) +
        (picker is { Overflow: true } ? " · " + L.F("device_online_count", picker.Online, picker.Devices.Count) : "");

    internal static ContextMenuStrip Create(DevicePickerView picker, string selected, Action<string> choose)
    {
        var menu = new ContextMenuStrip { ShowCheckMargin = true, ShowImageMargin = true };
        void Choice(string label, string id, string detail, Image? presence)
        {
            var item = new ToolStripMenuItem(label) { Checked = selected == id || id == "*" && selected == "",
                ShortcutKeyDisplayString = detail, Image = presence };
            item.Click += (_, _) => choose(id);
            menu.Items.Add(item);
        }
        Choice(L.T("device_all"), "*", "", null);
        bool? group = null;
        foreach (var device in picker.Devices)
        {
            if (group != device.Online) menu.Items.Add(new ToolStripSeparator());
            group = device.Online;
            Choice(device.Name, device.DeviceId, device.Detail, (device.Online ? online : offline).Value);
        }
        return menu;
    }

    // A menu below the anchor, or with overflow the searchable list.
    internal static void Show(Control anchor, DevicePickerView picker, string selected, Action<string> choose)
    {
        if (!picker.Overflow)
        {
            Create(picker, selected, choose).ShowBelow(anchor);
            return;
        }
        using var dialog = new DevicePickerDialog(picker, selected);
        dialog.PlaceBelow(anchor);
        if (dialog.ShowDialog(anchor.FindForm()) == DialogResult.OK && dialog.Chosen is {} id) choose(id);
    }
}

// Every device, searchable, online ones first (Rust's order), as the Mac's
// popover shows it.
internal sealed class DevicePickerDialog : Form
{
    internal enum Kind { Device, Header, Note }
    internal sealed record Row(string Name, string Detail, string Id, bool? Online, Kind Kind = Kind.Device)
    {
        public bool Choosable => Kind == Kind.Device;
        public override string ToString() => Detail.Length == 0 ? Name : $"{Name}, {Detail}";
    }

    readonly TextBox query = new() { Name = "DeviceSearch", AccessibleName = L.T("device_search"),
        PlaceholderText = L.T("device_search"), Dock = DockStyle.Top };
    readonly ListBox list = new() { Name = "DeviceChoices", AccessibleName = L.T("device_list"), Dock = DockStyle.Fill,
        IntegralHeight = false, DrawMode = DrawMode.OwnerDrawVariable, BorderStyle = BorderStyle.None };
    readonly DevicePickerView picker;
    readonly string selected;
    public string? Chosen { get; private set; }

    public DevicePickerDialog(DevicePickerView picker, string selected)
    {
        this.picker = picker;
        this.selected = selected is "" ? "*" : selected;
        Text = L.T("device_list");
        FormBorderStyle = FormBorderStyle.SizableToolWindow;
        StartPosition = FormStartPosition.CenterParent;
        ShowInTaskbar = false;
        MinimizeBox = MaximizeBox = false;
        AutoScaleDimensions = new SizeF(96, 96);
        AutoScaleMode = AutoScaleMode.Dpi;
        ClientSize = new Size(320, 420);
        MinimumSize = new Size(240, 200);
        Padding = new Padding(8);
        BackColor = list.BackColor = WorkspaceStyle.Canvas;
        var gap = new Panel { Dock = DockStyle.Top, Height = 6 };
        Controls.AddRange([list, gap, query]);
        ActiveControl = query;
        var strong = new Font(list.Font, FontStyle.Bold);
        Disposed += (_, _) => strong.Dispose();
        list.MeasureItem += (_, e) => e.ItemHeight = ((Row)list.Items[e.Index]).Choosable
            ? list.Font.Height * 2 + LogicalToDeviceUnits(10) : list.Font.Height + LogicalToDeviceUnits(10);
        list.DrawItem += (_, e) =>
        {
            if (e.Index < 0 || e.Index >= list.Items.Count) return;
            var row = (Row)list.Items[e.Index];
            bool focused = row.Choosable && (e.State & DrawItemState.Selected) != 0;
            Color ink = focused && SystemInformation.HighContrast ? SystemColors.HighlightText : WorkspaceStyle.Ink;
            using (var brush = new SolidBrush(focused ? (SystemInformation.HighContrast ? SystemColors.Highlight
                       : Color.FromArgb(230, 222, 214)) : list.BackColor))
                e.Graphics.FillRectangle(brush, e.Bounds);
            const TextFormatFlags flags = TextFormatFlags.SingleLine | TextFormatFlags.NoPrefix |
                TextFormatFlags.VerticalCenter | TextFormatFlags.EndEllipsis;
            var area = Rectangle.Inflate(e.Bounds, -LogicalToDeviceUnits(6), 0);
            if (!row.Choosable)
            {
                TextRenderer.DrawText(e.Graphics, row.Name, row.Kind == Kind.Header ? strong : list.Font,
                    area, WorkspaceStyle.Muted, flags);
                return;
            }
            int marker = LogicalToDeviceUnits(18);
            if (row.Online is {} up)
            {
                int size = LogicalToDeviceUnits(7);
                var dot = new Rectangle(area.Left + (marker - size) / 2, area.Top + (area.Height - size) / 2, size, size);
                using var brush = new SolidBrush(DeviceMenu.Presence(up));
                e.Graphics.SmoothingMode = System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
                e.Graphics.FillEllipse(brush, dot);
            }
            int check = LogicalToDeviceUnits(22);
            var text = new Rectangle(area.Left + marker + LogicalToDeviceUnits(4), area.Top,
                area.Width - marker - check - LogicalToDeviceUnits(4), area.Height / 2);
            text.Y += LogicalToDeviceUnits(3);
            TextRenderer.DrawText(e.Graphics, row.Name, row.Id == this.selected ? strong : list.Font, text, ink, flags);
            text.Y += text.Height - LogicalToDeviceUnits(4);
            TextRenderer.DrawText(e.Graphics, row.Detail, WorkspaceStyle.MetadataFont, text,
                focused ? ink : WorkspaceStyle.Muted, flags);
            if (row.Id == this.selected)
                TextRenderer.DrawText(e.Graphics, "✓", list.Font,
                    new Rectangle(area.Right - check, area.Top, check, area.Height), ink, flags);
        };
        list.MouseClick += (_, e) =>
        {
            int i = list.IndexFromPoint(e.Location);
            if (e.Button == MouseButtons.Left && i >= 0) Choose((Row)list.Items[i]);
        };
        list.KeyDown += (_, e) =>
        {
            if (e.KeyData != Keys.Enter) return;
            e.SuppressKeyPress = true;
            Choose(list.SelectedItem as Row);
        };
        query.TextChanged += (_, _) => Rebuild();
        query.KeyDown += (_, e) =>
        {
            int first = Rows.FindIndex(r => r.Choosable);
            if (e.KeyData == Keys.Enter)
            {
                e.SuppressKeyPress = true;
                if (first >= 0) Choose((Row)list.Items[first]);
            }
            else if (e.KeyData == Keys.Down && first >= 0)
            {
                e.Handled = true;
                list.SelectedIndex = list.SelectedItem is Row { Choosable: true } ? list.SelectedIndex : first;
                list.Focus();
            }
        };
        Rebuild();
    }

    internal List<Row> Rows => list.Items.Cast<Row>().ToList();

    public void PlaceBelow(Control anchor)
    {
        StartPosition = FormStartPosition.Manual;
        var area = System.Windows.Forms.Screen.FromControl(anchor).WorkingArea;
        var origin = anchor.PointToScreen(new Point(0, anchor.Height));
        Location = new Point(Math.Clamp(origin.X, area.Left, Math.Max(area.Left, area.Right - Width)),
                             Math.Clamp(origin.Y, area.Top, Math.Max(area.Top, area.Bottom - Height)));
    }

    protected override bool ProcessDialogKey(Keys keyData)
    {
        if (keyData != Keys.Escape) return base.ProcessDialogKey(keyData);
        DialogResult = DialogResult.Cancel;
        return true;
    }

    void Choose(Row? row)
    {
        if (row is not { Choosable: true }) return;
        Chosen = row.Id;
        DialogResult = DialogResult.OK;
    }

    void Rebuild()
    {
        string q = query.Text.Trim();
        bool Matches(DeviceChoice d) => q.Length == 0 || d.Name.Contains(q, StringComparison.CurrentCultureIgnoreCase) ||
            d.Detail.Contains(q, StringComparison.CurrentCultureIgnoreCase);
        var matches = picker.Devices.Where(Matches).ToList();
        var rows = new List<Row>();
        if (q.Length == 0) rows.Add(new(L.T("device_all"), L.T("device_all_detail"), "*", null));
        void Group(string title, List<DeviceChoice> devices)
        {
            if (devices.Count == 0) return;
            rows.Add(new($"{title} · {devices.Count}", "", "", null, Kind.Header));
            rows.AddRange(devices.Select(d => new Row(d.Name, d.Detail, d.DeviceId, d.Online)));
        }
        Group(L.T("device_online"), matches.Where(d => d.Online).ToList());
        Group(L.T("device_offline"), matches.Where(d => !d.Online).ToList());
        if (matches.Count == 0 && q.Length > 0) rows.Add(new(L.F("device_no_match", q), "", "", null, Kind.Note));
        list.BeginUpdate();
        try
        {
            list.Items.Clear();
            list.Items.AddRange(rows.ToArray());
            list.SelectedIndex = rows.FindIndex(r => r.Choosable && r.Id == selected);
        }
        finally { list.EndUpdate(); }
    }
}
