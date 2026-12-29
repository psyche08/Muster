using Muster.App;
using Muster.V1;

namespace Muster.Windows;

internal sealed partial class LlmApiDialog
{
    static CheckBox Option(string id, string label) => new() { Name = id, Text = label, AutoSize = true };
    static ComboBox Picker(string id, string label, bool editable = false) => new() {
        Name = id, AccessibleName = label, Width = 188,
        DropDownStyle = editable ? ComboBoxStyle.DropDown : ComboBoxStyle.DropDownList
    };

    readonly CheckBox useCodex = Option("llm_useCodex", L.T("llm_useCodex"));
    readonly CheckBox useClaude = Option("llm_useClaude", L.T("llm_useClaude"));
    readonly CheckBox useRemoteCli = Option("llm_useRemoteCli", L.T("llm_useRemoteCli"));
    readonly CheckBox useMultica = Option("llm_useMultica", L.T("llm_useMultica"));
    readonly CheckBox usePaused = Option("llm_usePaused", L.T("llm_usePaused"));
    readonly CheckBox noKey = Option("llm_keyless", L.T("llm_keyless")), apiHeader = Option("llm_api_header", L.T("llm_api_header")),
        external = Option("llm_external", L.T("llm_external")), tools = Option("llm_tools", L.T("llm_tools")), images = Option("llm_images", L.T("llm_images")),
        reasoning = Option("llm_reasoning", L.T("llm_reasoning"));
    readonly Button discover = Command("FetchModels", L.T("llm_fetch")),
        testGroup = Command("TestRoute", L.T("llm_test"));
    readonly ComboBox groups = Picker("llm_routes", L.T("llm_routes")), members = Picker("llm_members", L.T("llm_members")),
        provider = Picker("RouteMemberGateway", L.F("llm_service_gateway", L.T("llm_members"))),
        protocol = Picker("llm_protocol", L.T("llm_protocol")),
        modelId = Picker("llm_models", L.T("llm_models"), true);
    readonly TextBox groupName = Field("RouteName", L.T("llm_route_name"));
    readonly NumericUpDown deadline = new() { Name = "FirstContentSeconds", AccessibleName = L.T("llm_deadline"),
        Minimum = 1, Maximum = 300, Width = 72 };
    readonly TextBox report = new() { ReadOnly = true, Multiline = true, Dock = DockStyle.Fill,
        ScrollBars = ScrollBars.Both, WordWrap = false, AccessibleName = L.T("llm_inspect") };

    LlmRoute? Group => groups.SelectedItem as LlmRoute;
    LlmMember? Member => members.SelectedItem as LlmMember;
    static string GroupName(LlmRoute group) => string.IsNullOrWhiteSpace(group.Name) ? L.T("llm_new_route") : group.Name;
    static void Choose(ComboBox box, object[] items, int index)
    {
        box.Items.Clear();
        box.Items.AddRange(items);
        box.SelectedIndex = items.Length == 0 ? -1 : Math.Clamp(index, 0, items.Length - 1);
    }

