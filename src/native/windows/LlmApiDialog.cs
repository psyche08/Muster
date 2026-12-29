using System.Collections;
using System.Windows.Forms.Automation;
using Muster.App;
using Muster.V1;

namespace Muster.Windows;

// This host's API gateways, the gateway and model each service uses, and the
// translation glossary (ADR 0010). The form edits a copy of the settings Rust
// projected and sends the whole copy back with the revision it came from; the
// host checks, stores and re-issues it. An API key is write-only: typed here,
// sent with one save and forgotten, whatever that save's outcome.
internal sealed partial class LlmApiDialog : Form
{
    sealed record Choice(string Id, string Label)
    {
        public override string ToString() => Label;
    }

    // One service's gateway and model in the settings.
    sealed record Route(string Name, string Label, Func<LlmConfig, string> Gateway, Func<LlmConfig, string> Model,
        Action<LlmConfig, string> SetGateway, Action<LlmConfig, string> SetModel);

    static Route[] Routes(bool ax)
    {
        Route[] all = [
            new("Ax", L.T("llm_service_ax"), c => c.AxGateway, c => c.AxModel,
                (c, id) => c.AxGateway = id, (c, model) => c.AxModel = model),
            new("Translation", L.T("llm_service_translation"), c => c.TranslationGateway, c => c.TranslationModel,
                (c, id) => c.TranslationGateway = id, (c, model) => c.TranslationModel = model),
            new("Asr", L.T("llm_service_asr"), c => c.AsrGateway, c => c.AsrModel,
                (c, id) => c.AsrGateway = id, (c, model) => c.AsrModel = model),
            new("Tts", L.T("llm_service_tts"), c => c.TtsGateway, c => c.TtsModel,
                (c, id) => c.TtsGateway = id, (c, model) => c.TtsModel = model)];
        return ax ? all : all[1..];
    }

    readonly Action<Intent> send;
    readonly Func<bool> confirmClear;
    readonly Route[] routes;
    readonly List<(Route Route, ComboBox Gateway, TextBox Model)> services = new();
    readonly TabControl tabs = new() { Name = "LlmApiTabs", Dock = DockStyle.Fill };
    readonly ListBox gateways = new() { Name = "GatewayList", AccessibleName = L.T("llm_gateways"), Dock = DockStyle.Fill,
        IntegralHeight = false };
    readonly TextBox name = Field("GatewayName", L.T("llm_gateway_name")), url = Field("GatewayUrl", L.T("voice_api_url")),
        key = Field("GatewayKey", L.T("voice_api_key")), voice = Field("TtsVoice", L.T("llm_voice_id"));
    readonly CheckBox axHeader = new() { Name = "AxApiKeyHeader", Text = L.T("llm_ax_header"), AutoSize = true };
    readonly TextBox glossary = new() { Name = "LlmGlossary", AccessibleName = L.T("llm_glossary"), Dock = DockStyle.Fill,
        Multiline = true, AcceptsReturn = true, ScrollBars = ScrollBars.Vertical };
    readonly Button add = Command("GatewayAdd", L.T("llm_gateway_add")), remove = Command("GatewayRemove", L.T("llm_gateway_remove")),
        save = Command("LlmApiSave", L.T("common_save")), reload = Command("LlmApiReload", L.T("llm_reload")),
        clear = Command("LlmApiClear", L.T("llm_clear_all")),
        close = Command("LlmApiClose", L.T("common_close"));
    readonly Label status = new() { Name = "LlmApiStatus", AutoSize = true, Dock = DockStyle.Fill, UseMnemonic = false,
        LiveSetting = AutomationLiveSetting.Assertive, Padding = new Padding(0, 6, 0, 2), Visible = false };
    readonly ProgressBar working = new() { Name = "LlmApiBusy", AccessibleName = L.T("llm_loading"), Style = ProgressBarStyle.Marquee,
        Width = 90, Anchor = AnchorStyles.Left, Visible = false };

