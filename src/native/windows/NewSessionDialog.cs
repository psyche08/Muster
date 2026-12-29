using Muster.App;

namespace Muster.Windows;

// The one way to start an agent session (ADR 0020): a device, any provider
// it offers (a CLI or a desktop app), a folder typed, picked from the
// device's places or browsed there, and an optional model. Rust owns every
// choice and answers each selection and listing in the next view; this form
// keeps only what is typed.
internal sealed class NewSessionDialog : Form
{
    sealed record Choice(string Id, string Label)
    {
        public override string ToString() => Label;
    }
    sealed record Folder(string Name, string Path, bool Repository)
    {
        public override string ToString() => Repository ? Name + "    git" : Name; // i18n: git marks a repository
    }

    readonly Action<Intent> send;
    readonly ComboBox device = Picker("Device", L.T("common_device")), provider = Picker("Provider", L.T("new_session_provider"));
    readonly Label folderLabel = Caption("");
    readonly TextBox directory = new() { Name = "Directory", Dock = DockStyle.Fill };
    readonly Button browse = new() { Name = "Browse", AutoSize = true };
    readonly Label placesLabel = Caption("");
    readonly Button refresh = new() { Name = "RefreshPlaces", Text = L.T("common_refresh"), AutoSize = true };
    readonly TextBox search = new() { Name = "SearchPlaces", AccessibleName = L.T("new_session_search_places"),
        PlaceholderText = L.T("new_session_search_places"), Dock = DockStyle.Fill };
    readonly Label placesNotice = new() { Name = "PlacesNotice", AutoSize = true, ForeColor = WorkspaceStyle.Muted, MaximumSize = new Size(440, 0) };
    readonly ListView places = new() { Name = "Places",
        Dock = DockStyle.Fill, View = View.Details, FullRowSelect = true, HideSelection = false, MultiSelect = false,
        HeaderStyle = ColumnHeaderStyle.Nonclickable, Height = 120 };
    readonly TextBox model = new() { Name = "Model", Dock = DockStyle.Fill };
    readonly Button models = new() { Name = "Models", Text = L.T("new_session_choose") + " ▾", AccessibleName = L.T("new_session_choose_model"), AutoSize = true };
    readonly ComboBox routes = Picker("GatewayChoices", L.T("new_session_gateway_model"));
    string GatewayHandle => routes.SelectedItem is Choice route ? route.Id : "";
    readonly CheckBox gateway = new() { Name = "Gateway", Text = L.T("new_session_use_gateway"), AutoSize = true };
    readonly Label modelLabel = Caption(L.T("chat_options_model"));
    readonly Label modelHelp = Caption("");
    readonly Label effortLabel = Caption(L.T("new_session_effort"));
    readonly ComboBox effort = Picker("Effort", L.T("new_session_effort"));
    readonly CheckBox translate = new() { Name = "AutoTranslate", Text = L.T("translation_auto"), AutoSize = true };
    readonly Label translateHelp = Caption("");
    readonly Label promptLabel = Caption(L.T("new_session_first_message")), promptHelp = Caption("");
    readonly TextBox prompt = new() { Name = "Prompt", AccessibleName = L.T("new_session_first_message"), Dock = DockStyle.Fill,
        Multiline = true, AcceptsReturn = true, ScrollBars = ScrollBars.Vertical, MinimumSize = new Size(0, 80) };
    readonly Button create = new() { Name = "Create", Text = L.T("new_session_create"), AutoSize = true };
    readonly Button cancel = new() { Text = L.T("common_cancel"), DialogResult = DialogResult.Cancel, AutoSize = true };
    readonly Panel fields = new() { Name = "NewSessionFields", Dock = DockStyle.Fill };
    readonly Panel folders = new() { Name = "FolderBrowser", Dock = DockStyle.Fill, Visible = false };
    readonly Label folderPath = new() { Name = "FolderPath", Dock = DockStyle.Top, AutoEllipsis = true,
        Font = WorkspaceStyle.SecondaryFont, Padding = new Padding(0, 0, 0, 6) };
    readonly Label folderNotice = new() { Name = "FolderNotice", Dock = DockStyle.Top, AutoSize = true,
        ForeColor = WorkspaceStyle.Muted, Padding = new Padding(0, 4, 0, 4), MaximumSize = new Size(440, 0) };
    readonly ListBox entries = new() { Name = "Folders", AccessibleName = L.T("new_session_sub_folders"), Dock = DockStyle.Fill,
        IntegralHeight = false };
    readonly Button up = new() { Name = "Up", AutoSize = true }, home = new() { Name = "Home", Text = L.T("new_session_home_folder"), AutoSize = true };
    readonly Button use = new() { Name = "UseFolder", Text = L.T("new_session_use_folder"), AutoSize = true };
    readonly Button back = new() { Name = "BackToForm", Text = L.T("common_back"), AutoSize = true };
    NewSessionView form;
    bool rendering;
    string chosenEffort = "";
    // Null until the person changes the switch: Rust's default for the target applies.
    bool? autoTranslation;
    // A refused draft whose device and provider Rust has not selected yet. Its
    // folder and model belong to that target, so nothing is created before then.
    NativeCreate? restoring;

