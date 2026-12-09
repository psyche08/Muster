using Muster.App;
using Muster.V1;
using Kind = Muster.App.AgentCatalogAction.Types.Kind;

namespace Muster.Windows;

internal sealed class AgentSidebar : UserControl
{
    sealed record Entry(string Section, string Label, Intent Action, AgentCatalogRow? Row = null, AgentSession? Session = null)
    {
        public override string ToString() => Label;
        public bool Matches(Entry? other) => other != null && Section == other.Section && Action.Equals(other.Action);
    }

    readonly TextBox query = new() { Name = "AgentSearch", AccessibleName = L.T("agent_search_sessions"),
        PlaceholderText = L.T("agent_search_sessions"), Dock = DockStyle.Top };
    readonly FlowLayoutPanel buttons = new() { AutoSize = true, Dock = DockStyle.Top };
    readonly TextBox status = new() { Name = "AgentCatalogStatus", AccessibleName = L.T("agent_catalog_status"),
        Dock = DockStyle.Top, Multiline = true, ReadOnly = true, WordWrap = true,
        ScrollBars = ScrollBars.Vertical, Visible = false };
    readonly ListBox list = new() { Name = "AgentSessions", AccessibleName = L.T("agent_sessions"),
        Dock = DockStyle.Fill, HorizontalScrollbar = true, IntegralHeight = false };
    readonly Button create, device, clear, more;
    readonly ContextMenuStrip menu = new();
    AgentsView? view;
    DevicePickerView? devices;
    NewSessionDialog? newSession;
    Entry? pressed;
    (string Device, string Session)? shown;

    public event Action<Intent>? Intent;