    Control GroupsPage()
    {
        var layout = new FlowLayoutPanel { Dock = DockStyle.Fill, FlowDirection = FlowDirection.TopDown,
            WrapContents = false, AutoScroll = true };
        void Row(params Control[] items)
        {
            var row = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = Padding.Empty };
            row.Controls.AddRange(items);
            layout.Controls.Add(row);
        }
        Button Cmd(string id, string label, Action action)
        {
            var button = Command(id, label);
            button.Click += (_, _) => action();
            return button;
        }
        groupName.Dock = DockStyle.None;
        groupName.Width = 180;
        protocol.Items.AddRange(["chat", "messages", "responses"]); // i18n: wire names
        groups.FormattingEnabled = members.FormattingEnabled = true;
        groups.Format += (_, e) => { if (e.ListItem is LlmRoute g) e.Value = GroupName(g); };
        members.Format += (_, e) => { if (e.ListItem is LlmMember m) e.Value = m.Model.Length == 0 ? L.T("llm_new_member") : m.Model; };
        groups.SelectedIndexChanged += (_, _) => { if (!rendering) ShowMembers(0); };
        members.SelectedIndexChanged += (_, _) => { if (!rendering) ShowMember(); };
        Row(groups, Cmd("llm_add_route", L.T("llm_add_route"), () => {
            draft.Routes.Add(new LlmRoute { Id = Guid.NewGuid().ToString(), FirstContentSeconds = 120 });
            ShowGroups(draft.Routes.Count - 1);
            groupName.Focus();
        }), Cmd("llm_delete_route", L.T("llm_delete_route"), () => {
            if (Group is not {} g) return;
            removed[g.Id] = GroupName(g);
            draft.Routes.Remove(g);
            ShowGroups();
        }), testGroup);
        Row(Caption(L.T("llm_route_name")), groupName, external);
        Row(useCodex, useClaude, useRemoteCli);
        Row(useMultica, usePaused);
        Row(new Label { Text = L.T("llm_route_impact"), AutoSize = true, MaximumSize = new Size(440, 0) });
        // WinForms supplies a separate edit control inside the stepper.
        foreach (var editor in deadline.Controls.OfType<TextBoxBase>())
            editor.AccessibleName = deadline.AccessibleName;
        Row(Caption(L.T("llm_deadline")), deadline);
        Row(members, Cmd("llm_add_member", L.T("llm_add_member"), () => {
            if (Group is not {} g) return;
            g.Members.Add(new LlmMember { Gateway = draft.Gateways.FirstOrDefault()?.Id ?? "", Protocol = "chat" });
            ShowMembers(g.Members.Count - 1);
        }), Cmd("llm_delete_member", L.T("llm_delete_member"), () => {
            if (Group is not {} g || Member == null) return;
            int i = members.SelectedIndex;
            g.Members.RemoveAt(i);
            ShowMembers(i);
        }), Cmd("llm_up", L.T("llm_up"), () => MoveMember(-1)), Cmd("llm_down", L.T("llm_down"), () => MoveMember(1)));
        Row(Caption(L.T("llm_gateways")), provider, Caption(L.T("llm_protocol")), protocol);
        Row(Caption(L.T("llm_models")), modelId);
        Row(tools, images, reasoning);
        var help = Note(L.T("llm_routes_help"));
        help.MaximumSize = new Size(460, 0);
        Row(help);
        tabs.SelectedIndexChanged += (_, _) => { if (tabs.SelectedTab?.Controls.Contains(layout) == true) ShowMember(); };
        testGroup.Click += (_, _) => {
            if (Group is not {} g || Edits || Stale) return;
            if (MessageBox.Show(this, L.T("llm_test_confirm"), L.T("llm_test"), MessageBoxButtons.OKCancel,
                MessageBoxIcon.Information, MessageBoxDefaultButton.Button2) != DialogResult.OK) return;
            send(new() { GatewaySettings = new() { TestRoute = g.Id } });
            tabs.SelectedIndex = tabs.TabPages.Count - 1;
        };
        Edited(groupName, () => { if (Group is {} g) { g.Name = groupName.Text; ShowNames(); } });
        groupName.Leave += (_, _) => { if (!rendering) ShowGroups(groups.SelectedIndex, members.SelectedIndex); };
        useCodex.CheckedChanged += (_, _) => { if (!rendering && Group is {} g) { g.Codex = useCodex.Checked; ShowState(); } };
        useClaude.CheckedChanged += (_, _) => { if (!rendering && Group is {} g) { g.Claude = useClaude.Checked; ShowState(); } };
        useRemoteCli.CheckedChanged += (_, _) => { if (!rendering && Group is {} g) { g.RemoteCli = useRemoteCli.Checked; ShowState(); } };
        useMultica.CheckedChanged += (_, _) => { if (!rendering && Group is {} g) { g.Multica = useMultica.Checked; ShowState(); } };
        usePaused.CheckedChanged += (_, _) => { if (!rendering && Group is {} g) { g.Paused = usePaused.Checked; ShowState(); } };
        external.CheckedChanged += (_, _) => { if (!rendering && Group is {} g) { g.AllowExternal = external.Checked; ShowState(); } };
        deadline.ValueChanged += (_, _) => { if (!rendering && Group is {} g) { g.FirstContentSeconds = (uint)deadline.Value; ShowState(); } };
        void Change(Action<LlmMember> edit)
        {
            if (!rendering && Member is {} m) { edit(m); ShowState(); }
        }
        provider.SelectedIndexChanged += (_, _) => {
            if (rendering || provider.SelectedItem is not Choice item) return;
            Change(m => m.Gateway = item.Id);
            ShowMember();
        };
        modelId.TextChanged += (_, _) => Change(m => m.Model = modelId.Text);
        modelId.Leave += (_, _) => { if (!rendering) ShowMembers(members.SelectedIndex); };
        protocol.SelectedIndexChanged += (_, _) => Change(m => m.Protocol = protocol.Text);
        tools.CheckedChanged += (_, _) => Change(m => m.Tools = tools.Checked);
        images.CheckedChanged += (_, _) => Change(m => m.Images = images.Checked);
        reasoning.CheckedChanged += (_, _) => Change(m => m.ReasoningContent = reasoning.Checked);
        return layout;
    }

    void MoveMember(int delta)
    {
        int i = members.SelectedIndex, j = i + delta;
        if (Group is not {} g || i < 0 || j < 0 || j >= g.Members.Count) return;
        (g.Members[i], g.Members[j]) = (g.Members[j], g.Members[i]);
        ShowMembers(j);
    }

    void ShowGroups(int index = 0, int member = 0)
    {
        rendering = true;
        try { Choose(groups, draft.Routes.Cast<object>().ToArray(), index); }
        finally { rendering = false; }
        ShowNames();
        ShowMembers(member);
    }

    void ShowMembers(int index)
    {
        rendering = true;
        try
        {
            var g = Group;
            groupName.Enabled = external.Enabled = deadline.Enabled = g != null;
            groupName.Text = g?.Name ?? "";
            useCodex.Enabled = g != null; useCodex.Checked = g?.Codex == true;
            useClaude.Enabled = g != null; useClaude.Checked = g?.Claude == true;
            useRemoteCli.Enabled = g != null; useRemoteCli.Checked = g?.RemoteCli == true;
            useMultica.Enabled = g != null; useMultica.Checked = g?.Multica == true;
            usePaused.Enabled = g != null; usePaused.Checked = g?.Paused == true;
            external.Checked = g?.AllowExternal == true;
            deadline.Value = Math.Clamp(g?.FirstContentSeconds ?? 120, 1u, 300u);
            Choose(members, g?.Members.Cast<object>().ToArray() ?? [], index);
        }
        finally { rendering = false; }
        ShowMember();
    }

    void ShowMember()
    {
        rendering = true;
        try
        {
            var m = Member;
            provider.Enabled = modelId.Enabled = protocol.Enabled = tools.Enabled = images.Enabled = reasoning.Enabled = m != null;
            var choices = draft.Gateways.Select(g => new Choice(g.Id, Title(g))).ToArray();
            int i = Array.FindIndex(choices, g => g.Id == m?.Gateway);
            Choose(provider, choices, i);
            provider.SelectedIndex = i;
            modelId.Items.Clear();
            if (view.Inspection is {} report && report.Provider == m?.Gateway)
                modelId.Items.AddRange(report.Models.Cast<object>().ToArray());
            modelId.Text = m?.Model ?? "";
            protocol.SelectedItem = m?.Protocol;
            tools.Checked = m?.Tools == true;
            images.Checked = m?.Images == true;
            reasoning.Checked = m?.ReasoningContent == true;
        }
        finally { rendering = false; }
        ShowState();
    }

    Control InspectionPage()
    {
        var page = new Panel { Dock = DockStyle.Fill };
        var refresh = Command("RefreshDiagnostics", L.T("llm_refresh"));
        refresh.Dock = DockStyle.Bottom;
        refresh.Click += (_, _) => send(new() { GatewaySettings = new() });
        var clearStats = Command("ClearDiagnostics", L.T("llm_clear_diagnostics"));
        clearStats.Dock = DockStyle.Bottom;
        clearStats.Click += (_, _) => send(new() { GatewaySettings = new() { ClearDiagnostics = true } });
        page.Controls.Add(report);
        page.Controls.Add(clearStats);
        page.Controls.Add(refresh);
        return page;
    }

    void ShowInspection()
    {
        var lines = new List<string>();
        if (view.Inspection is {} data)
        {
            lines.Add(L.F("llm_retired", data.ManagedSessions, data.RetiredSessions, data.RetiredPins, data.RetiredEndpoints, data.RetiredRoutes));
            if (data.Tested) lines.Add(L.T("llm_passed"));
            lines.AddRange(data.Models);
            if (data.Usage.Count > 0) lines.Add(L.T("llm_day"));
            foreach (var day in data.Usage)
                lines.Add($"{day.Date} · {day.Requests} / {day.Attempts} · ↑{day.Input} ↓{day.Output} · {day.Unreported}");
            lines.AddRange(data.Preview);
            foreach (var a in data.Attempts)
                lines.Add($"#{a.RequestId:x} · {a.Route} · {a.Provider} · {a.Model} · {a.Protocol} · {a.Result} · {a.FirstContentMs}/{a.ElapsedMs} ms · ↑{(a.HasInput ? a.Input.ToString() : "–")} ↓{(a.HasOutput ? a.Output.ToString() : "–")}"); // i18n: protocol fields and SI units
        }
        report.Lines = lines.ToArray();
    }
}