    static ComboBox Picker(string name, string label) => new()
        { Name = name, AccessibleName = label, Dock = DockStyle.Fill, DropDownStyle = ComboBoxStyle.DropDownList };
    static Label Caption(string text) => new() { Text = text, AutoSize = true, MaximumSize = new Size(440, 0) };

    public NewSessionDialog(NewSessionView form, NativeCreate? draft, Action<Intent> send)
    {
        promptHelp.Name = "PromptHelp";
        SuspendLayout();
        this.form = form;
        this.send = send;
        if (draft != null && !Offers(form, draft)) draft = null;
        if (draft != null && (draft.DeviceId, draft.Provider) != (form.DeviceId, form.Provider)) restoring = draft;
        Text = L.T("agent_new_session");
        StartPosition = FormStartPosition.CenterParent;
        MinimizeBox = MaximizeBox = false;
        ShowInTaskbar = false;
        AutoScaleDimensions = new SizeF(96, 96);
        AutoScaleMode = AutoScaleMode.Dpi;
        ClientSize = new Size(500, 560);
        MinimumSize = new Size(360, 300);

        var viewport = new Panel { Dock = DockStyle.Fill, AutoScroll = true };
        var table = new TableLayoutPanel { Dock = DockStyle.Top, Padding = new Padding(14),
                                           ColumnCount = 1, AutoSize = true, AutoSizeMode = AutoSizeMode.GrowAndShrink };
        table.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        viewport.Controls.Add(table);
        void Add(Control control)
        {
            int row = table.RowCount++;
            table.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            table.Controls.Add(control, 0, row);
        }
        void Field(string label, Control control)
        {
            Add(Caption(label));
            Add(control);
        }
        static TableLayoutPanel Row(Control fill, Control side)
        {
            var row = new TableLayoutPanel { Dock = DockStyle.Fill, AutoSize = true, ColumnCount = 2, Margin = Padding.Empty };
            row.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
            row.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            fill.Anchor = AnchorStyles.Left | AnchorStyles.Right;
            fill.Dock = DockStyle.None;
            row.Controls.Add(fill, 0, 0);
            row.Controls.Add(side, 1, 0);
            return row;
        }
        Field(L.T("common_device"), device);
        Field(L.T("new_session_provider"), provider);
        Add(folderLabel);
        directory.AccessibleName = L.T("new_session_folder");
        Add(directory);
        browse.Anchor = AnchorStyles.Left;
        Add(browse);
        Add(Row(placesLabel, refresh));
        Add(search);
        Add(placesNotice);
        Add(places);
        model.AccessibleName = L.T("chat_options_model");
        Add(modelLabel);
        Add(Row(model, models));
        Add(effortLabel);
        Add(effort);
        Add(gateway);
        Add(routes);
        Add(modelHelp);
        Add(translate);
        Add(translateHelp);
        Add(promptLabel);
        Add(prompt);
        Add(promptHelp);
        places.Columns.AddRange([new() { Text = L.T("device_field_name") }, new() { Text = L.T("device_field_kind") },
            new() { Text = L.T("new_session_folder") }]);
        var buttons = new FlowLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true,
                                           FlowDirection = FlowDirection.RightToLeft, Padding = new Padding(6) };
        buttons.Controls.AddRange([create, cancel]);
        fields.Controls.AddRange([viewport, buttons]);

