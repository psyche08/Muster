using Muster.App;
using Muster.V1;
using Kind = Muster.App.AgentCatalogAction.Types.Kind;

namespace Muster.Windows;

internal sealed class AgentSidebar : UserControl
{
    // BeginUpdate defers the ListBox paint but still exposes individual
    // WM_DRAWITEM calls once it resumes. Present all visible rows together.
    sealed class SessionList : ListBox
    {
        protected override void WndProc(ref Message m)
        {
            if (m.Msg == 0x0014) { m.Result = 1; return; } // WM_ERASEBKGND
            if (m.Msg == 0x000F && ClientSize.Width > 0 && ClientSize.Height > 0)
            {
                BufferedClient.Paint(this, 0, dc =>
                {
                    var print = Message.Create(Handle, 0x0318, dc, 4); // WM_PRINTCLIENT, PRF_CLIENT
                    base.WndProc(ref print);
                });
                return;
            }
            base.WndProc(ref m);
        }
    }

    sealed record Entry(string Section, string Label, Intent Action, AgentCatalogRow? Row = null, AgentSession? Session = null,
        AgentCatalogSection? Group = null)
    {
        public override string ToString() => Label;
        public bool Matches(Entry? other) => other != null && Section == other.Section && Action.Equals(other.Action);
    }

    internal readonly TableLayoutPanel SearchBar = new() { Name = "AgentSearchBar", BackColor = WorkspaceStyle.Canvas,
        ColumnCount = 3, RowCount = 1, Anchor = AnchorStyles.Right, Visible = false };
    readonly TextBox query = new() { Name = "AgentSearch", AccessibleName = L.T("agent_search_sessions"),
        PlaceholderText = L.T("agent_search_sessions"), BorderStyle = BorderStyle.None, Anchor = AnchorStyles.Left | AnchorStyles.Right };
    readonly FlowLayoutPanel buttons = new() { AutoSize = true, Dock = DockStyle.Top };
    readonly TextBox status = new() { Name = "AgentCatalogStatus", AccessibleName = L.T("agent_catalog_status"),
        Dock = DockStyle.Top, Multiline = true, ReadOnly = true, WordWrap = true,
        ScrollBars = ScrollBars.Vertical, Visible = false };
    readonly SessionList list = new() { Name = "AgentSessions", AccessibleName = L.T("agent_sessions"),
        Dock = DockStyle.Fill, HorizontalScrollbar = true, IntegralHeight = false };
    readonly Button create, more, clear;
    readonly DeviceTabs devices = new();
    readonly Label empty = new() { Dock = DockStyle.Fill, ForeColor = WorkspaceStyle.Muted,
        TextAlign = ContentAlignment.MiddleCenter, Visible = false };
    readonly ContextMenuStrip menu = new();
    AgentsView? view;
    NewSessionDialog? newSession;
    Entry? pressed;
    bool pressedDisclosure;
    (string Device, string Session)? shown;

    public event Action<Intent>? Intent;
    // The window's End process confirmation (ADR 0540): true sends End for the row key given; without a handler
    // nothing is confirmed.
    public event Func<string, bool>? ConfirmEndProcess;

