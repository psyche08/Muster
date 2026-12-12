using Muster.App;
using Muster.V1;

namespace Muster.Windows;

/// A presentation of the shared directory. The host chooses the available
/// launch targets and Rust checks the source and session before dispatch.
internal sealed class TerminalDirectory : UserControl
{
    sealed record Entry(string Device, string Id, string Title, string Detail)
    {
        public override string ToString() => $"{Title}, {Detail}";
    }

    readonly Button device, details, create;
    readonly ListBox list = new() { Name = "TerminalSessions", AccessibleName = L.T("common_terminals"),
        Dock = DockStyle.Fill, IntegralHeight = false, DrawMode = DrawMode.OwnerDrawFixed,
        BorderStyle = BorderStyle.None, BackColor = WorkspaceStyle.Canvas };
    readonly Label empty = new() { Name = "TerminalEmpty", Dock = DockStyle.Fill, ForeColor = WorkspaceStyle.Muted,
        TextAlign = ContentAlignment.MiddleCenter, UseMnemonic = false };
    readonly TextBox errors = new() { Name = "TerminalErrors", Dock = DockStyle.Top, ReadOnly = true, Multiline = true,
        ScrollBars = ScrollBars.Vertical, BorderStyle = BorderStyle.None, BackColor = WorkspaceStyle.Sidebar,
        ForeColor = WorkspaceStyle.Ink, Font = WorkspaceStyle.SecondaryFont, AccessibleName = L.T("terminal_errors") };
    readonly Font strong = new(WorkspaceStyle.BodyFont, FontStyle.Bold);
    TerminalsView? view;
    DevicePickerView? devices;
    Entry? pressed;
    public event Action<Intent>? Intent;
    public event Action? Sharing;

    public TerminalDirectory()
    {
        Name = "TerminalDirectory";
        BackColor = WorkspaceStyle.Canvas;
        var bar = new FlowLayoutPanel { AutoSize = true, Dock = DockStyle.Top, Padding = new Padding(0, 6, 0, 12) };
        Button Add(string name, string text, Action click)
        {
            var button = new Button { Name = name, Text = text, AutoSize = true, UseMnemonic = false };
            WorkspaceStyle.StyleButton(button);
            button.Click += (_, _) => click();
            bar.Controls.Add(button);
            return button;
        }
        device = Add("TerminalDevice", L.T("common_device"), ChooseDevice);
        create = Add("TerminalCreate", L.T("terminal_new_window") + "  ▾", ShowSources);
        create.BackColor = WorkspaceStyle.Selected;
        create.ForeColor = WorkspaceStyle.SelectedText;
        details = Add("TerminalDetails", L.T("device_details"), () =>
        {
            if (view != null) Intent?.Invoke(new() { SelectDevice = new() { DeviceId = view.DeviceId } });
        });
        Add("TerminalSharing", L.T("settings_group_sharing"), () => Sharing?.Invoke());
        Controls.AddRange([list, empty, errors, bar]);
        list.DrawItem += DrawSession;
        list.MouseDown += (_, e) =>
        {
            int i = list.IndexFromPoint(e.Location);
            pressed = e.Button == MouseButtons.Left && i >= 0 ? (Entry)list.Items[i] : null;
        };
        list.MouseClick += (_, e) =>
        {
            int i = list.IndexFromPoint(e.Location);
            if (e.Button == MouseButtons.Left && i >= 0 && list.Items[i] is Entry item && item == pressed)
                Open(item);
            pressed = null;
        };
        list.KeyDown += (_, e) =>
        {
            if (e.KeyData != Keys.Enter || list.SelectedItem is not Entry item) return;
            e.SuppressKeyPress = true;
            Open(item);
        };
        void SizeRows() => list.ItemHeight = Math.Min(255, strong.Height + WorkspaceStyle.MetadataFont.Height + LogicalToDeviceUnits(26));
        HandleCreated += (_, _) => SizeRows();
        DpiChangedAfterParent += (_, _) => SizeRows();
        Disposed += (_, _) => strong.Dispose();
    }

    void Open(Entry item) => Intent?.Invoke(new() { OpenTerminal = new() { DeviceId = item.Device, Session = item.Id } });

    static string SourceName(string source) => source switch
    {
        "windows-terminal" => "Windows Terminal", "iterm2" => "iTerm2", "ghostty" => "Ghostty", // i18n: app names
        "pty" => "PTY", "ssh" => "SSH", _ => source
    };

    void ChooseDevice()
    {
        if (view == null || devices == null) return;
        DeviceMenu.Show(device, devices, view.DeviceId, id => Intent?.Invoke(new() { OpenTerminals = new() { DeviceId = id } }));
    }

    void ShowSources() => SourceMenu().ShowBelow(create);