    public AgentSidebar()
    {
        BackColor = WorkspaceStyle.Sidebar;
        Padding = new Padding(12, 12, 12, 10);
        list.BackColor = BackColor;
        list.BorderStyle = BorderStyle.None;
        list.DrawMode = DrawMode.OwnerDrawFixed;
        list.HorizontalScrollbar = false;
        var strong = new Font(list.Font, FontStyle.Bold);
        void SizeRows() => list.ItemHeight = list.Font.Height * 2 + LogicalToDeviceUnits(8);
        SizeRows();
        DpiChangedAfterParent += (_, _) => SizeRows();
        Disposed += (_, _) => strong.Dispose();
        list.DrawItem += (_, e) =>
        {
            if (e.Index < 0 || e.Index >= list.Items.Count) return;
            var entry = (Entry)list.Items[e.Index];
            bool selected = (e.State & DrawItemState.Selected) != 0;
            Color ink = selected && SystemInformation.HighContrast ? SystemColors.HighlightText : WorkspaceStyle.Ink;
            using var brush = new SolidBrush(selected ? (SystemInformation.HighContrast ? SystemColors.Highlight : Color.FromArgb(230, 222, 214)) : BackColor);
            e.Graphics.FillRectangle(brush, e.Bounds);
            var area = Rectangle.Inflate(e.Bounds, -LogicalToDeviceUnits(8), 0);
            const TextFormatFlags flags = TextFormatFlags.SingleLine | TextFormatFlags.NoPrefix |
                TextFormatFlags.VerticalCenter | TextFormatFlags.EndEllipsis;
            var session = entry.Row?.Session ?? entry.Session;
            if (session == null)
                TextRenderer.DrawText(e.Graphics, entry.Label.Trim(), entry.Action.AgentCatalogAction?.Kind == Kind.ToggleSection ? strong : list.Font,
                    area, ink, flags);
            else
            {
                string meta = string.Join(" · ", new[] { session.DeviceName, entry.Row?.SourceLabel, entry.Row?.LaunchLabel }
                    .Where(t => !string.IsNullOrWhiteSpace(t)).Distinct());
                var line = area;
                if (meta.Length > 0) { line.Y += LogicalToDeviceUnits(3); line.Height = list.Font.Height + 1; }
                TextRenderer.DrawText(e.Graphics, session.Title, selected ? strong : list.Font, line, ink, flags);
                if (meta.Length > 0)
                {
                    line.Y += line.Height;
                    TextRenderer.DrawText(e.Graphics, meta, WorkspaceStyle.MetadataFont, line, selected ? ink : WorkspaceStyle.Muted, flags);
                }
            }
            e.DrawFocusRectangle();
        };
        AccessibleName = L.T("agent_directory");
        Controls.AddRange([list, status, buttons, query, WorkspaceStyle.DirectoryHeading(L.T("agent_sessions_heading"))]);
        Button Add(string label, Action click)
        {
            var button = new Button { Text = label, AutoSize = true };
            WorkspaceStyle.StyleButton(button);
            button.Click += (_, _) => click();
            buttons.Controls.Add(button);
            return button;
        }
        var searchRow = new TableLayoutPanel { Dock = DockStyle.Top, AutoSize = true, ColumnCount = 2 };
        searchRow.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        searchRow.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        var submitSearch = Add(L.T("common_search"), () => Search(query.Text));
        int searchIndex = Controls.GetChildIndex(query);
        Controls.Add(searchRow);
        Controls.SetChildIndex(searchRow, searchIndex);
        query.Anchor = AnchorStyles.Left | AnchorStyles.Right;
        query.Dock = DockStyle.None;
        searchRow.Controls.Add(query, 0, 0);
        searchRow.Controls.Add(submitSearch, 1, 0);
        clear = Add(L.T("agent_clear_search"), () => { query.Clear(); Search(""); });
        more = Add(L.T("agent_more_results"), () => Intent?.Invoke(Catalog(Kind.SearchMore)));
        device = Add(L.T("common_device"), ChooseDevice);
        create = Add(L.T("agent_new_session"), CreateSession);
        query.KeyDown += (_, e) =>
        {
            if (e.KeyData != Keys.Enter) return;
            e.SuppressKeyPress = true;
            Search(query.Text);
        };
        list.KeyDown += (_, e) =>
        {
            if (e.KeyData != Keys.Enter) return;
            e.SuppressKeyPress = true;
            if (list.SelectedItem is Entry row) Intent?.Invoke(row.Action);
        };
        list.MouseDown += (_, e) =>
        {
            int i = list.IndexFromPoint(e.Location);
            pressed = e.Button == MouseButtons.Left && i >= 0 ? (Entry)list.Items[i] : null;
            if (e.Button == MouseButtons.Right) list.SelectedIndex = i;
        };
        list.MouseClick += (_, e) =>
        {
            int i = list.IndexFromPoint(e.Location);
            if (e.Button == MouseButtons.Left && i >= 0 && list.Items[i] is Entry row && row.Matches(pressed))
                Intent?.Invoke(row.Action);
            pressed = null;
        };
        list.ContextMenuStrip = menu;
        menu.Opening += (_, e) =>
        {
            while (menu.Items.Count > 0) menu.Items[0].Dispose();
            if (list.SelectedItem is Entry { Row: {} row })
                AgentRowMenu.Populate(menu, row, action => Intent?.Invoke(action));
            e.Cancel = menu.Items.Count == 0;
        };
        status.BackColor = BackColor;
        status.ForeColor = WorkspaceStyle.Muted;
        status.Font = WorkspaceStyle.SecondaryFont;
        status.BorderStyle = BorderStyle.None;
        status.TextChanged += (_, _) => SizeStatus();
        status.FontChanged += (_, _) => SizeStatus();
        Resize += (_, _) => SizeStatus();
        Disposed += (_, _) => menu.Dispose();
    }

    void SizeStatus()
    {
        if (status.TextLength == 0) return;
        int width = Math.Max(1, ClientSize.Width - Padding.Horizontal - SystemInformation.VerticalScrollBarWidth - LogicalToDeviceUnits(8));
        var size = TextRenderer.MeasureText(status.Text, status.Font, new Size(width, int.MaxValue),
            TextFormatFlags.WordBreak | TextFormatFlags.TextBoxControl | TextFormatFlags.NoPrefix);
        status.Height = Math.Clamp(size.Height, status.Font.Height, status.Font.Height * 4) + LogicalToDeviceUnits(8);
    }

    static Intent Catalog(Kind kind, string value = "") =>
        new() { AgentCatalogAction = new() { Kind = kind, Value = value } };

    void Search(string text) => Intent?.Invoke(Catalog(Kind.Search, text));

    void ChooseDevice()
    {
        if (view == null || devices == null) return;
        DeviceMenu.Show(device, devices, view.DeviceId, id => Intent?.Invoke(new() { OpenAgents = new() { DeviceId = id } }));
    }