        var navigation = new FlowLayoutPanel { Dock = DockStyle.Top, AutoSize = true, Padding = new Padding(0, 0, 0, 4) };
        navigation.Controls.AddRange([up, home]);
        var choose = new FlowLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true,
                                          FlowDirection = FlowDirection.RightToLeft, Padding = new Padding(0, 6, 0, 0) };
        choose.Controls.AddRange([use, back]);
        folders.Padding = new Padding(14, 14, 14, 8);
        folders.Controls.AddRange([entries, folderNotice, navigation, folderPath, choose]);
        Controls.AddRange([fields, folders]);
        AcceptButton = create;
        CancelButton = cancel;

        device.SelectedIndexChanged += (_, _) =>
        {
            if (!rendering && device.SelectedItem is Choice chosen && chosen.Id != this.form.DeviceId)
            {
                ClearTarget();
                send(new() { NewSessionSelect = new() { DeviceId = chosen.Id } });
            }
        };
        provider.SelectedIndexChanged += (_, _) =>
        {
            if (!rendering && provider.SelectedItem is Choice chosen && chosen.Id != this.form.Provider)
            {
                ClearTarget();
                send(new() { NewSessionSelect = new() { DeviceId = this.form.DeviceId, Provider = chosen.Id } });
            }
        };
        directory.TextChanged += (_, _) => { MarkPlace(); UpdateCreate(); };
        places.SelectedIndexChanged += (_, _) =>
        {
            if (!rendering && places.SelectedItems.Count == 1 && places.SelectedItems[0].Tag is string path && directory.Text != path)
                directory.Text = path;
        };
        places.SizeChanged += (_, _) => SizePlaces();
        model.TextChanged += (_, _) =>
        {
            // Each model offers its own levels.
            if (!rendering) chosenEffort = "";
            ShowEffort();
            UpdateCreate();
        };
        effort.SelectedIndexChanged += (_, _) =>
        {
            if (!rendering && effort.SelectedItem is Choice level) chosenEffort = level.Id;
        };
        translate.Click += (_, _) => autoTranslation = translate.Checked;
        search.TextChanged += (_, _) => { ShowPlaces(); MarkPlace(); };
        refresh.Click += (_, _) =>
        {
            // A place picked from the old list may be gone from the new one.
            if (this.form.Places.Any(place => place.Path == directory.Text)) directory.Clear();
            search.Clear();
            send(new() { NewSessionSelect = new() { DeviceId = this.form.DeviceId, Provider = this.form.Provider } });
        };
        prompt.TextChanged += (_, _) => UpdateCreate();
        routes.SelectedIndexChanged += (_, _) => UpdateCreate();
        gateway.CheckedChanged += (_, _) => { ShowModel(); UpdateCreate(); };
        models.Click += (_, _) =>
        {
            var menu = new ContextMenuStrip();
            menu.Items.Add(L.T("new_session_provider_default"), null, (_, _) => model.Text = "");
            foreach (string name in this.form.Models)
                menu.Items.Add(name, null, (_, _) => model.Text = name);
            menu.ShowBelow(models);
        };
        browse.Click += (_, _) => ShowFolders(true);
        create.Click += (_, _) => Create();
        entries.DoubleClick += (_, _) => { if (entries.SelectedItem is Folder f) Browse(f.Path); };
        entries.KeyDown += (_, e) =>
        {
            if (e.KeyData != Keys.Enter || entries.SelectedItem is not Folder f) return;
            e.SuppressKeyPress = true;
            Browse(f.Path);
        };
        up.Click += (_, _) => Browse(this.form.Browser?.Parent ?? "");
        home.Click += (_, _) => Browse("");
        use.Click += (_, _) =>
        {
            directory.Text = this.form.Browser?.Path ?? "";
            ShowFolders(false);
            directory.Focus();
        };
        back.Click += (_, _) => ShowFolders(false);
        Shown += (_, _) => send(new() { NewSessionSelect = draft == null ? new()
            : new() { DeviceId = draft.DeviceId, Provider = draft.Provider } });
        if (draft != null)
        {
            directory.Text = draft.Directory;
            prompt.Text = draft.Prompt;
            model.Text = draft.Model;
            chosenEffort = draft.Effort;
            autoTranslation = draft.HasAutoTranslation ? draft.AutoTranslation : null;
        }
        Display(form);
        ResumeLayout(true);
    }

    protected override void OnLoad(EventArgs e)
    {
        base.OnLoad(e);
        var area = System.Windows.Forms.Screen.FromControl(Owner ?? this).WorkingArea;
        Size = new Size(Math.Min(area.Width, Width), Math.Min(area.Height, Height));
        if (Owner != null) CenterToParent();
        places.Columns[0].Width = LogicalToDeviceUnits(130);
        places.Columns[1].Width = LogicalToDeviceUnits(120);
        SizePlaces();
    }

    NewSessionDevice? Device => form.Devices.FirstOrDefault(d => d.DeviceId == form.DeviceId);
    NewSessionProvider? Provider => Device?.Providers.FirstOrDefault(p => p.Id == form.Provider);
    bool IsCli => Provider?.Kind == "cli";
    static bool Offers(NewSessionView form, NativeCreate draft) => form.Devices.Any(d =>
        d.DeviceId == draft.DeviceId && d.Providers.Any(p => p.Id == draft.Provider));
    internal bool Ready => Provider is {} chosen && !form.Creating && restoring == null && form.AutoTranslation?.Busy != true && directory.Text.Trim().Length > 0
        && (!chosen.NeedsPrompt || !string.IsNullOrWhiteSpace(prompt.Text))
        && (!gateway.Checked || GatewayHandle.Length > 0);

    void UpdateCreate() => create.Enabled = Ready;

    void Create()
    {
        if (!Ready) return;
        var request = new NewSessionCreate { DeviceId = form.DeviceId, Provider = form.Provider,
            Directory = directory.Text.Trim(), Model = gateway.Checked ? "" : model.Text.Trim(), Effort = effort.SelectedItem is Choice level ? level.Id : "",
            Prompt = prompt.Text, GatewayHandle = IsCli && gateway.Checked ? GatewayHandle : "" };
        if (form.AutoTranslation is { Available: true }) request.AutoTranslation = translate.Checked;
        send(new() { NewSessionCreate = request });
        DialogResult = DialogResult.OK;
    }

    void ClearTarget()
    {
        directory.Clear();
        model.Clear();
        search.Clear();
        gateway.Checked = false;
        chosenEffort = "";
        autoTranslation = null;
        restoring = null;
    }

    void Browse(string path) => send(new() { NewSessionBrowse = new() { DeviceId = form.DeviceId, Path = path } });

    void ShowFolders(bool show)
    {
        fields.Visible = !show;
        folders.Visible = show;
        AcceptButton = show ? null : create;
        CancelButton = show ? back : cancel;
        if (!show) return;
        if (form.Browser is not { Path.Length: > 0 } && form.Browser?.Loading != true) Browse("");
        entries.Focus();
    }

    void ShowModel()
    {
        bool orca = form.SelectsOrcaAgent;
        modelLabel.Text = model.AccessibleName = orca ? L.T("new_session_orca_agent") : L.T("chat_options_model");
        models.AccessibleName = orca ? L.T("new_session_choose_orca_agent") : L.T("new_session_choose_model");
        model.PlaceholderText = orca ? L.T("new_session_orca_agent_id")
            : gateway.Checked ? L.T("new_session_gateway_model") : L.T("new_session_model_placeholder");
        modelLabel.Visible = modelHelp.Visible = !form.FixedTarget;
        model.Visible = !form.FixedTarget && !gateway.Checked;
        routes.Visible = IsCli && gateway.Checked;
        models.Visible = !form.FixedTarget && form.Models.Count > 0 && !gateway.Checked;
        string where = Device?.Name ?? L.T("new_session_the_device");
        promptHelp.Text = form.RequiresUnlocked ? L.F("new_session_unlocked", where) : L.F("new_session_prompt_help", where);
        modelHelp.Text = orca ? L.T("new_session_orca_agent_help")
            : gateway.Checked ? L.T("new_session_gateway_help") : L.T("new_session_model_help");
        if (IsCli && form.GatewayError.Length > 0) modelHelp.Text = form.GatewayError;
        ShowEffort();
    }

    // The named model's own levels, else those for keeping the app's current model.
    void ShowEffort()
    {
        effortLabel.Visible = effort.Visible = !form.FixedTarget && form.Efforts.Count > 0;
        var levels = form.ModelChoices.FirstOrDefault(m => m.Name == model.Text.Trim())?.Efforts ?? form.Efforts;
        var items = levels.Select(level => new Choice(level, level)).Prepend(new("", L.T("new_session_provider_default"))).ToList();
        if (items.All(item => item.Id != chosenEffort))
        {
            // The app's own levels may still be on their way.
            if (form.PlacesLoading || restoring != null) items.Add(new(chosenEffort, chosenEffort));
            else chosenEffort = "";
        }
        bool was = rendering;
        rendering = true;
        try { Fill(effort, items.ToArray(), c => c.Id == chosenEffort); }
        finally { rendering = was; }
        effort.Enabled = levels.Count > 0;
    }

    void ShowTranslation()
    {
        var status = form.AutoTranslation;
        translate.Visible = status != null;
        translate.Enabled = status is { Available: true, Busy: false };
        translate.Checked = status is { Available: true } && (autoTranslation ?? status.Enabled);
        translateHelp.Text = status is { Available: true } ? L.T("new_session_translation_help") : L.T("translation_unavailable");
        translateHelp.Visible = status is { Busy: false } or { Available: true };
    }

    void ShowPlaces()
    {
        string query = search.Text.Trim();
        var shown = form.Places.Where(place => query.Length == 0
            || place.Name.Contains(query, StringComparison.CurrentCultureIgnoreCase)
            || place.Path.Contains(query, StringComparison.CurrentCultureIgnoreCase)).ToArray();
        if (!PlacesEqual(shown))
        {
            places.BeginUpdate();
            places.Items.Clear();
            foreach (var place in shown)
                places.Items.Add(new ListViewItem([place.Name, place.Detail, place.Path]) { Tag = place.Path });
            places.EndUpdate();
        }
        placesLabel.Text = form.PlaceKind switch
        {
            "project" => L.T("new_session_places_projects"),
            "environment" => L.T("new_session_places_environments"),
            "workspace" => L.T("new_session_places_workspaces"),
            _ => L.T("new_session_places_recent")
        };
        places.AccessibleName = placesLabel.Text;
        refresh.AccessibleName = L.F("new_session_refresh_places", placesLabel.Text);
        placesLabel.Visible = refresh.Visible = Provider != null;
        refresh.Enabled = !form.PlacesLoading;
        placesNotice.Text = form.PlacesError.Length > 0 ? form.PlacesError
            : form.PlacesLoading ? L.T("new_session_places_loading")
            : form.Places.Count == 0 ? L.T("new_session_places_none")
            : shown.Length == 0 ? L.T("new_session_places_no_match") : "";
        placesNotice.Visible = Provider != null && placesNotice.Text.Length > 0;
        search.Visible = form.Places.Count > 5 || query.Length > 0;
        places.Visible = shown.Length > 0;
    }

    void MarkPlace()
    {
        bool was = rendering;
        rendering = true;
        try
        {
            foreach (ListViewItem item in places.Items)
                item.Selected = (string)item.Tag! == directory.Text;
        }
        finally { rendering = was; }
    }

    void SizePlaces()
    {
        if (places.Columns.Count == 3)
            places.Columns[2].Width = Math.Max(LogicalToDeviceUnits(120),
                places.ClientSize.Width - places.Columns[0].Width - places.Columns[1].Width);
    }

    static string FolderName(string path)
    {
        var name = path.TrimEnd('/', '\\').Split('/', '\\').LastOrDefault(part => part.Length > 0);
        return string.IsNullOrEmpty(name) ? path : name;
    }

    static void Fill<T>(ComboBox picker, T[] items, Func<T, bool> chosen)
    {
        if (!picker.Items.Cast<T>().SequenceEqual(items))
        {
            picker.BeginUpdate();
            picker.Items.Clear();
            picker.Items.AddRange(items.Cast<object>().ToArray());
            picker.EndUpdate();
        }
        picker.SelectedIndex = Array.FindIndex(items, item => chosen(item));
    }

    public void Display(NewSessionView? next)
    {
        if (next is not { Devices.Count: > 0 })
        {
            DialogResult = DialogResult.Cancel;
            return;
        }
        // Rust can move the form itself, when a device goes offline or a provider
        // is gone: a folder typed for the old target must not reach the new one.
        bool moved = (next.DeviceId, next.Provider) != (form.DeviceId, form.Provider);
        bool arrived = restoring != null && (next.DeviceId, next.Provider) == (restoring.DeviceId, restoring.Provider);
        if (arrived) restoring = null;
        else if (moved || restoring != null && !Offers(next, restoring)) ClearTarget();
        if (moved && folders.Visible) ShowFolders(false);
        form = next;
        rendering = true;
        try
        {
            var target = Device;
            Fill(device, form.Devices.Select(d => new Choice(d.DeviceId, d.IsSelf ? L.F("device_name_this_device", d.Name) : d.Name)).ToArray(),
                 c => c.Id == form.DeviceId);
            Fill(provider, target?.Providers.Select(p => new Choice(p.Id, p.Label)).ToArray() ?? [],
                 c => c.Id == form.Provider);
            string where = target?.Name ?? L.T("new_session_the_device");
            folderLabel.Text = L.F("new_session_folder_on", where);
            browse.Text = L.F("new_session_browse_on", where);
            browse.Visible = form.CanBrowse;
            ShowPlaces();
            if (!IsCli) gateway.Checked = false;
            gateway.Visible = IsCli;
            var current = GatewayHandle;
            Fill(routes, form.Gateways.Select(g => new Choice(g.Handle, g.Name + (g.External ? " · HTTPS" : " · LAN / VNet")))
                .Prepend(new Choice("", L.T("new_session_gateway_model"))).ToArray(), c => c.Id == current);
            bool needsPrompt = Provider?.NeedsPrompt == true;
            promptLabel.Visible = prompt.Visible = promptHelp.Visible = needsPrompt;
            ShowTranslation();

            var listing = form.Browser ?? new NewSessionBrowser();
            folderPath.Text = listing.Path.Length == 0 ? L.T("new_session_folders") : listing.Path;
            up.Visible = listing.Parent.Length > 0;
            up.Text = L.F("new_session_up_to", FolderName(listing.Parent));
            home.Visible = listing.Home.Length > 0 && listing.Home != listing.Path;
            var notices = new List<string>();
            if (listing.Error.Length > 0) notices.Add(listing.Error);
            if (listing.Loading && listing.Entries.Count == 0) notices.Add(L.T("new_session_loading_folders"));
            if (listing.Truncated) notices.Add(L.F("new_session_folders_truncated", 500));
            if (listing.Entries.Count == 0 && !listing.Loading && listing.Error.Length == 0 && listing.Path.Length > 0)
                notices.Add(L.T("new_session_no_sub_folders"));
            folderNotice.Text = string.Join(Environment.NewLine, notices);
            folderNotice.Visible = notices.Count > 0;
            var rows = listing.Entries.Select(entry => new Folder(entry.Name, entry.Path, entry.Repository)).ToArray();
            if (!entries.Items.Cast<Folder>().SequenceEqual(rows))
            {
                entries.BeginUpdate();
                entries.Items.Clear();
                entries.Items.AddRange(rows);
                entries.EndUpdate();
            }
            use.Enabled = listing.Path.Length > 0 && !listing.Loading;
        }
        finally { rendering = false; }
        MarkPlace();
        ShowModel();
        UpdateCreate();
    }

    bool PlacesEqual(IList<NewSessionPlace> next) =>
        places.Items.Count == next.Count && places.Items.Cast<ListViewItem>().Zip(next).All(pair =>
            pair.First.SubItems[0].Text == pair.Second.Name && pair.First.SubItems[1].Text == pair.Second.Detail &&
            (string)pair.First.Tag! == pair.Second.Path);
}