    internal ContextMenuStrip SourceMenu()
    {
        var menu = new ContextMenuStrip();
        if (view == null) return menu;
        var host = view.DeviceId;
        foreach (var source in view.Sources)
        {
            menu.Items.Add(L.F("terminal_open_in", source.Label.Replace("&", "&&")), null, (_, _) =>
            {
                if (Visible && create.Enabled && view?.DeviceId == host && view.Sources.Contains(source))
                    Intent?.Invoke(new() { TerminalCreate = new() { Source = source.Source } });
            });
        }
        return menu;
    }

    public void Display(TerminalsView? next, DevicePickerView? picker, bool busy)
    {
        devices = picker;
        view = next;
        Visible = next != null;
        if (next == null)
        {
            pressed = null;
            list.Items.Clear();
            errors.Clear();
            return;
        }
        device.Visible = picker is { Devices.Count: > 0 };
        device.Text = DeviceMenu.Label(picker, next.DeviceId) + "  ▾";
        details.Visible = next.DeviceId is not ("" or "*");
        create.Visible = next.CanCreate;
        create.Enabled = next.CanCreate && !busy;
        errors.Visible = next.Errors.Count != 0;
        errors.Height = errors.Font.Height * Math.Clamp(next.Errors.Count + 1, 2, 4);
        string report = string.Join(Environment.NewLine, next.Errors);
        if (errors.Text != report) errors.Text = report;
        empty.Visible = next.Sessions.Count == 0;
        empty.Text = next.Loading ? L.T("terminal_loading_list") : L.T("terminal_none") +
            (next.Errors.Count != 0 ? "" : Environment.NewLine + (next.CanCreate ? L.T("terminal_create_hint") : L.T("terminal_device_hint")));
        list.Visible = next.Sessions.Count > 0;
        var rows = next.Sessions.Select(s => new Entry(s.DeviceId, s.Id, s.Title.Length > 0 ? s.Title : s.Id,
            $"{s.DeviceName}  ·  {SourceName(s.Source)}  ·  {s.Cols}×{s.Rows}")).ToArray();
        if (rows.SequenceEqual(list.Items.Cast<Entry>())) return;
        var chosen = list.SelectedItem as Entry;
        list.BeginUpdate();
        list.Items.Clear();
        list.Items.AddRange(rows);
        if (chosen != null)
            list.SelectedIndex = Array.FindIndex(rows, r => r.Device == chosen.Device && r.Id == chosen.Id);
        list.EndUpdate();
    }

    void DrawSession(object? sender, DrawItemEventArgs e)
    {
        if (e.Index < 0 || e.Index >= list.Items.Count || list.Items[e.Index] is not Entry item) return;
        bool selected = (e.State & DrawItemState.Selected) != 0;
        Color ink = selected ? WorkspaceStyle.SelectedText : WorkspaceStyle.Ink;
        using var paper = new SolidBrush(selected ? WorkspaceStyle.Selected : BackColor);
        e.Graphics.FillRectangle(paper, e.Bounds);
        int pad = LogicalToDeviceUnits(12), side = LogicalToDeviceUnits(34);
        var icon = new Rectangle(pad, e.Bounds.Top + (e.Bounds.Height - side) / 2, side, side);
        using var tile = new SolidBrush(selected ? WorkspaceStyle.Canvas : WorkspaceStyle.Selected);
        e.Graphics.FillRectangle(tile, icon);
        const TextFormatFlags flags = TextFormatFlags.SingleLine | TextFormatFlags.NoPrefix |
            TextFormatFlags.VerticalCenter | TextFormatFlags.EndEllipsis;
        TextRenderer.DrawText(e.Graphics, ">_", strong, icon, selected ? WorkspaceStyle.Ink : WorkspaceStyle.SelectedText,
            flags | TextFormatFlags.HorizontalCenter);
        int left = icon.Right + pad;
        var line = new Rectangle(left, e.Bounds.Top + LogicalToDeviceUnits(10), e.Bounds.Width - left - pad, strong.Height + 2);
        TextRenderer.DrawText(e.Graphics, item.Title, strong, line, ink, flags);
        line.Y = line.Bottom + LogicalToDeviceUnits(2);
        line.Height = WorkspaceStyle.MetadataFont.Height + 2;
        TextRenderer.DrawText(e.Graphics, item.Detail, WorkspaceStyle.MetadataFont, line, selected ? ink : WorkspaceStyle.Muted, flags);
        using var pen = new Pen(WorkspaceStyle.Edge);
        e.Graphics.DrawLine(pen, left, e.Bounds.Bottom - 1, e.Bounds.Right, e.Bounds.Bottom - 1);
        e.DrawFocusRectangle();
    }
}