    readonly Dictionary<string, string> keys = new();
    // The gateways whose key went out with a save that has not succeeded.
    readonly HashSet<string> spent = new();
    // The last name of a removed gateway, while a service still points at it.
    readonly Dictionary<string, string> removed = new();
    GatewayView view = new();
    // The settings the draft started from; null until the host's first answer.
    LlmConfig? loaded;
    LlmConfig draft = new();
    // A save or clear of this form is on its way; `seen` once the view says busy.
    bool pending, seen, sending, saved, rendering, editable;
    Control? resume;

    static TextBox Field(string name, string label) => new() { Name = name, AccessibleName = label, Dock = DockStyle.Fill };
    static Button Command(string name, string text) => new() { Name = name, Text = text, AutoSize = true,
        AutoSizeMode = AutoSizeMode.GrowAndShrink, Padding = new Padding(4, 1, 4, 1) };
    static Label Caption(string text) => new() { Text = text, AutoSize = true, Anchor = AnchorStyles.Left, Margin = new Padding(3, 6, 3, 2) };
    static Label Note(string text) => new() { Text = text, AutoSize = true, Dock = DockStyle.Fill, ForeColor = WorkspaceStyle.Muted,
        Margin = new Padding(3, 8, 3, 3) };

    // `ax` shows the AX agent's route, on a host that has one; elsewhere its
    // stored fields go back as they came.
    public LlmApiDialog(GatewayView? view, bool ax, Action<Intent> send, Func<bool>? confirmClear = null)
    {
        this.send = send;
        this.confirmClear = confirmClear ?? (() => MessageBox.Show(this, L.T("llm_clear_confirm"), L.T("llm_clear_all"),
            MessageBoxButtons.OKCancel, MessageBoxIcon.Warning, MessageBoxDefaultButton.Button2) == DialogResult.OK);
        routes = Routes(ax);
        SuspendLayout();
        Text = "LLM API"; // i18n: the same in both languages
        StartPosition = FormStartPosition.CenterParent;
        MinimizeBox = false;
        ShowInTaskbar = false;
        AutoScaleDimensions = new SizeF(96, 96);
        AutoScaleMode = AutoScaleMode.Dpi;
        ClientSize = new Size(620, 460);
        MinimumSize = new Size(480, 380);
        Padding = new Padding(12);
        key.UseSystemPasswordChar = true;
        url.PlaceholderText = "https://example.com/v1"; // i18n: example URL
        tabs.TabPages.AddRange([Page(L.T("llm_gateways"), GatewayPage()), Page(L.T("llm_services"), ServicePage(ax)),
            Page(L.T("llm_glossary"), GlossaryPage()), Page(L.T("llm_routes"), GroupsPage()),
            Page(L.T("llm_inspect"), InspectionPage())]);
        var buttons = new FlowLayoutPanel { AutoSize = true, Anchor = AnchorStyles.Right, WrapContents = false, Margin = Padding.Empty };
        buttons.Controls.AddRange([working, reload, clear, save, close]);
        var layout = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, RowCount = 3 };
        layout.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        layout.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
        layout.RowStyles.Add(new RowStyle(SizeType.AutoSize));
        layout.RowStyles.Add(new RowStyle(SizeType.AutoSize));
        layout.Controls.Add(tabs, 0, 0);
        layout.Controls.Add(status, 0, 1);
        layout.Controls.Add(buttons, 0, 2);
        Controls.Add(layout);
        close.DialogResult = DialogResult.Cancel;
        CancelButton = close;