    public AgentSidebar()
    {
        BackColor = WorkspaceStyle.Sidebar;
        Padding = new Padding(LogicalToDeviceUnits(10));
        ResizeRedraw = true;
        Paint += (_, e) =>
        {
            using var divider = new Pen(WorkspaceStyle.Edge);
            e.Graphics.DrawLine(divider, Width - 1, 0, Width - 1, Height);
        };
        list.BackColor = BackColor;
        list.BorderStyle = BorderStyle.None;
        list.DrawMode = DrawMode.OwnerDrawVariable;
        list.HorizontalScrollbar = false;
        var strong = new Font(WorkspaceStyle.SecondaryFont, FontStyle.Bold);
        list.MeasureItem += (_, e) =>
        {
            if (e.Index < 0 || e.Index >= list.Items.Count) return;
            var item = (Entry)list.Items[e.Index];
            bool shortRow = item.Group is { Subtitle.Length: 0 } || item.Action.AgentCatalogAction?.Kind == Kind.LoadMore;
            e.ItemHeight = shortRow ? Math.Max(strong.Height, LogicalToDeviceUnits(28))
                : Math.Max(list.Font.Height * 2 + LogicalToDeviceUnits(10), LogicalToDeviceUnits(50));
        };
        Disposed += (_, _) => strong.Dispose();
        list.DrawItem += (_, e) =>
        {
            if (e.Index < 0 || e.Index >= list.Items.Count) return;
            var entry = (Entry)list.Items[e.Index];
            bool selected = (e.State & DrawItemState.Selected) != 0;
            Color ink = selected && SystemInformation.HighContrast ? SystemColors.HighlightText : WorkspaceStyle.Ink;
            using var brush = new SolidBrush(BackColor);
            e.Graphics.FillRectangle(brush, e.Bounds);
            if (selected) WorkspaceStyle.FillRounded(e.Graphics, Rectangle.Inflate(e.Bounds, 0, -LogicalToDeviceUnits(1)),
                WorkspaceStyle.Tint, LogicalToDeviceUnits(8));
            var area = Rectangle.Inflate(e.Bounds, -LogicalToDeviceUnits(6), 0);
            const TextFormatFlags flags = TextFormatFlags.SingleLine | TextFormatFlags.NoPrefix |
                TextFormatFlags.VerticalCenter | TextFormatFlags.EndEllipsis;
            var session = entry.Row?.Session ?? entry.Session;
            Color secondary = selected ? ink : WorkspaceStyle.Muted;
            if (entry.Group is {} group)
            {
                string count = group.Count.ToString();
                TextRenderer.DrawText(e.Graphics, count, WorkspaceStyle.MetadataFont, area, secondary, flags | TextFormatFlags.Right);
                area.Width -= TextRenderer.MeasureText(count, WorkspaceStyle.MetadataFont).Width + LogicalToDeviceUnits(6);
                var heading = area;
                if (group.Subtitle.Length > 0) heading.Height /= 2;
                TextRenderer.DrawText(e.Graphics, (group.Expanded ? "⌄  " : "›  ") + group.Title, strong, heading, ink, flags);
                if (group.Subtitle.Length > 0)
                {
                    heading.Y += heading.Height;
                    TextRenderer.DrawText(e.Graphics, group.Subtitle, WorkspaceStyle.MetadataFont, heading, secondary, flags);
                }
            }
            else if (session == null)
                TextRenderer.DrawText(e.Graphics, entry.Label.Trim(), WorkspaceStyle.SecondaryFont, area,
                    selected && SystemInformation.HighContrast ? ink : WorkspaceStyle.Selected, flags);
            else
            {
                if (entry.Row is { Expandable: true } family)
                {
                    var arrow = Disclosure(e.Bounds);
                    TextRenderer.DrawText(e.Graphics, family.Expanded ? "⌄" : "›", strong, arrow, ink,
                        flags | TextFormatFlags.HorizontalCenter);
                    area.Width -= arrow.Width;
                }
                if (entry.Row is { Depth: > 0 } child)
                {
                    int indent = LogicalToDeviceUnits(12 + ((int)Math.Min(child.Depth, 8) - 1) * 14);
                    area.X += indent;
                    area.Width -= indent;
                    using var rule = new Pen(secondary, LogicalToDeviceUnits(1));
                    int x = area.X - LogicalToDeviceUnits(6);
                    e.Graphics.DrawLine(rule, x, area.Top, x, area.Bottom);
                }
                string meta = string.Join(" · ", new[] { entry.Row?.LaunchLabel, entry.Row?.SourceLabel, session.DeviceName, session.Cwd }
                    .Where(t => !string.IsNullOrWhiteSpace(t)).Distinct());
                var line = area;
                if (meta.Length > 0) { line.Y += LogicalToDeviceUnits(5); line.Height = list.Font.Height + 1; }
                string activity = ActivityLabel(entry.Row?.Activity);
                if (activity.Length > 0)
                {
                    var hint = line;
                    hint.Width = Math.Min(line.Width * 2 / 5, TextRenderer.MeasureText(activity, WorkspaceStyle.MetadataFont).Width);
                    hint.X = line.Right - hint.Width;
                    var color = SystemInformation.HighContrast ? ink : entry.Row?.Activity switch
                    {
                        "active" or "running" => Color.FromArgb(20, 119, 68),
                        "waiting_approval" or "failed" => Color.FromArgb(162, 82, 8),
                        _ => secondary
                    };
                    TextRenderer.DrawText(e.Graphics, activity, WorkspaceStyle.MetadataFont, hint, color, flags | TextFormatFlags.Right);
                    line.Width -= hint.Width + LogicalToDeviceUnits(4);
                }
                TextRenderer.DrawText(e.Graphics, session.Title.Length > 0 ? session.Title : session.Id,
                    selected ? strong : list.Font, line, ink, flags);
                if (meta.Length > 0)
                {
                    line.Width = area.Width;
                    line.Y += line.Height;
                    TextRenderer.DrawText(e.Graphics, meta, WorkspaceStyle.MetadataFont, line, secondary, flags);
                }
            }
            e.DrawFocusRectangle();
        };
        AccessibleName = L.T("agent_directory");
        var hints = new ToolTip();
        list.MouseMove += (_, e) =>
        {
            int index = list.IndexFromPoint(e.Location);
            string hint = index >= 0 ? ((Entry)list.Items[index]).Row?.ActivityHint ?? "" : "";
            if (hint != hints.GetToolTip(list)) hints.SetToolTip(list, hint);
        };
        Disposed += (_, _) => hints.Dispose();
        Controls.AddRange([list, empty, status, buttons, devices]);
        devices.Chosen += id => Intent?.Invoke(new() { OpenAgents = new() { DeviceId = id } });
        Button Add(string label, Action click)
        {
            var button = new WorkspaceButton { Text = label, BackColor = BackColor, ForeColor = WorkspaceStyle.Selected };
            button.Click += (_, _) => click();
            buttons.Controls.Add(button);
            return button;
        }
        SearchBar.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
        SearchBar.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        SearchBar.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        SearchBar.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        var submit = new WorkspaceButton { Text = "\uE721", AccessibleName = L.T("common_search"), // i18n: Segoe search glyph
            Font = new Font("Segoe MDL2 Assets", 11), BackColor = WorkspaceStyle.Canvas, ForeColor = WorkspaceStyle.Muted }; // i18n: font name
        submit.Disposed += (_, _) => submit.Font.Dispose();
        submit.Click += (_, _) => Search(query.Text);
        clear = new WorkspaceButton { Text = "×", AccessibleName = L.T("agent_clear_search"),
            BackColor = WorkspaceStyle.Canvas, ForeColor = WorkspaceStyle.Muted, Visible = false };
        clear.Click += (_, _) => { query.Clear(); Search(""); };
        query.TextChanged += (_, _) => clear.Visible = query.TextLength > 0 || view?.Query.Length > 0;
        submit.Anchor = clear.Anchor = AnchorStyles.None;
        SearchBar.Controls.Add(submit, 0, 0);
        SearchBar.Controls.Add(query, 1, 0);
        SearchBar.Controls.Add(clear, 2, 0);
        SearchBar.Paint += (_, e) => ControlPaint.DrawBorder(e.Graphics, SearchBar.ClientRectangle,
            WorkspaceStyle.Edge, ButtonBorderStyle.Solid);
        create = Add(L.T("agent_new_session"), CreateSession);
        more = Add(L.T("agent_more_results"), () => Intent?.Invoke(Catalog(Kind.SearchMore)));
        buttons.Padding = new Padding(0, LogicalToDeviceUnits(14), 0, LogicalToDeviceUnits(22));
        query.KeyDown += (_, e) =>
        {
            if (e.KeyData != Keys.Enter) return;
            e.SuppressKeyPress = true;
            Search(query.Text);
        };
        list.KeyDown += (_, e) =>
        {
            if (list.SelectedItem is Entry { Row: { Expandable: true } family } &&
                e.KeyData == (family.Expanded ? Keys.Left : Keys.Right))
            {
                e.SuppressKeyPress = true;
                Intent?.Invoke(Catalog(Kind.ToggleFamily, family.Key));
                return;
            }
            if (e.KeyData != Keys.Enter) return;
            e.SuppressKeyPress = true;
            if (list.SelectedItem is Entry row) Intent?.Invoke(row.Action);
        };
        list.MouseDown += (_, e) =>
        {
            int i = list.IndexFromPoint(e.Location);
            pressed = e.Button == MouseButtons.Left && i >= 0 ? (Entry)list.Items[i] : null;
            pressedDisclosure = pressed?.Row?.Expandable == true && Disclosure(list.GetItemRectangle(i)).Contains(e.Location);
            if (e.Button == MouseButtons.Right) list.SelectedIndex = i;
        };
        list.MouseClick += (_, e) =>
        {
            int i = list.IndexFromPoint(e.Location);
            if (e.Button == MouseButtons.Left && i >= 0 && list.Items[i] is Entry row && row.Matches(pressed))
            {
                bool disclosure = row.Row?.Expandable == true && Disclosure(list.GetItemRectangle(i)).Contains(e.Location);
                if (!pressedDisclosure && !disclosure) Intent?.Invoke(row.Action);
                else if (pressedDisclosure && disclosure && row.Row?.Key == pressed?.Row?.Key && row.Row?.Expanded == pressed?.Row?.Expanded)
                    Intent?.Invoke(Catalog(Kind.ToggleFamily, row.Row!.Key));
            }
            pressed = null;
        };
        list.ContextMenuStrip = menu;
        menu.Opening += (_, e) =>
        {
            while (menu.Items.Count > 0) menu.Items[0].Dispose();
            if (list.SelectedItem is Entry { Row: {} row })
            {
                if (row.Expandable)
                    menu.Items.Add(row.Expanded ? L.T("agent_collapse_replies") : L.T("agent_expand_replies"),
                        null, (_, _) => Intent?.Invoke(Catalog(Kind.ToggleFamily, row.Key)));
                AgentRowMenu.Populate(menu, row, action => Intent?.Invoke(action), key => ConfirmEndProcess?.Invoke(key) == true);
            }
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

    Rectangle Disclosure(Rectangle row) => new(row.Right - LogicalToDeviceUnits(30), row.Top,
        LogicalToDeviceUnits(24), LogicalToDeviceUnits(32));

    internal static string ActivityLabel(string? activity) => activity switch
    {
        "active" => L.T("agent_activity_active"),
        "completed" => L.T("agent_activity_completed"),
        "interrupted" => L.T("agent_activity_interrupted"),
        "failed" => L.T("agent_activity_failed"),
        "unconfirmed" => L.T("agent_activity_unconfirmed"),
        "running" => L.T("agent_activity_running"),
        "waiting_approval" => L.T("agent_activity_waiting_approval"),
        "idle" => L.T("agent_activity_idle"),
        "ended" => L.T("agent_activity_ended"),
        _ => ""
    };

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
                Catalog(Kind.ToggleSection, section.Key), Group: section);
            foreach (var row in section.Rows)
            {
                if (row.Session is not {} session) continue;
                yield return new(section.Key, $"{session.Title}    {row.SourceLabel}    {row.LaunchLabel}    {row.ActivityHint}", Open(session), row);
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
        SearchBar.Visible = next != null;
        devices.Display(next == null ? null : picker, next?.DeviceId ?? "");
        newSession?.Display(next?.NewSession);
        if (next == null)
        {
            if (old != null) { list.Items.Clear(); query.Clear(); status.Clear(); status.Visible = false; }
            pressed = null;
            shown = null;
            return;
        }
        if (old?.Query != next.Query) query.Text = next.Query;
        clear.Visible = query.TextLength > 0 || next.Query.Length > 0;
        more.Visible = next.SearchHasMore && !next.Searching;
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
        bool noResults = !next.Loading && !next.Searching && next.Sections.Count == 0 && next.Sessions.Count == 0;
        empty.Visible = noResults;
        empty.Text = next.Query.Length == 0 ? L.T("related_no_sessions") : L.T("agent_no_matches");
        list.Visible = !noResults;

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
                int index = 0;
                foreach (var entry in Entries(next))
                {
                    if (index == list.Items.Count) list.Items.Add(entry);
                    else if (!entry.Equals(list.Items[index])) list.Items[index] = entry;
                    index++;
                }
                while (list.Items.Count > index) list.Items.RemoveAt(list.Items.Count - 1);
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
