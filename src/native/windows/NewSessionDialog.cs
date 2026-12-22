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
    readonly Label placesLabel = Caption(L.T("new_session_places"));
    readonly ListView places = new() { Name = "Places", AccessibleName = L.T("new_session_places"),
        Dock = DockStyle.Fill, View = View.Details, FullRowSelect = true, HideSelection = false, MultiSelect = false,
        HeaderStyle = ColumnHeaderStyle.Nonclickable, Height = 120 };
    readonly TextBox model = new() { Name = "Model", Dock = DockStyle.Fill };
    readonly Button models = new() { Name = "Models", Text = L.T("new_session_choose") + " ▾", AccessibleName = L.T("new_session_choose_model"), AutoSize = true };
    readonly CheckBox catboss = new() { Name = "CatBoss", Text = L.T("new_session_use_catboss"), AutoSize = true };
    readonly Label modelLabel = Caption(L.T("chat_options_model"));
    readonly Label modelHelp = Caption("");
    readonly Label promptLabel = Caption(L.T("new_session_first_message")), promptHelp = Caption(L.T("new_session_prompt_help"));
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

    static ComboBox Picker(string name, string label) => new()
        { Name = name, AccessibleName = label, Dock = DockStyle.Fill, DropDownStyle = ComboBoxStyle.DropDownList };
    static Label Caption(string text) => new() { Text = text, AutoSize = true, MaximumSize = new Size(440, 0) };

    public NewSessionDialog(NewSessionView form, NativeCreate? draft, Action<Intent> send)
    {
        SuspendLayout();
        this.form = form;
        this.send = send;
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
        Add(placesLabel);
        Add(places);
        model.AccessibleName = L.T("chat_options_model");
        Add(modelLabel);
        Add(Row(model, models));
        Add(catboss);
        Add(modelHelp);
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
                directory.Clear();
                model.Clear();
                catboss.Checked = false;
                send(new() { NewSessionSelect = new() { DeviceId = chosen.Id } });
            }
        };
        provider.SelectedIndexChanged += (_, _) =>
        {
            if (!rendering && provider.SelectedItem is Choice chosen && chosen.Id != this.form.Provider)
            {
                directory.Clear();
                model.Clear();
                catboss.Checked = false;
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
        model.TextChanged += (_, _) => UpdateCreate();
        prompt.TextChanged += (_, _) => UpdateCreate();
        catboss.CheckedChanged += (_, _) => { ShowModel(); UpdateCreate(); };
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
    internal bool Ready => Provider is {} chosen && !form.Creating && directory.Text.Trim().Length > 0
        && (!chosen.NeedsPrompt || !string.IsNullOrWhiteSpace(prompt.Text))
        && (!catboss.Checked || model.Text.Trim().Length > 0);

    void UpdateCreate() => create.Enabled = Ready;

    void Create()
    {
        if (!Ready) return;
        send(new() { NewSessionCreate = new() { DeviceId = form.DeviceId, Provider = form.Provider,
            Directory = directory.Text.Trim(), Model = model.Text.Trim(), Prompt = prompt.Text, Catboss = IsCli && catboss.Checked } });
        DialogResult = DialogResult.OK;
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
        model.PlaceholderText = catboss.Checked ? L.T("new_session_catboss_model") : L.T("new_session_model_placeholder");
        modelLabel.Visible = model.Visible = modelHelp.Visible = !form.FixedTarget;
        models.Visible = !form.FixedTarget && form.Models.Count > 0 && !catboss.Checked;
        promptHelp.Text = form.RequiresUnlocked ? L.T("new_session_unlocked") : L.T("new_session_prompt_help");
        modelHelp.Text = catboss.Checked ? L.T("new_session_catboss_help") : L.T("new_session_model_help");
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
            if (!PlacesEqual(form.Places))
            {
                places.BeginUpdate();
                places.Items.Clear();
                foreach (var place in form.Places)
                    places.Items.Add(new ListViewItem([place.Name, place.Detail, place.Path]) { Tag = place.Path });
                places.EndUpdate();
            }
            placesLabel.Visible = places.Visible = form.Places.Count > 0;
            if (!IsCli) catboss.Checked = false;
            catboss.Visible = IsCli;
            bool needsPrompt = Provider?.NeedsPrompt == true;
            promptLabel.Visible = prompt.Visible = promptHelp.Visible = needsPrompt;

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