        gateways.SelectedIndexChanged += (_, _) => { if (!rendering) ShowGateway(); };
        Edited(name, () =>
        {
            if (Selected is not {} gateway) return;
            gateway.Name = name.Text;
            ShowNames();
        });
        Edited(url, () => { if (Selected is {} gateway) gateway.BaseUrl = url.Text; });
        Edited(key, () =>
        {
            if (Selected is not {} gateway) return;
            keys[gateway.Id] = key.Text;
            spent.Remove(gateway.Id);
        });
        Edited(voice, () => draft.Voice = voice.Text);
        Edited(glossary, () => draft.Glossary = glossary.Text.ReplaceLineEndings("\n"));
        axHeader.CheckedChanged += (_, _) => { if (!rendering) { draft.AxApiKeyHeader = axHeader.Checked; ShowState(); } };
        foreach (var (route, gateway, model) in services)
        {
            gateway.SelectedIndexChanged += (_, _) =>
            {
                if (rendering || gateway.SelectedItem is not Choice choice) return;
                route.SetGateway(draft, choice.Id);
                ShowState();
            };
            Edited(model, () => route.SetModel(draft, model.Text));
        }
        add.Click += (_, _) => AddGateway();
        remove.Click += (_, _) => RemoveGateway();
        save.Click += (_, _) => Save();
        reload.Click += (_, _) => Reload();
        clear.Click += (_, _) => Clear();
        FormClosed += (_, _) => ForgetKeys();
        Display(view);
        ResumeLayout(true);
    }

    protected override void OnLoad(EventArgs e)
    {
        base.OnLoad(e);
        var area = System.Windows.Forms.Screen.FromControl(Owner ?? this).WorkingArea;
        Size = new Size(Math.Min(area.Width, Width), Math.Min(area.Height, Height));
        if (Owner != null) CenterToParent();
    }

    void Edited(TextBox box, Action apply) => box.TextChanged += (_, _) =>
    {
        if (rendering) return;
        apply();
        ShowState();
    };

    static TabPage Page(string title, Control content)
    {
        var page = new TabPage(title) { UseVisualStyleBackColor = true, Padding = new Padding(8) };
        page.Controls.Add(content);
        return page;
    }

    TableLayoutPanel GatewayPage()
    {
        var fields = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, Margin = new Padding(8, 0, 0, 0) };
        fields.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        foreach (var box in new[] { name, url, key })
        {
            fields.Controls.Add(Caption(box.AccessibleName!), 0, fields.RowCount++);
            fields.Controls.Add(box, 0, fields.RowCount++);
        }
        fields.AutoScroll = true;
        fields.Controls.Add(noKey, 0, fields.RowCount++);
        fields.Controls.Add(apiHeader, 0, fields.RowCount++);
        fields.Controls.Add(discover, 0, fields.RowCount++);
        noKey.CheckedChanged += (_, _) =>
        {
            if (rendering || Selected is not {} g) return;
            g.Keyless = noKey.Checked;
            if (g.Keyless) { keys.Remove(g.Id); g.ApiKeyHeader = false; }
            ShowGateway();
            ShowState();
        };
        apiHeader.CheckedChanged += (_, _) =>
        {
            if (!rendering && Selected is {} g) { g.ApiKeyHeader = apiHeader.Checked; ShowState(); }
        };
        discover.Click += (_, _) =>
        {
            if (Selected is not {} g || Edits || Stale) return;
            send(new() { GatewaySettings = new() { Discover = g.Id } });
            tabs.SelectedIndex = tabs.TabPages.Count - 1;
        };
        remove.Margin = new Padding(3, 12, 3, 3);
        fields.Controls.Add(remove, 0, fields.RowCount++);
        for (int row = 0; row < fields.RowCount; row++) fields.RowStyles.Add(new RowStyle(SizeType.AutoSize));
        var page = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 2, RowCount = 2 };
        page.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 38));
        page.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 62));
        page.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
        page.RowStyles.Add(new RowStyle(SizeType.AutoSize));
        page.Controls.Add(gateways, 0, 0);
        page.Controls.Add(add, 0, 1);
        page.Controls.Add(fields, 1, 0);
        page.SetRowSpan(fields, 2);
        return page;
    }

    Panel ServicePage(bool ax)
    {
        var table = new TableLayoutPanel { Dock = DockStyle.Top, AutoSize = true, ColumnCount = 3 };
        table.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        table.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 45));
        table.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 55));
        void Wide(Control control)
        {
            table.Controls.Add(control, 1, table.RowCount++);
            table.SetColumnSpan(control, 2);
        }
        foreach (var route in routes)
        {
            var gateway = new ComboBox { Name = route.Name + "Gateway", AccessibleName = L.F("llm_service_gateway", route.Label),
                Dock = DockStyle.Fill, DropDownStyle = ComboBoxStyle.DropDownList };
            var model = Field(route.Name + "Model", L.F("llm_service_model", route.Label));
            model.PlaceholderText = L.T("chat_options_model");
            services.Add((route, gateway, model));
            table.Controls.Add(Caption(route.Label), 0, table.RowCount);
            table.Controls.Add(gateway, 1, table.RowCount);
            table.Controls.Add(model, 2, table.RowCount++);
            if (route.Name == "Ax") Wide(axHeader); // i18n: a route's name
        }
        table.Controls.Add(Caption(L.T("llm_voice_id")), 0, table.RowCount);
        Wide(voice);
        var note = Note(L.T("llm_services_note") + (ax ? " " + L.T("llm_ax_note") : ""));
        table.Controls.Add(note, 0, table.RowCount++);
        table.SetColumnSpan(note, 3);
        for (int row = 0; row < table.RowCount; row++) table.RowStyles.Add(new RowStyle(SizeType.AutoSize));
        var page = new Panel { Dock = DockStyle.Fill, AutoScroll = true };
        page.Controls.Add(table);
        return page;
    }

    TableLayoutPanel GlossaryPage()
    {
        var page = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, RowCount = 2 };
        page.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        page.RowStyles.Add(new RowStyle(SizeType.AutoSize));
        page.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
        page.Controls.Add(Caption(L.T("llm_glossary_hint")), 0, 0);
        page.Controls.Add(glossary, 0, 1);
        return page;
    }

    LlmGateway? Selected => gateways.SelectedItem is Choice choice ? draft.Gateways.FirstOrDefault(g => g.Id == choice.Id) : null;
    bool Edits => loaded != null && (!draft.Equals(loaded) || keys.Values.Any(typed => typed.Trim().Length > 0));
    // The host has other settings than the ones this draft started from, and
    // refuses a save under the old revision.
    bool Stale => loaded != null && view.Config != null && view.Config.Revision != loaded.Revision;

    void AddGateway()
    {
        var gateway = new LlmGateway { Id = Guid.NewGuid().ToString() };
        draft.Gateways.Add(gateway);
        ShowNames();
        Select(gateway.Id);
        ShowState();
        name.Focus();
    }

    // A service keeps pointing at the removed gateway until another is chosen;
    // the host refuses that, and the picker says which one it was.
    void RemoveGateway()
    {
        if (Selected is not {} gateway) return;
        int index = gateways.SelectedIndex;
        removed[gateway.Id] = Title(gateway);
        draft.Gateways.Remove(gateway);
        keys.Remove(gateway.Id);
        spent.Remove(gateway.Id);
        ShowNames();
        if (draft.Gateways.Count > 0) Select(draft.Gateways[Math.Min(index, draft.Gateways.Count - 1)].Id);
        else ShowGateway();
        ShowState();
        gateways.Focus();
    }

    void Save()
    {
        var request = new GatewaySettings { Config = draft.Clone() };
        foreach (var (id, typed) in keys)
        {
            if (typed.Trim().Length == 0) continue;
            request.Keys[id] = typed;
            spent.Add(id);
        }
        Request(request);
    }

    void Clear()
    {
        if (!confirmClear() || view.Busy) return;
        spent.Clear();
        // Clearing discards the edits too, also on a host whose answer changes nothing.
        if (view.Config != null) Adopt(view.Config);
        Request(new() { Clear = true });
    }

    void Request(GatewaySettings request)
    {
        ForgetKeys();
        pending = sending = true;
        seen = saved = false;
        send(new() { GatewaySettings = request });
        ShowState();
    }

    // The projected settings replace the draft, and entering Settings again
    // makes Rust read the host's, which may be newer or were never read.
    void Reload()
    {
        ForgetKeys();
        spent.Clear();
        // The read's answer is not that of a save before it.
        pending = seen = saved = false;
        if (view.Config != null) Adopt(view.Config);
        send(new() { Navigate = new() { Screen = Muster.App.Screen.Settings } });
        ShowState();
    }

    void ForgetKeys()
    {
        keys.Clear();
        bool was = rendering;
        rendering = true;
        try { key.Clear(); }
        finally { rendering = was; }
    }

    public void Display(GatewayView? next)
    {
        view = next ?? new();
        sending = false;
        ShowInspection();
        if (pending)
        {
            // A view from before the request can still arrive, with the last
            // error. The answer is the first idle view after a busy one, or
            // one with a new revision when no busy view was seen.
            if (view.Busy) seen = true;
            else if (seen || Stale)
            {
                pending = seen = false;
                if (view.Error.Length == 0)
                {
                    saved = true;
                    spent.Clear();
                    if (view.Config != null) Adopt(view.Config);
                }
            }
        }
        // An edited draft never moves to a revision it did not start from:
        // saving it would undo the other change.
        if (view.Config != null && (loaded == null || Stale && !Edits)) Adopt(view.Config);
        ShowState();
    }

    void Adopt(LlmConfig config)
    {
        loaded = config.Clone();
        draft = config.Clone();
        ForgetKeys();
        removed.Clear();
        ShowNames();
        rendering = true;
        try
        {
            foreach (var (route, _, model) in services) model.Text = route.Model(draft);
            axHeader.Checked = draft.AxApiKeyHeader;
            voice.Text = draft.Voice;
            glossary.Text = draft.Glossary.ReplaceLineEndings(Environment.NewLine);
        }
        finally { rendering = false; }
        ShowGateway();
        ShowGroups();
    }

    static string Title(LlmGateway gateway) => string.IsNullOrWhiteSpace(gateway.Name) ? L.T("llm_gateway_unnamed") : gateway.Name;

    // The gateways in the list and in every service's picker.
    void ShowNames()
    {
        bool was = rendering;
        rendering = true;
        try
        {
            var choices = draft.Gateways.Select(gateway => new Choice(gateway.Id, Title(gateway))).ToArray();
            string? selected = (gateways.SelectedItem as Choice)?.Id;
            Fill(gateways.Items, choices);
            gateways.SelectedIndex = choices.Length == 0 ? -1 : Math.Max(0, Array.FindIndex(choices, choice => choice.Id == selected));
            foreach (var (route, picker, _) in services)
            {
                string id = route.Gateway(draft);
                var offered = choices.Prepend(new("", L.T("llm_default")));
                if (route.Name is "Translation" or "Ax")
                    offered = offered.Concat(draft.Routes.Select(group => new Choice(group.Id, GroupName(group))));
                if (id.Length > 0 && offered.All(choice => choice.Id != id))
                    offered = offered.Append(new(id, L.F("llm_gateway_removed", removed.GetValueOrDefault(id, id))));
                var items = offered.ToArray();
                Fill(picker.Items, items);
                picker.SelectedIndex = Array.FindIndex(items, choice => choice.Id == id);
            }
        }
        finally { rendering = was; }
        // Only what differs: a name changes with every key typed.
        static void Fill(IList items, Choice[] choices)
        {
            while (items.Count > choices.Length) items.RemoveAt(items.Count - 1);
            for (int i = 0; i < choices.Length; i++)
                if (i == items.Count) items.Add(choices[i]);
                else if (!choices[i].Equals(items[i])) items[i] = choices[i];
        }
    }

    void Select(string id)
    {
        for (int i = 0; i < gateways.Items.Count; i++)
            if (((Choice)gateways.Items[i]!).Id == id) gateways.SelectedIndex = i;
        ShowGateway();
    }

    void ShowGateway()
    {
        rendering = true;
        try
        {
            var gateway = Selected;
            name.Text = gateway?.Name ?? "";
            url.Text = gateway?.BaseUrl ?? "";
            key.Text = gateway == null ? "" : keys.GetValueOrDefault(gateway.Id, "");
            key.PlaceholderText = gateway == null ? "" : loaded?.Gateways.Any(known => known.Id == gateway.Id) == true
                ? L.T("llm_key_keep") : L.T("voice_key_required");
            name.Enabled = url.Enabled = remove.Enabled = gateway != null;
            key.Enabled = apiHeader.Enabled = gateway != null && !gateway.Keyless;
            noKey.Enabled = gateway != null;
            noKey.Checked = gateway?.Keyless == true;
            apiHeader.Checked = gateway?.ApiKeyHeader == true;
            discover.Enabled = gateway != null && !Edits && !Stale;
        }
        finally { rendering = false; }
    }

    void ShowState()
    {
        if (Edits) saved = false;
        discover.Enabled = Selected != null && !Edits && !Stale;
        testGroup.Enabled = Group != null && !Edits && !Stale;
        bool busy = view.Busy || sending, idle = !busy && view.Supported;
        // Disabling a focused control moves the focus on; it comes back with
        // the answer unless the person has moved it since.
        if (!idle && editable) resume = ActiveControl;
        foreach (TabPage page in tabs.TabPages) page.Controls[0].Enabled = idle && loaded != null;
        save.Enabled = idle && loaded != null && !Stale;
        clear.Enabled = idle;
        reload.Enabled = !busy;
        working.Visible = busy;
        if (idle && !editable && (ActiveControl == null || ActiveControl == close)) resume?.Focus();
        editable = idle;
        var lines = new List<string>();
        if (view.Error.Length > 0) lines.Add(view.Error);
        if (!busy && view.Error.Length > 0 && spent.Count > 0) lines.Add(L.T("llm_key_retype"));
        if (!busy && Stale) lines.Add(L.T("llm_changed_elsewhere"));
        if (!busy && loaded == null && lines.Count == 0) lines.Add(L.T("llm_not_read"));
        if (saved && lines.Count == 0) lines.Add(L.T("llm_saved"));
        string text = string.Join(Environment.NewLine, lines);
        status.Visible = text.Length > 0;
        if (status.Text != text) status.Text = text;
    }

    // The settings page's lines: what the host uses, without any key.
    public static IEnumerable<string> Describe(GatewayView view, bool ax)
    {
        var lines = new List<string>();
        if (view.Error.Length > 0) lines.Add(view.Error + Environment.NewLine);
        if (view.Config is not {} config)
        {
            lines.Add(view.Busy ? L.T("llm_loading") : L.T("llm_not_read"));
            return lines;
        }
        lines.Add(L.T("llm_gateways"));
        if (config.Gateways.Count == 0) lines.Add(L.T("common_none"));
        lines.AddRange(config.Gateways.Select(gateway => gateway.Name + "    " + gateway.BaseUrl));
        lines.Add(Environment.NewLine + L.T("llm_services"));
        foreach (var route in Routes(ax))
        {
            string id = route.Gateway(config);
            string gateway = id.Length == 0 ? L.T("llm_default") : config.Gateways.FirstOrDefault(g => g.Id == id)?.Name ?? config.Routes.FirstOrDefault(g => g.Id == id)?.Name ?? id;
            lines.Add(route.Label + "    " + string.Join(" · ", new[] { gateway, id.Length == 0 ? "" : route.Model(config) }
                .Where(part => part.Length > 0)));
        }
        lines.Add(Environment.NewLine + L.F("llm_glossary_count", config.Glossary.Split('\n').Count(line => line.Trim().Length > 0)));
        return lines;
    }
}