    // The form re-renders from each view while it is open: Rust answers its
    // selections and folder listings asynchronously.
    void CreateSession()
    {
        if (view?.NewSession is not { Devices.Count: > 0 } form || newSession != null) return;
        using var dialog = new NewSessionDialog(form, view.NativeCreateDraft, intent => Intent?.Invoke(intent));
        newSession = dialog;
        try { dialog.ShowDialog(FindForm()); }
        finally { newSession = null; }
    }

    static IEnumerable<Entry> Entries(AgentsView agents)
    {
        static Intent Open(AgentSession session) =>
            new() { OpenAgent = new() { Session = session.Id, DeviceId = session.DeviceId } };
        foreach (var section in agents.Sections)
        {
            yield return new(section.Key, $"{(section.Expanded ? "−" : "+")} {section.Title} ({section.Count})",
                Catalog(Kind.ToggleSection, section.Key));
            foreach (var row in section.Rows)
            {
                if (row.Session is not {} session) continue;
                yield return new(section.Key, $"    {session.Title}    {row.SourceLabel}    {row.LaunchLabel}", Open(session), row);
                if (row.Expandable)
                    yield return new(section.Key, "      " + (row.Expanded ? L.T("agent_collapse_replies") : L.T("agent_expand_replies")),
                        Catalog(Kind.ToggleFamily, row.Key));
            }
            if (section.Expanded && section.HasMore && !section.LoadingMore)
                yield return new(section.Key, "    " + L.T("agent_load_more"), Catalog(Kind.LoadMore, section.Key));
        }
        if (agents.Sections.Count == 0)
            foreach (var session in agents.Sessions)
                yield return new("", $"{session.Title}    {session.DeviceName}", Open(session), Session: session);
    }

    int Index(Predicate<Entry> matches)
    {
        for (int i = 0; i < list.Items.Count; i++)
            if (matches((Entry)list.Items[i])) return i;
        return -1;
    }

    public void Display(AgentsView? next, DevicePickerView? picker, (string Device, string Session)? active)
    {
        var old = view;
        view = next;
        devices = picker;
        newSession?.Display(next?.NewSession);
        if (next == null)
        {
            if (old != null) { list.Items.Clear(); query.Clear(); status.Clear(); status.Visible = false; }
            pressed = null;
            shown = null;
            return;
        }
        if (old?.Query != next.Query) query.Text = next.Query;
        clear.Visible = next.Query.Length > 0;
        more.Visible = next.SearchHasMore && !next.Searching;
        device.Visible = devices is { Devices.Count: > 0 };
        device.Text = DeviceMenu.Label(devices, next.DeviceId);
        bool creating = next.NewSession?.Creating == true;
        create.Visible = next.NewSession is { Devices.Count: > 0 };
        create.Enabled = !creating;
        create.Text = creating ? L.T("agent_creating_session") : L.T("agent_new_session");
        var notices = next.SearchNotices.Concat(next.Errors).ToList();
        if (next.Searching) notices.Add(L.T("agent_searching"));
        else if (next.Loading) notices.Add(L.T("agent_loading_sessions"));
        var message = string.Join(Environment.NewLine, notices);
        if (status.Text != message) status.Text = message;
        status.Visible = message.Length > 0;

        int ActiveIndex() => active is {} key ? Index(e => e.Action.OpenAgent is {} open &&
            open.DeviceId == key.Device && open.Session == key.Session) : -1;
        bool scopeChanged = old?.DeviceId != next.DeviceId || old?.Query != next.Query;
        if (scopeChanged) pressed = null;
        if (scopeChanged || old == null || !old.Sections.Equals(next.Sections) ||
            next.Sections.Count == 0 && !old.Sessions.Equals(next.Sessions))
        {
            var selected = list.SelectedItem as Entry;
            var top = list.TopIndex >= 0 && list.TopIndex < list.Items.Count ? (Entry)list.Items[list.TopIndex] : null;
            list.BeginUpdate();
            try
            {
                list.Items.Clear();
                list.Items.AddRange(Entries(next).ToArray());
                bool keep = !scopeChanged && active == shown;
                int selection = keep ? Index(e => e.Matches(selected)) : -1;
                list.SelectedIndex = selection >= 0 ? selection : ActiveIndex();
                if (keep && top != null)
                {
                    int first = Index(e => e.Matches(top));
                    if (first >= 0) list.TopIndex = first;
                }
            }
            finally { list.EndUpdate(); }
        }
        else if (active != shown && active != null)
            list.SelectedIndex = ActiveIndex();
        shown = active;
    }
}
