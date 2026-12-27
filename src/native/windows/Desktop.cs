using Google.Protobuf;
using Muster.App;
using System.Collections.Concurrent;
using System.Diagnostics;
using System.Text;
using Page = Muster.App.Screen;

namespace Muster.Windows;

internal sealed class Desktop : Form
{
    sealed record Row(string Label, Intent Action)
    {
        public override string ToString() => Label;
    }
    readonly FlowLayoutPanel nav = Bar(), actions = Bar();
    readonly SettingsGroups settingsGroups = new() { Visible = false };
    readonly WorkDisplaySettings workDisplay = new();
    readonly ChoicesPanel appearanceChoices;
    readonly TranslationSettings translationSettings = new();
    readonly CheckBox requireLockedUseAuth = new() { Name = "RequireLockedUseAuth",
        Text = L.T("settings_require_locked_use_auth"), AutoCheck = false,
        Dock = DockStyle.Top, AutoSize = true, Visible = false };
    // Bound to DesktopUpdateView.automatic; the choice is stored here and sent to Rust (ADR 0021).
    readonly CheckBox automaticUpdates = new() { Name = "AutomaticUpdates", Text = L.T("desktop_update_automatic"), AutoCheck = false,
        Dock = DockStyle.Top, AutoSize = true, Margin = Padding.Empty };
    readonly NotedSwitch testUpdates = new("TestUpdates", L.T("desktop_update_test"), L.T("desktop_update_test_note"));
    // Rows keep their order; docked siblings change places when first shown.
    readonly ChoicesPanel updateChoices, translationChoices;
    readonly FlowLayoutPanel utilities = Bar();
    readonly Button back, agentsTab, terminalsTab, remoteTab, multicaTab;
    readonly FlowLayoutPanel switcher = new() { Name = "WorkspaceSwitcher", AutoSize = true,
        AutoSizeMode = AutoSizeMode.GrowAndShrink, WrapContents = false, Margin = Padding.Empty,
        BackColor = WorkspaceStyle.Track, Padding = new Padding(2) };
    readonly TableLayoutPanel toolbar = new() { Dock = DockStyle.Top, AutoSize = true, ColumnCount = 3, RowCount = 1,
        Padding = new Padding(8, 2, 8, 2) };
    readonly Panel header = new() { Dock = DockStyle.Top };
    readonly Label title = new() { Name = "WorkspaceTitle", Dock = DockStyle.Fill, AutoEllipsis = true,
        UseMnemonic = false, TextAlign = ContentAlignment.MiddleLeft,
        Font = new Font("Segoe UI", 10.5f, FontStyle.Bold) }; // i18n: font name
    readonly Label sessionContext = new() { Name = "SessionContext", Dock = DockStyle.Right, Visible = false,
        AutoEllipsis = true, UseMnemonic = false, TextAlign = ContentAlignment.MiddleRight,
        Font = WorkspaceStyle.SecondaryFont, ForeColor = WorkspaceStyle.Muted };
    readonly FlowLayoutPanel fileActions = new() { Dock = DockStyle.Right, WrapContents = false,
        AutoSize = true, AutoSizeMode = AutoSizeMode.GrowAndShrink, Visible = false };
    readonly Label status = new() { Dock = DockStyle.Bottom, Height = 30, AutoEllipsis = true };
    readonly ListBox list = new() { Dock = DockStyle.Left, Width = 310, IntegralHeight = false, HorizontalScrollbar = true };
    readonly TextBox output = new() { Dock = DockStyle.Fill, Multiline = true, ScrollBars = ScrollBars.Both,
                                      ReadOnly = true, WordWrap = false };
    readonly WorkspaceWelcome chatWelcome = new() { Visible = false };
    readonly DesktopChatSidebar chatSidebar = new() { Dock = DockStyle.Left, Visible = false };
    readonly AgentSidebar agentSidebar = new() { Dock = DockStyle.Left, Visible = false };
    (string Device, string Session)? readingScope;
    readonly RemoteWorkspace remote = new() { Dock = DockStyle.Fill, Visible = false };
    readonly JumpToLatest jump = new();
    readonly TranscriptSteps transcript = new();
    readonly HistoryTranscript history = new() { Dock = DockStyle.Fill, Visible = false };
    readonly ConversationTerminal conversationTerminal = new() { Dock = DockStyle.Fill, Visible = false };
    readonly SessionTrace trace = new() { Dock = DockStyle.Fill, Visible = false };
    readonly RelatedSessions related = new() { Dock = DockStyle.Fill, Visible = false };
    readonly SessionTabs sessionTabs = new() { Visible = false };
    (string Device, string Session)? tabScope;
    SessionTab selectedTab;
    RunHistoryDialog? runHistory;
    ChatOptionsDialog? chatOptions;
    VoiceInputDialog? voiceSetup;
    LlmApiDialog? llmApi;
    MergeGroupDialog? mergeGroup;
    ReportDialog? report;
    readonly BrowserPanel browserPanel = new() { Dock = DockStyle.Fill, Visible = false };
    readonly InvitePanel invitePanel;
    readonly TerminalGrid terminal = new() { Dock = DockStyle.Fill, Visible = false };
    readonly TerminalDirectory terminalDirectory = new() { Dock = DockStyle.Fill, Visible = false };
    readonly SourcePreview preview = new() { Dock = DockStyle.Fill, Visible = false };
    readonly QueuedMessages queue = new();
    readonly LockedUseStatus lockedUse = new();
    readonly TranslationBar translation = new();
    readonly HandoffMenu handoff = new();
    readonly ComposerVoice microphone;
    readonly SpeechPlayer speech = new();
    readonly ToolTip tips = new();
    readonly HashSet<string> admitted = new();
    readonly Panel column = new() { Name = "ReadingColumn", Dock = DockStyle.Fill };
    readonly ComposerSurface composerSurface = new();
    readonly Panel composerTools = new() { Dock = DockStyle.Bottom, Visible = false };
    readonly Button sendDraft = new WorkspaceButton { Name = "SendDraft", Text = "↑", AccessibleName = L.T("chat_send_message"),
        Dock = DockStyle.Right, AutoSize = false, Capsule = true, Padding = Padding.Empty, BackColor = WorkspaceStyle.Ink,
        ForeColor = WorkspaceStyle.Canvas, Font = new Font("Segoe UI", 14, FontStyle.Bold) }; // i18n: font name
    readonly Button attach = new WorkspaceButton { Name = "AddAttachment", Text = "+", AccessibleName = L.T("chat_add_attachments"),
        Dock = DockStyle.Left, AutoSize = false, Capsule = true, BackColor = WorkspaceStyle.Sidebar, ForeColor = WorkspaceStyle.Ink };
    readonly Button model = new WorkspaceButton { Name = "ChatModel", Dock = DockStyle.Left, AutoSize = false,
        BackColor = WorkspaceStyle.Canvas, ForeColor = WorkspaceStyle.Muted };
    readonly Label modelName = new() { Name = "ModelLabel", Dock = DockStyle.Fill, AutoEllipsis = true,
        TextAlign = ContentAlignment.MiddleLeft, UseMnemonic = false, Font = WorkspaceStyle.SecondaryFont, ForeColor = WorkspaceStyle.Muted };
    readonly ChatInput input =
        new() { Dock = DockStyle.Fill, BorderStyle = BorderStyle.None, Multiline = true, AcceptsReturn = true, BackColor = WorkspaceStyle.Canvas };
    readonly System.Windows.Forms.Timer timer = new() { Interval = 120 };
    readonly ConcurrentQueue<(ulong, Effect)> effects = new();
    readonly Core core;
    readonly List<(Button Button, bool NeedsText)> composerButtons = new();
    // The predicted next prompt the placeholder shows; Tab in an empty composer accepts it (ADR 0010).
    string composerSuggestion = "";
    bool CanAcceptSuggestion => input.TextLength == 0 && composerSuggestion.Length > 0;
    void UpdateComposerButtons()
    {
        foreach (var (button, needsText) in composerButtons)
            button.Enabled = button == sendDraft ? input.CanSend : needsText ? input.CanSubmitPayload : input.TextLength == 0;
    }
    ViewModel? pending, current;
    bool opening, ready, appActive, focusNetworkList;
    string inputContext = "";
    static FlowLayoutPanel Bar() => new() { Dock = DockStyle.Top, AutoSize = true, WrapContents = true,
                                            Padding = new Padding(0, 2, 0, 2) };
    static void ClearBar(FlowLayoutPanel bar)
    {
        while (bar.Controls.Count > 0)
            bar.Controls[0].Dispose();
    }
    static Button Button(FlowLayoutPanel bar, string text, Action action)
    {
        // Some labels are an agent's own words, where '&' is a character and not an access key.
        var b = new Button { Text = text, AutoSize = true, Height = 29, TabStop = true, UseMnemonic = false };
        WorkspaceStyle.StyleButton(b);
        b.Tag = action;
        b.Click += (_, _) => ((Action)b.Tag!)();
        bar.Controls.Add(b);
        return b;
    }
    readonly bool deviceAuthAvailable;
    public Desktop(bool attachOnly) : this(attachOnly, null) { }
    internal Desktop(bool attachOnly, string? fixtureSocket)
    {
        deviceAuthAvailable = fixtureSocket == null;
        Text = !deviceAuthAvailable ? "Muster (isolated development)" : attachOnly ? "Muster (development)" : "Muster"; // i18n: titles the development guides name and DesktopInstance matches
        MinimumSize = new Size(740, 480);
        Size = new Size(1050, 700);
        BackColor = WorkspaceStyle.Canvas;
        title.ForeColor = WorkspaceStyle.Ink;
        status.ForeColor = WorkspaceStyle.Muted;
        status.Font = WorkspaceStyle.SecondaryFont;
        status.Visible = false;
        status.TextChanged += (_, _) => status.Visible = status.Text.Length > 0;
        output.BorderStyle = BorderStyle.None;
        output.BackColor = WorkspaceStyle.Canvas;
        var workspace = new Panel { Name = "Workspace", Dock = DockStyle.Fill };
        var detail = new Panel { Name = "WorkspaceDetail", Dock = DockStyle.Fill, Padding = new Padding(14, 8, 14, 10) };
        Button(fileActions, L.T("files_title"), () => Send(new() { OpenFiles = new() }));
        Button(fileActions, L.T("git_history"), () => Send(new() { OpenGit = new() }));
        header.Controls.AddRange([title, sessionContext, fileActions]);
        void SizeHeader()
        {
            bool stacked = sessionContext.Text.Length != 0 && header.Width < LogicalToDeviceUnits(600);
            sessionContext.Dock = stacked ? DockStyle.Bottom : DockStyle.Right;
            sessionContext.TextAlign = stacked ? ContentAlignment.MiddleLeft : ContentAlignment.MiddleRight;
            if (stacked) sessionContext.Height = sessionContext.Font.Height + LogicalToDeviceUnits(2);
            else sessionContext.Width = Math.Min(header.Width / 3, sessionContext.PreferredSize.Width + LogicalToDeviceUnits(12));
            header.Height = title.Font.Height + LogicalToDeviceUnits(12) + (stacked ? sessionContext.Height : 0);
        }
        header.Resize += (_, _) => SizeHeader();
        sessionContext.TextChanged += (_, _) => SizeHeader();
        title.DpiChangedAfterParent += (_, _) => SizeHeader();
        SizeHeader();
        var body = new Panel { Dock = DockStyle.Fill };
        invitePanel = new InvitePanel(Clipboard.SetText, () => Send(new() { ShowInvite = new() }));
        body.Controls.Add(remote);
        body.Controls.Add(browserPanel);
        body.Controls.Add(invitePanel);
        body.Controls.Add(related);
        body.Controls.Add(trace);
        body.Controls.Add(conversationTerminal);
        terminal.ClipboardError += message => status.Text = message;
        body.Controls.Add(terminal);
        body.Controls.Add(terminalDirectory);
        body.Controls.Add(preview);
        body.Controls.Add(appearanceChoices = new(workDisplay) { Dock = DockStyle.Fill, AutoSize = false });
        body.Controls.Add(output);
        body.Controls.Add(history);
        history.ActivateLink += destination =>
        {
            if (!history.Visible || readingScope == null || current?.Screen != Page.Chat) return;
            if (Uri.TryCreate(destination, UriKind.Absolute, out var uri) && uri.Scheme is "http" or "https" or "mailto")
            {
                if (MessageBox.Show(this, uri.AbsoluteUri, L.T("desktop_open_link"), MessageBoxButtons.OKCancel) != DialogResult.OK) return;
                try { Process.Start(new ProcessStartInfo(uri.AbsoluteUri) { UseShellExecute = true }); }
                catch (System.ComponentModel.Win32Exception ex) { MessageBox.Show(this, ex.Message, L.T("desktop_open_link")); }
            }
            else Send(new() { OpenFileLink = new() { Url = destination } });
        };
        history.ActivateImage += OpenImage;
        preview.Copy += CopySource;
        body.Controls.Add(chatWelcome);
        body.Controls.Add(list);
        chatWelcome.NewChat += () => Send(new() { DesktopChatOpen = new() { Chat = "" } });
        workspace.Controls.Add(detail);
        workspace.Controls.Add(settingsGroups);
        settingsGroups.Chosen += () => { if (current?.Screen == Page.Settings) Render(current); };
        workspace.Controls.Add(chatSidebar);
        workspace.Controls.Add(agentSidebar);
        workspace.Resize += (_, _) =>
        {
            int width = workspace.ClientSize.Width;
            agentSidebar.Width = chatSidebar.Width = Math.Min(width / 2, Math.Max(LogicalToDeviceUnits(240), width / 4));
        };
        body.Resize += (_, _) =>
        {
            int third = body.ClientSize.Width / 3;
            list.Width = Math.Min(LogicalToDeviceUnits(310), third);
        };
        body.Controls.Add(jump);
        jump.BringToFront();
        void PlaceJump() => jump.Location = new Point((body.ClientSize.Width - jump.Width) / 2,
            body.ClientSize.Height - jump.Height - LogicalToDeviceUnits(8));
        body.Resize += (_, _) => PlaceJump();
        jump.SizeChanged += (_, _) => PlaceJump();
        jump.Intent += Send;
        actions.Dock = DockStyle.Bottom;
        detail.Controls.Add(column);
        column.Resize += (_, _) => SizeColumn();
        column.Controls.Add(body);
        column.Controls.Add(lockedUse);
        column.Controls.Add(queue);
        composerTools.Height = sendDraft.Width = handoff.Button.Width = attach.Width = LogicalToDeviceUnits(32);
        modelName.Padding = new Padding(LogicalToDeviceUnits(8), 0, 0, 0);
        microphone = new ComposerVoice(input, Send, () => Submit());
        composerTools.Controls.AddRange(ComposerTools);
        composerTools.Resize += (_, _) => SizeModel();
        model.TextChanged += (_, _) => SizeModel();
        microphone.Button.SizeChanged += (_, _) => SizeModel();
        void SizeModel() => model.Width = Math.Min(Math.Max(0, composerTools.Width - microphone.Button.Width - LogicalToDeviceUnits(100)),
            TextRenderer.MeasureText(model.Text, model.Font).Width + LogicalToDeviceUnits(18));
        model.Click += (_, _) =>
        {
            if (current?.Chat is not { ModelEditable: true, Session: not null } chat) return;
            using var dialog = new ChatOptionsDialog(chat, Send);
            chatOptions = dialog;
            try { dialog.ShowDialog(this); }
            finally { chatOptions = null; }
        };
        attach.Click += (_, _) =>
        {
            var menu = new ContextMenuStrip();
            menu.Items.Add(L.T("chat_add_files"), null, (_, _) => ChooseFiles());
            menu.Items.Add(L.T("chat_paste_image"), null, (_, _) => PasteImage());
            menu.ShowBelow(attach);
        };
        microphone.Setup += () =>
        {
            using var dialog = new VoiceInputDialog(current?.VoiceInput, Send, gatewayAsr: current?.Chat?.Voice?.GatewayAsr == true);
            voiceSetup = dialog;
            try { dialog.ShowDialog(this); }
            finally { voiceSetup = null; }
        };
        microphone.Changed += UpdateComposerButtons;
        handoff.Intent += Send;
        translation.Intent += Send;
        translation.Adjust += () => AdjustTerm("", input.Text);
        sendDraft.Click += (_, _) => Submit();
        composerSurface.Controls.Add(input);
        composerSurface.Controls.Add(composerTools);
        column.Controls.Add(actions);
        column.Controls.Add(translation);
        column.Controls.Add(composerSurface);
        column.Controls.Add(microphone);
        column.Controls.Add(status);
        detail.Controls.Add(sessionTabs);
        detail.Controls.Add(requireLockedUseAuth);
        detail.Controls.Add(updateChoices = new(automaticUpdates, testUpdates));
        detail.Controls.Add(translationChoices = new(translationSettings));
        detail.Controls.Add(header);
        Controls.Add(workspace);
        toolbar.MinimumSize = new Size(0, LogicalToDeviceUnits(52));
        nav.Anchor = AnchorStyles.Left;
        nav.AutoSizeMode = AutoSizeMode.GrowAndShrink;
        utilities.WrapContents = false;
        utilities.AutoSizeMode = AutoSizeMode.GrowAndShrink;
        utilities.Anchor = AnchorStyles.Right;
        toolbar.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        toolbar.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        toolbar.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        toolbar.Controls.Add(nav, 0, 0);
        toolbar.Controls.Add(utilities, 1, 0);
        toolbar.Controls.Add(agentSidebar.SearchBar, 2, 0);
        void SizeSearch() => agentSidebar.SearchBar.Size = new Size(
            Math.Clamp(ClientSize.Width - LogicalToDeviceUnits(540), LogicalToDeviceUnits(150), LogicalToDeviceUnits(327)),
            LogicalToDeviceUnits(38));
        ClientSizeChanged += (_, _) => SizeSearch();
        SizeSearch();
        toolbar.BackColor = nav.BackColor = utilities.BackColor = WorkspaceStyle.Sidebar;
        Controls.Add(toolbar);
        core = new(v => Interlocked.Exchange(ref pending, v), (id, e) => effects.Enqueue((id, e)), attachOnly, fixtureSocket);
        remote.Intent += Send;
        browserPanel.Intent += Send;
        chatSidebar.Intent += Send;
        agentSidebar.Intent += Send;
        agentSidebar.ConfirmEndProcess += key => ConfirmEndProcess(key, fromChat: false);
        queue.Intent += Send;
        lockedUse.Intent += Send;
        workDisplay.Intent += Send;
        workDisplay.EditGroup += EditMergeGroup;
        translationSettings.Intent += Send;
        requireLockedUseAuth.Click += (_, _) => Send(new() { SetRequireLockedUseAuth = !requireLockedUseAuth.Checked });
        automaticUpdates.Click += (_, _) => core.Send(DesktopUpdates.Choose(!automaticUpdates.Checked));
        testUpdates.Toggled += on => core.Send(DesktopUpdates.Action(on
            ? DesktopUpdateAction.Types.Action.TestOn : DesktopUpdateAction.Types.Action.TestOff));
        terminal.Intent += core.Send;
        history.Toggle += toggle => transcript.Toggle(toggle, core.Send, () => { if (current != null) Render(current); }, clicked: true);
        terminalDirectory.Intent += Send;
        terminalDirectory.Sharing += () =>
        {
            settingsGroups.Choose(SettingsGroup.Sharing);
            Go(Page.Settings);
        };
        conversationTerminal.Intent += core.Send;
        sessionTabs.Chosen += SelectTab;
        related.Open += Send;
        conversationTerminal.ReturnToChat += () => SelectTab(SessionTab.Conversation);
        nav.Controls.Add(switcher);
        back = Button(nav, L.T("common_back"), GoBack);
        back.Visible = false;
        void Network()
        {
            settingsGroups.Choose(SettingsGroup.Members);
            if (current?.Screen == Page.Settings)
                FocusNetworkList();
            else
            {
                focusNetworkList = true;
                Go(Page.Settings);
            }
        }
        Button Segment(string text, Action action)
        {
            var button = new WorkspaceButton { Text = text, BackColor = WorkspaceStyle.Track,
                AutoSize = false, Size = LogicalToDeviceUnits(new Size(78, 34)) };
            button.Click += (_, _) => action();
            switcher.Controls.Add(button);
            return button;
        }
        agentsTab = Segment(L.T("common_agents"), () => Send(new() { OpenAgents = new() {
            DeviceId = current?.Terminals?.DeviceId is { Length: > 0 } id ? id : "*" } }));
        terminalsTab = Segment(L.T("common_terminals"), () => Send(new() { OpenTerminals = new() {
            DeviceId = current?.Agents?.DeviceId is { Length: > 0 } id ? id : "*" } }));
        remoteTab = Segment(L.T("common_remote"), () => Send(new() { OpenRemote = new() }));
        multicaTab = Segment(PageTitle(Page.Multica), () => Go(Page.Multica));
        multicaTab.Visible = false;
        var tools = new Button { Text = L.T("desktop_tools") + " ▾", AccessibleName = L.T("desktop_tools"), AutoSize = true };
        WorkspaceStyle.StyleButton(tools);
        utilities.Controls.Add(tools);
        tools.Click += (_, _) =>
        {
            var menu = new ContextMenuStrip();
            menu.Items.Add(new ToolStripMenuItem(L.T("common_settings"), null, (_, _) => Go(Page.Settings))
                { ShortcutKeyDisplayString = "Ctrl+," }); // i18n: key names
            menu.Items.Add(L.T("common_refresh"), null, (_, _) => Send(new() { Refresh = new() }));
            menu.Items.Add(new ToolStripSeparator());
            menu.Items.Add(L.T("common_network"), null, (_, _) => Network());
            menu.Items.Add(L.T("common_browser"), null, (_, _) => Send(new() { OpenBrowser = new() {
                Device = current?.SelectedDeviceHasServices == true ? current.SelectedDevice : "" } }));
            if (deviceAuthAvailable)
                menu.Items.Add(L.T("presence_key"), null, (_, _) => ShowPresenceReport(() => Presence.ReadReport(core.Socket)));
            menu.Items.Add(LanguageMenu());
            menu.ShowBelow(tools);
        };
        tips.SetToolTip(attach, attach.AccessibleName);
        tips.SetToolTip(model, L.T("chat_model_and_effort"));
        tips.SetToolTip(sendDraft, L.T("chat_send"));
        Disposed += (_, _) => { sendDraft.Font.Dispose(); handoff.Dispose(); speech.Dispose(); };
        tips.SetToolTip(back, L.F("desktop_shortcut_tooltip", L.T("common_back"), "Alt+Left")); // i18n: key names
        Disposed += (_, _) => tips.Dispose();
        foreach (Button button in utilities.Controls.OfType<Button>().Concat(fileActions.Controls.OfType<Button>()).Append(back))
        {
            button.FlatAppearance.BorderSize = 0;
            button.BackColor = button.Parent!.BackColor;
            button.Font = WorkspaceStyle.SecondaryFont;
            button.Anchor = AnchorStyles.Left;
        }
        input.ReturnPressed += () => Submit();
        input.PagePressed += up => { if (history.Visible) TranscriptViewport.Page(history, up); };
        input.AllowDrop = true;
        input.DragEnter += (_, e) =>
        {
            if (input.CanImport && e.Data != null && ChatInput.CanImportData(e.Data))
                e.Effect = e.AllowedEffect & DragDropEffects.Copy;
        };
        input.DragDrop += (_, e) =>
        {
            if (input.CanImport && e.Data != null)
                Import(() => input.ImportData(e.Data));
        };
        input.PreviewKeyDown += (_, e) =>
        {
            if (e.KeyData == Keys.Tab && CanAcceptSuggestion)
                e.IsInputKey = true;
        };
        input.KeyDown += (_, e) =>
        {
            if (e.KeyData == Keys.Tab && CanAcceptSuggestion)
            {
                e.SuppressKeyPress = true;
                e.Handled = true;
                input.Text = composerSuggestion;
                input.SelectionStart = input.TextLength;
                return;
            }
            if (input.CanImport && e.KeyData == (Keys.Control | Keys.V))
                Import(() => {
                    if (Clipboard.GetDataObject() is {} data && ChatInput.CanImportData(data))
                    {
                        e.SuppressKeyPress = true;
                        input.ImportData(data);
                    }
                });
        };
        input.TextChanged += (_, _) => { UpdateComposerButtons(); translation.Drafting(!string.IsNullOrWhiteSpace(input.Text)); };
        list.MouseClick += (_, e) =>
        {
            int index = list.IndexFromPoint(e.Location);
            if (e.Button == MouseButtons.Left && index >= 0 && list.Items[index] is Row row && row.Action.SelectDevice != null)
                Send(row.Action);
        };
        list.DoubleClick += (_, _) =>
        {
            if (list.SelectedItem is Row row && row.Action.SelectDevice == null)
                OpenRow();
        };
        list.KeyDown += (_, e) =>
        {
            if (e.KeyCode == Keys.Enter)
            {
                OpenRow();
                e.Handled = true;
            }
        };
        timer.Tick += (_, _) =>
        {
            if (!ready)
                return;
            if (Interlocked.Exchange(ref pending, null) is {} v)
                Render(v);
            // A running turn's clock ticks between view models (ADR 0010),
            // never under a reader's selection, which a render would drop.
            else if (current is { Screen: Page.Chat } && (history.Visible ? history.NothingSelected : output.SelectionLength == 0)
                && transcript.ClockTicked())
                Render(current);
            jump.UpdateAvailability();
            AskForView(core.Send);
            while (effects.TryDequeue(out var item))
                EffectReceived(item.Item1, item.Item2);
        };
        Shown += async (_, _) => await Connect();
        FormClosing += (_, e) =>
        {
            if (opening)
            {
                e.Cancel = true;
                return;
            }
            timer.Stop();
            // While the core still takes answers: neither a recording nor a waiting playback outlives the window.
            microphone.Cancel();
            speech.Dispose();
            core.Dispose();
        };
    }
    public void InstallPowerMenu()
    {
        var menu = new PowerMenu(PowerMenu.PreferenceKey) { Dock = DockStyle.None, GripStyle = ToolStripGripStyle.Hidden,
            BackColor = WorkspaceStyle.Sidebar, Margin = new Padding(2), Anchor = AnchorStyles.Left };
        MainMenuStrip = menu;
        utilities.Controls.Add(menu);
        utilities.Controls.SetChildIndex(menu, 0);
    }

    // System, English or 简体中文 (ADR 0018). Rust text switches at once; this
    // window's own text came from the catalog as its controls were made and
    // switches when Muster reopens.
    ToolStripMenuItem LanguageMenu()
    {
        var menu = new ToolStripMenuItem(L.T("language_menu"));
        foreach (var (choice, label) in new[] {
                     (Language.System, L.T("language_system")),
                     (Language.English, "English"), // i18n: each language is named in itself
                     (Language.Chinese, "简体中文") }) // i18n: each language is named in itself
        {
            var item = new ToolStripMenuItem(label) { Checked = choice == Language.Current };
            item.Click += (_, _) => ChooseLanguage(choice);
            menu.DropDownItems.Add(item);
        }
        return menu;
    }

    void ChooseLanguage(string choice)
    {
        if (choice == Language.Current) return;
        string? failure = null;
        try { Language.Save(PowerMenu.PreferenceKey, choice); }
        catch (Exception ex) when (ex is IOException or System.Security.SecurityException or UnauthorizedAccessException)
        {
            failure = ex.Message;
        }
        Language.Choose(choice);
        core.SetLocale(Language.CoreLocale(choice));
        // Said in the chosen language, which the window shows after it reopens.
        var culture = Language.Culture(choice);
        MessageBox.Show(this, failure == null ? L.T("language_reopen", culture)
            : string.Format(culture, L.T("language_not_saved", culture), failure), L.T("language_menu", culture));
    }

    void GoBack()
    {
        if (current is { CanGoBack: true } view)
            Send(new() { Navigate = new() { Back = true, BackCount = 1, ExpectedPath = { view.NavigationPath } } });
    }

    protected override bool ProcessCmdKey(ref Message message, Keys keyData)
    {
        if (ready && current != null && Control.FromChildHandle(message.HWnd) is not TerminalGrid)
        {
            if (keyData == (Keys.Control | Keys.Oemcomma))
            {
                Go(Page.Settings);
                return true;
            }
            if (keyData == (Keys.Alt | Keys.Left) && current.CanGoBack)
            {
                GoBack();
                return true;
            }
            if (keyData == (Keys.Control | Keys.F) && preview.Find()) return true;
        }
        return base.ProcessCmdKey(ref message, keyData);
    }

    protected override void WndProc(ref Message message)
    {
        const int WM_ACTIVATEAPP = 0x001C;
        if (message.Msg == WM_ACTIVATEAPP)
        {
            appActive = message.WParam != IntPtr.Zero;
            if (ready) core.Lifecycle(appActive ? 0u : 1u);
        }
        base.WndProc(ref message);
    }

    async Task Connect(bool start = false)
    {
        if (opening)
            return;
        opening = true;
        toolbar.Enabled = false;
        ClearBar(actions);
        title.Text = L.T("desktop_connecting");
        try
        {
            if (!start && await Task.Run(core.NeedsStart))
            {
                title.Text = L.T("desktop_service_stopped");
                output.Text = L.T("desktop_start_musterd_hint");
                Button(actions, L.T("desktop_start_musterd"), async () => await Connect(true));
                return;
            }
            await Task.Run(core.Open);
            ready = true;
            toolbar.Enabled = true;
            timer.Start();
            core.Lifecycle(appActive ? 0u : 1u);
            Send(new() { Refresh = new() });
            // The stored choice starts or stops Rust's hourly schedule (ADR 0021).
            core.Send(DesktopUpdates.Stored());
        }
        catch (Exception e)
        {
            title.Text = L.T("desktop_connect_failed");
            output.Text = e.Message + "\r\n\r\n" +
                          Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                                       "Muster", "musterd.log");
            Button(actions, L.T("common_retry"), async () => await Connect());
        }
        finally
        {
            opening = false;
        }
    }
    void SelectTab(SessionTab tab)
    {
        if (current?.Chat?.Session == null || tabScope == null || selectedTab == tab) return;
        if (tab == SessionTab.Terminal && current.Chat.Terminal?.Available != true) return;
        var previous = selectedTab;
        selectedTab = tab;
        if (tab == SessionTab.Terminal || previous == SessionTab.Terminal)
            Send(new() { SessionTerminalAction = new() { Action = tab == SessionTab.Terminal
                ? SessionTerminalAction.Types.Action.Start : SessionTerminalAction.Types.Action.Detach } });
        Render(current);
    }
    void FocusNetworkList()
    {
        if (!list.Visible || list.Items.Count == 0) return;
        if (list.SelectedIndex < 0) list.SelectedIndex = 0;
        list.Focus();
    }
    void OpenRow()
    {
        if (list.SelectedItem is Row r)
            Send(r.Action);
    }
    bool presenceReportOpen;
    async void ShowPresenceReport(Func<Task<string>> query)
    {
        if (presenceReportOpen) return;
        presenceReportOpen = true;
        try
        {
            var report = await query();
            if (!IsDisposed) MessageBox.Show(this, report, L.T("presence_key_title"));
        }
        catch (Exception ex)
        {
            if (!IsDisposed) MessageBox.Show(this, ex.Message, L.T("presence_key_failed"));
        }
        finally { presenceReportOpen = false; }
    }

    void ConfirmEndSideChat(ChatView chat)
    {
        var request = input.WithDraft(new() { SideChatAction = new() { End = true } });
        var key = request.ComposerAction?.Draft?.Key;
        if (string.IsNullOrEmpty(key) || key != chat.Draft?.Key) return;
        var answer = MessageBox.Show(this, L.T("chat_end_side_chat_confirm"),
            L.T("chat_end_side_chat"), MessageBoxButtons.OKCancel, MessageBoxIcon.Question, MessageBoxDefaultButton.Button2);
        if (answer == DialogResult.OK && current?.Screen == Page.Chat &&
            current.Chat is { CanEndSideChat: true } active && active.DeviceId == chat.DeviceId &&
            active.Session?.Id == chat.Session?.Id && active.Draft?.Key == key)
            core.Send(request);
    }

    // End process (ADR 0008) for the row key captured when the row menu or chat action was built. Cancel is the
    // default, and the key is confirmed only while the same surface still offers it, before and after the
    // question (ADR 0019); Rust checks it again when the intent arrives.
    bool ConfirmEndProcess(string key, bool fromChat)
    {
        bool Offered() => key.Length > 0 && current is {} v && (fromChat
            ? v.Screen == Page.Chat && v.Chat?.EndProcessKey == key
            : v.Agents?.Sections.Any(s => s.Rows.Any(r => r.Key == key && r.CanEndProcess)) == true);
        if (!Offered()) return false;
        string question = string.Join(Environment.NewLine + Environment.NewLine,
            L.T("agent_end_process_confirm_title"), L.T("agent_end_process_confirm_body"));
        var answer = MessageBox.Show(this, question, L.T("agent_end_process"),
            MessageBoxButtons.OKCancel, MessageBoxIcon.Question, MessageBoxDefaultButton.Button2);
        return answer == DialogResult.OK && Offered();
    }

    void Go(Page page) => Send(new() { Navigate = new() { Screen = page } });
    void CopySource(string text, bool diff)
    {
        string caption = diff ? L.T("chat_copy_diff") : L.T("chat_copy_code");
        if (text.Contains('\0'))
        {
            MessageBox.Show(this, L.T("chat_copy_null_character"), caption);
            return;
        }
        try { Clipboard.SetText(text); status.Text = diff ? L.T("chat_diff_copied") : L.T("chat_code_copied"); }
        catch (System.Runtime.InteropServices.ExternalException ex)
        {
            MessageBox.Show(this, ex.Message, caption, MessageBoxButtons.OK, MessageBoxIcon.Information);
        }
    }

    void Send(Intent intent) => core.Send(input.WithDraft(intent));

    // An open group asks for its steps once it is in view, and a message for its translation (ADR 0010).
    internal void AskForView(Action<Intent> send)
    {
        if (!history.Visible) return;
        foreach (string block in transcript.StepsToLoad(history.BlocksInView()))
            send(new() { AgentLoadWork = new() { Block = block } });
        foreach (var ask in transcript.TranslationsToAsk(history.BlocksInView())) send(ask);
    }

    void Import(Action import)
    {
        try { import(); }
        catch (Exception ex) { MessageBox.Show(this, ex.Message, L.T("chat_attachment_title")); }
        if (current != null) Render(current);
    }

    void ChooseFiles()
    {
        string? origin = input.DraftKey;
        using var picker = new OpenFileDialog { Title = L.T("chat_add_attachments"), Multiselect = true };
        if (picker.ShowDialog(this) == DialogResult.OK && input.CanImport && input.DraftKey == origin)
            Import(() => { foreach (string path in picker.FileNames) input.AddFile(path); });
    }

    void ShowPreview(Muster.V1.AgentAttachment attachment)
    {
        using var dialog = new Form { Text = attachment.Name, ClientSize = LogicalToDeviceUnits(new Size(800, 600)),
            StartPosition = FormStartPosition.CenterParent, MinimizeBox = false, ShowInTaskbar = false, KeyPreview = true };
        dialog.KeyDown += (_, e) => { if (e.KeyData == Keys.Escape) dialog.Close(); };
        var image = new ImageView { Dock = DockStyle.Fill };
        dialog.Controls.Add(image);
        _ = image.Display(attachment.Data);
        dialog.ShowDialog(this);
    }

    // The original replaces the conversation until Back; Rust fetches it and falls back to the thumbnail.
    void OpenImage(TranscriptPicture picture)
    {
        if (!history.Visible || readingScope == null || current?.Screen != Page.Chat || picture.Source == null) return;
        Send(new() { OpenFile = new() { Image = picture.Source, Preview = picture.Bytes } });
    }

    // Adds a glossary term picked from a reply (its message id) or from the
    // draft (no id), unless the conversation changed while the dialog was open.
    void AdjustTerm(string message, string text)
    {
        if (current?.Chat is not { Session: { Id.Length: > 0 } } chat || string.IsNullOrWhiteSpace(text)) return;
        var (device, session) = (chat.DeviceId, chat.Session.Id);
        using var dialog = new GlossaryDialog(text, message.Length > 0);
        if (dialog.ShowDialog(this) != DialogResult.OK || current?.Chat is not { Session: not null } now ||
            (now.DeviceId, now.Session.Id) != (device, session)) return;
        Send(new() { TranslationAction = dialog.Term(device, session, message) });
    }

    void EditLlmApi()
    {
        // The form starts from the stored settings. Entering Settings again drops the error of an
        // earlier refused save, which is not about them, and reads the newest ones.
        Go(Page.Settings);
        using var dialog = new LlmApiDialog(current?.Gateway, current?.AxAgent?.Supported == true, Send);
        llmApi = dialog;
        try { dialog.ShowDialog(this); }
        finally { llmApi = null; }
    }

    void EditMergeGroup(WorkDisplay.Types.Group group)
    {
        using var dialog = new MergeGroupDialog(group, current?.GroupPreview, Send);
        mergeGroup = dialog;
        try { dialog.ShowDialog(this); }
        finally { mergeGroup = null; }
    }

    // The composer's microphone opens the same dialog until voice input is ready.
    void EditVoiceInput()
    {
        using var dialog = new VoiceInputDialog(current?.VoiceInput, Send, closesWhenReady: false);
        voiceSetup = dialog;
        try { dialog.ShowDialog(this); }
        finally { voiceSetup = null; }
    }

    // Rust holds the open report (ADR 0022); closing the dialog drops it.
    void ReportProblem()
    {
        using var dialog = new ReportDialog(null, Send);
        report = dialog;
        Send(new() { Report = new() { Kind = ReportAction.Types.Kind.Open } });
        try { dialog.ShowDialog(this); }
        finally
        {
            report = null;
            Send(new() { Report = new() { Kind = ReportAction.Types.Kind.Close } });
        }
    }

    void PasteImage()
    {
        Import(() =>
        {
            using var image = Clipboard.GetImage() ?? throw new InvalidOperationException(L.T("chat_clipboard_no_image"));
            input.AddImage(image);
        });
    }

    void Submit(string releaseToken = "")
    {
        if (releaseToken.Length == 0 && microphone.SendWhenHeard()) return;
        if (input.Submission(releaseToken) is {} intent)
            Send(intent);
    }
    async void EffectReceived(ulong id, Effect e)
    {
        var result = new EffectResult();
        if (e.Notify != null)
        {
            status.Text = e.Notify.Title + "  " + e.Notify.Body;
            result.Ok = true;
        }
        else if (e.ScanQr != null)
        {
            using var dialog = new PasteInviteDialog();
            result.Ok = dialog.ShowDialog(this) == DialogResult.OK;
            if (result.Ok) result.Text = dialog.Invitation;
        }
        else if (deviceAuthAvailable && e.Authenticate != null)
        {
            try
            {
                result.Data = ByteString.CopyFrom(await PresencePrompt.RequestAsync(this,
                    e.Authenticate.Reason, e.Authenticate.Message.ToByteArray()));
                result.Ok = true;
            }
            catch (Exception ex) { result.Error = ex.Message; }
        }
        else if (deviceAuthAvailable && e.LocalAuth != null && OperatingSystem.IsWindowsVersionAtLeast(10, 0, 22000))
        {
            try
            {
                var consent = await global::Windows.Security.Credentials.UI.UserConsentVerifierInterop
                                  .RequestVerificationForWindowAsync(Handle, e.LocalAuth.Reason);
                result.Ok = consent == global::Windows.Security.Credentials.UI.UserConsentVerificationResult.Verified;
                if (!result.Ok)
                    result.Error = consent.ToString();
            }
            catch (Exception ex)
            {
                result.Error = ex.Message;
            }
        }
        else if (e.OpenUrl != null && Uri.TryCreate(e.OpenUrl.Url, UriKind.Absolute, out var url) &&
                 (url.Scheme == "https" || url.Scheme == "http"))
        {
            if (MessageBox.Show(this, url.ToString(), L.T("desktop_open_link"), MessageBoxButtons.OKCancel) == DialogResult.OK)
            {
                try
                {
                    Process.Start(new ProcessStartInfo(url.ToString()) { UseShellExecute = true });
                    result.Ok = true;
                }
                catch (Exception ex)
                {
                    result.Error = ex.Message;
                }
            }
        }
        else if (e.PrepareDesktopUpdate != null)
        {
            // Rust holds the daemon's update lease: console work has drained and
            // nothing is in progress. Stop the daemon so its files can be replaced.
            if (!core.OwnsDaemon)
                result.Error = L.T("desktop_update_not_owner");
            else
            {
                try
                {
                    await Task.Run(() => DesktopUpdates.StopDaemon(Core.DaemonPath));
                    result.Ok = true;
                }
                catch (Exception ex) { result.Error = ex.Message; }
            }
        }
        else if (e.FinishDesktopUpdate != null)
        {
            result.Ok = true;
            if (!IsDisposed && !Disposing) core.Answer(id, result);
            // exit: the updater waits for this process before replacing files and
            // reopens Muster. Otherwise the install failed: bring the daemon back.
            if (e.FinishDesktopUpdate.Exit)
                BeginInvoke(new Action(Close));
            else if (core.OwnsDaemon)
            {
                try { DesktopUpdates.StartDaemon(Core.DaemonPath); }
                catch (Exception ex) { status.Text = L.F("desktop_update_restart_failed", ex.Message); }
            }
            return;
        }
        else if (e.EfCase == Effect.EfOneofCase.PlaySpeech)
        {
            // Answered when the sound starts or cannot; Rust says so itself (ADR 0010).
            speech.Play(e.PlaySpeech.ToByteArray(), ok => core.Answer(id, new() { Ok = ok }));
            return;
        }
        else
            result.Error = L.F("desktop_effect_unavailable", e.EfCase);
        if (!IsDisposed && !Disposing) core.Answer(id, result);
    }
    static string Reported(string? value) => string.IsNullOrWhiteSpace(value) ? L.T("common_not_reported") : value;
    static string OnOff(bool on) => on ? L.T("common_on") : L.T("common_off");
    // The title a screen shows when it names no other, and its reader's accessible name.
    static string PageTitle(Page page) => page switch
    {
        Page.Onboarding => L.T("page_onboarding"),
        Page.Home => L.T("page_home"),
        Page.Invite => L.T("page_invite"),
        Page.Join => L.T("page_join"),
        Page.Device => L.T("common_device"),
        Page.Agents => L.T("common_agents"),
        Page.Chat => L.T("chat_title_fallback"),
        Page.Terminals => L.T("common_terminals"),
        Page.Terminal => L.T("common_terminal"),
        Page.Settings => L.T("common_settings"),
        Page.Files => L.T("files_title"),
        Page.File => L.T("page_file"),
        Page.Browser => L.T("common_browser"),
        Page.DesktopChats => L.T("common_chats"),
        Page.Remote => L.T("common_remote"),
        _ => page.ToString() // i18n: Git and Multica are product names
    };

    void SizeColumn()
    {
        // The Mac's standard conversation column is 760 points with 24-point gutters.
        bool chat = current?.Screen == Page.Chat && selectedTab == SessionTab.Conversation;
        int room = column.ClientSize.Width - LogicalToDeviceUnits(760);
        int Gutter(int share) => chat ? Math.Max(0, Math.Max(LogicalToDeviceUnits(24) - column.Left, share)) : 0;
        var padding = new Padding(Gutter(room / 2), chat ? LogicalToDeviceUnits(12) : 0, Gutter(room - room / 2), 0);
        if (column.Padding != padding) column.Padding = padding;
    }

    Control[] ComposerTools => [modelName, model, handoff.Button, attach, microphone.Button, sendDraft];

    // `chat` while its composer is on screen; `open` also while another tab of it is.
    void DisplayComposer(ChatView? chat, ChatView? open)
    {
        translation.Display(chat);
        handoff.Display(chat);
        microphone.Display(open, shown: chat != null);
        composerTools.Visible = chat != null;
        composerSurface.Height = LogicalToDeviceUnits(chat == null ? 52 : 136);
        if (chat == null) return;
        attach.Visible = input.CanImport;
        bool editable = chat.ModelEditable && chat.Session != null;
        string label = chat.CurrentModel.Length != 0 ? chat.CurrentModel :
            editable ? L.T("chat_model_and_effort") : chat.ProviderLabel;
        if (chat.CurrentEffort.Length > 0) label += "  ·  " + chat.CurrentEffort;
        // A model its runtime fixes is shown, with the runtime's reason, but not offered.
        string fixedNote = editable ? "" : chat.ChatOptions?.Note ?? "";
        if (tips.GetToolTip(modelName) != fixedNote) tips.SetToolTip(modelName, fixedNote);
        modelName.AccessibleDescription = fixedNote;
        model.Visible = editable;
        modelName.Visible = !editable;
        if (editable) model.Text = label + "  ▾";
        else modelName.Text = label;
        // Windows puts a tool that is first shown later in front, and the docking order follows it.
        int place = 0;
        foreach (var tool in ComposerTools) composerTools.Controls.SetChildIndex(tool, place++);
    }

    internal void Render(ViewModel v)
    {
        var previousScope = readingScope;
        current = v;
        var page = v.Screen;
        bool split = v.Workspace is Page.Agents or Page.DesktopChats &&
            (page == v.Workspace || page is Page.Chat or Page.Files or Page.File or Page.Git);
        switcher.Visible = split || page is Page.Agents or Page.DesktopChats or Page.Terminals or Page.Remote or Page.Multica;
        multicaTab.Visible = v.MulticaWorkspace?.Visible == true;
        back.Visible = v.CanGoBack && !(split && page == Page.Chat);
        settingsGroups.Visible = page == Page.Settings;
        settingsGroups.Display(v);
        var group = settingsGroups.Current;
        requireLockedUseAuth.Visible = page == Page.Settings && group == SettingsGroup.Device;
        requireLockedUseAuth.Checked = v.RequireLockedUseAuth;
        var update = v.DesktopUpdate;
        updateChoices.Visible = page == Page.Settings && group == SettingsGroup.Updates && update is { Supported: true };
        automaticUpdates.Checked = update?.Automatic == true;
        testUpdates.Display(update is { HasTestUpdates: true } ? update.TestUpdates : null, ready: update?.CanCheck == true);
        var appearance = page == Page.Settings && group == SettingsGroup.Appearance ? v.WorkDisplay : null;
        if (appearance != null) workDisplay.Display(appearance);
        appearanceChoices.Visible = appearance != null;
        translationChoices.Visible = page == Page.Settings && group == SettingsGroup.LlmApi && v.TranslationPreferences != null;
        if (v.TranslationPreferences != null) translationSettings.Display(v.TranslationPreferences);
        bool ShowGroup(SettingsGroup category) => page != Page.Settings || group == category;
        remote.Visible = page == Page.Remote;
        if (page == Page.Remote) remote.Display(v.RemoteWorkspace);
        var workspace = v.Workspace is Page.DesktopChats or Page.Home ? Page.Agents : v.Workspace;
        foreach (var (button, route) in new[] { (agentsTab, Page.Agents), (terminalsTab, Page.Terminals),
            (remoteTab, Page.Remote), (multicaTab, Page.Multica) })
        {
            bool selected = workspace == route;
            button.BackColor = selected ? (SystemInformation.HighContrast ? WorkspaceStyle.Selected : WorkspaceStyle.Canvas) : WorkspaceStyle.Track;
            button.ForeColor = selected && SystemInformation.HighContrast ? WorkspaceStyle.SelectedText : WorkspaceStyle.Ink;
            button.AccessibleDescription = selected ? L.T("desktop_current_workspace") : null;
        }
        header.Visible = page is not (Page.Agents or Page.DesktopChats);
        sessionContext.Text = page == Page.Chat && v.Chat?.Session is {} sessionInfo
            ? string.Join("  ·  ", new[] { AgentSidebar.ActivityLabel(sessionInfo.State),
                v.Chat.ProviderLabel, sessionInfo.DeviceName }.Where(s => s.Length > 0)) : "";
        sessionContext.Visible = sessionContext.Text.Length > 0;
        output.WordWrap = page is Page.Chat or Page.Settings;
        runHistory?.Display(page == Page.Chat ? v.Chat : null);
        chatOptions?.Display(page == Page.Chat ? v.Chat : null);
        voiceSetup?.Display(v.VoiceInput, v.Chat?.Voice?.Available == true, v.Chat?.Voice?.GatewayAsr == true);
        llmApi?.Display(v.Gateway);
        mergeGroup?.Display(v.GroupPreview);
        report?.Display(v.Report);
        title.Text = page switch
        {
            Page.Home or Page.Onboarding => v.Network?.Name is { Length: > 0 } n ? n : L.T("network_default_name"),
            Page.Chat when v.Chat?.Session is {} session => session.Title.Length > 0 ? session.Title : session.Id,
            _ => PageTitle(page)
        };
        status.Text = v.Toasts.LastOrDefault()?.Text ?? v.Join?.Message ?? "";
        var rows = new List<Row>();
        var lines = new List<string>();
        var images = new List<TranscriptPicture>();
        var blocks = new List<TranscriptBlock>();
        var links = new List<TranscriptLink>();
        var speakers = new HashSet<int>();
        var styles = new List<TranscriptStyle>();
        var toggles = new List<TranscriptToggle>();
        void Row(string name, Intent intent) => rows.Add(new(name, intent));
        // A label from the catalog and a value, as the detail pages list them.
        void Field(string label, string value) => lines.Add(label + "    " + value);
        composerButtons.Clear();
        composerSuggestion = "";
        int actionIndex = 0;
        void AddAction(string label, Action invoke, bool enabled = true, string hint = "")
        {
            if (actionIndex < actions.Controls.Count && actions.Controls[actionIndex] is Button button)
            {
                if (button.Text != label)
                    button.Text = label;
                button.Tag = invoke;
            }
            else
                Button(actions, label, invoke);
            var added = actions.Controls[actionIndex];
            added.Enabled = enabled;
            if ((added.AccessibleDescription ?? "") != hint)
            {
                added.AccessibleDescription = hint;
                tips.SetToolTip(added, hint);
            }
            actionIndex++;
        }
        void ComposerButton(string label, bool needsText, Action invoke)
        {
            AddAction(label, invoke, needsText ? input.CanSubmitPayload : input.TextLength == 0);
            composerButtons.Add(((Button)actions.Controls[actionIndex - 1], needsText));
        }
        void Act(string label, Func<Intent> intent) => AddAction(label, () => Send(intent()));
        var inputKey = $"{page}/{v.SelectedDevice}/{v.Chat?.Draft?.Key}/{v.Terminal?.Session}";
        input.ShowDraft(page == Page.Chat ? v.Chat : null);
        if (inputContext != inputKey)
        {
            inputContext = inputKey;
            if (page != Page.Chat) input.Clear();
        }
        (string Device, string Session)? chatKey = page == Page.Chat && v.Chat?.Session is {} openChatSession
            ? (v.Chat.DeviceId, openChatSession.Id) : null;
        // A file, picture or commit opened from the conversation returns to the same place in it.
        bool aside = page is Page.File or Page.Files or Page.Git;
        if (!aside) transcript.Display(page == Page.Chat ? v.Chat : null);
        if (tabScope != chatKey)
        {
            tabScope = chatKey;
            selectedTab = SessionTab.Conversation;
        }
        var conversation = page == Page.Chat && selectedTab == SessionTab.Conversation ? v.Chat : null;
        SizeColumn();
        DisplayComposer(conversation, page == Page.Chat ? v.Chat : null);
        output.AccessibleName = conversation != null ? L.T("chat_conversation_history") : L.F("desktop_page_details", PageTitle(page));
        queue.Display(conversation);
        lockedUse.Display(conversation);
        bool inRelated = selectedTab is SessionTab.Subagents or SessionTab.Sessions;
        bool inTrace = selectedTab == SessionTab.Trace;
        bool inWorkspaceTerminal = selectedTab == SessionTab.Terminal;
        fileActions.Visible = conversation?.CanBrowseFiles == true;
        sessionTabs.Visible = chatKey != null;
        if (chatKey != null) sessionTabs.Display(v.Chat!, selectedTab);
        composerSurface.Visible = page is Page.Onboarding or Page.Home || conversation is { ComposerDisabledReason.Length: 0 };
        string placeholder = conversation?.ComposerPlaceholder ?? "";
        switch (page)
        {
        case Page.Remote:
            title.Text = L.T("common_remote");
            break;
        case Page.Device:
        {
            var selected = v.Network?.Members.FirstOrDefault(member => member.DeviceId == v.SelectedDevice);
            if (selected == null)
            {
                lines.Add(L.T("device_not_found"));
                break;
            }
            title.Text = selected.Name;
            Field(L.T("device_field_name"), Reported(selected.Name));
            Field(L.T("device_field_kind"), Reported(selected.Kind));
            Field(L.T("device_field_role"), Reported(AccessDialog.RoleLabel(selected.Role)));
            Field(L.T("device_field_virtual_ip"), Reported(selected.Vip));
            Field(L.T("device_field_fingerprint"), Reported(selected.Fingerprint));
            if (selected.Link.Length > 0) Field(L.T("device_field_link"), selected.Link);
            if (selected.ConnectionStatus.Length > 0) Field(L.T("device_field_connection"), selected.ConnectionStatus);
            Field(L.T("device_field_version"), Reported(selected.Version));
            Field(L.T("device_field_commit"), Reported(selected.Commit));
            if (v.SelectedDeviceHasServices)
            {
                Act(L.T("device_open_chrome"), () => new() { OpenBrowser = new() { Device = selected.DeviceId } });
                Act(L.T("device_open_agents"), () => new() { OpenAgents = new() { DeviceId = selected.DeviceId } });
                Act(L.T("device_open_terminals"), () => new() { OpenTerminals = new() { DeviceId = selected.DeviceId } });
            }
            if (v.DeviceActions is {} deviceActions)
            {
                if (deviceActions.CanViewDesktop || deviceActions.DesktopSessionOpen)
                    Act(L.T("device_open_remote"), () => new() { OpenRemote = new() { DeviceId = selected.DeviceId } });
                if (deviceActions.ShowAccess && v.DeviceAccess is {} access)
                {
                    lines.Add(L.T("device_access_heading"));
                    foreach (var section in access.Sections)
                        lines.Add($"{section.Title}    {section.Summary}");
                    if (deviceActions.CanEditAccess)
                        AddAction(L.T("device_edit_access"), () =>
                        {
                            using var dialog = new AccessDialog(L.T("device_save_access"), selected.Name + "\r\n" + selected.Fingerprint, access, selected.Role);
                            if (dialog.ShowDialog(this) != DialogResult.OK || current?.Screen != Page.Device ||
                                current.SelectedDevice != selected.DeviceId || current.DeviceActions?.CanEditAccess != true) return;
                            var latest = current.Network?.Members.FirstOrDefault(m => m.DeviceId == selected.DeviceId);
                            if (latest?.Role != selected.Role || !latest.Scopes.SequenceEqual(selected.Scopes) || !access.Equals(current.DeviceAccess))
                            {
                                MessageBox.Show(this, L.T("device_permissions_changed"), L.T("settings_group_members"));
                                return;
                            }
                            Send(new() { SetScopes = new() { DeviceId = selected.DeviceId, Role = dialog.ChangedRole,
                                Scopes = { dialog.Scopes }, ClearSavedPortRules = dialog.ClearSavedPortRules } });
                        });
                }
                if (deviceActions.HasPresenceEnrolled)
                {
                    lines.Add(deviceActions.PresenceEnrolled ? L.T("presence_enrolled") : L.T("presence_not_enrolled"));
                    Act(L.T("presence_enroll"), () => new() { SetMemberPresence = new() { DeviceId = selected.DeviceId } });
                    Act(L.T("presence_enroll_locked_control"), () => new() { SetMemberPresence = new() { DeviceId = selected.DeviceId, GrantLockedControl = true } });
                    if (deviceActions.PresenceEnrolled)
                        Act(L.T("presence_revoke"), () => new() { SetMemberPresence = new() { DeviceId = selected.DeviceId, Revoke = true } });
                }
                if (deviceActions.CanRename)
                    AddAction(L.T("device_rename"), () =>
                    {
                        var name = Microsoft.VisualBasic.Interaction.InputBox(L.T("device_name_prompt"), L.T("device_rename"), selected.Name);
                        if (name.Trim().Length > 0 && name != selected.Name)
                            Send(new() { RenameDevice = new() { DeviceId = selected.DeviceId, Name = name.Trim() } });
                    });
                if (deviceActions.CanRemove)
                    AddAction(L.T("device_remove"), () =>
                    {
                        if (MessageBox.Show(this, L.F("device_remove_confirm", selected.Name, selected.Fingerprint),
                                            L.T("device_remove"), MessageBoxButtons.YesNo, MessageBoxIcon.Warning,
                                            MessageBoxDefaultButton.Button2) == DialogResult.Yes)
                            Send(new() { RemoveDevice = new() { DeviceId = selected.DeviceId } });
                    });
            }
            break;
        }
        case Page.Invite:
            title.Text = L.T("invite_title");
            break;
        case Page.Join:
            title.Text = L.T("network_joining");
            lines.Add(v.Join?.Phase switch {
                "failed" => L.T("network_join_failed"), "waiting_approval" => L.T("network_waiting_approval"),
                "joined" => L.T("network_joined"), "connecting" => L.T("network_connecting"), _ => L.T("network_joining")
            });
            lines.Add(v.Join?.Message ?? "");
            if (v.Join?.Phase == "failed")
                Act(L.T("common_try_again"), () => new() { JoinNetwork = new() });
            break;
        case Page.Home:
        case Page.Onboarding:
        case Page.Settings:
            if (page == Page.Settings) title.Text = settingsGroups.SelectedItem?.ToString();
            if (ShowGroup(SettingsGroup.Device) && v.Self != null)
            {
                var platform = page == Page.Settings ? v.Self.Platform : $"{v.Self.Platform}    {v.Self.Version}";
                lines.Add($"{v.Self.Name}    {v.Self.Fingerprint}\r\n{platform}    {v.Self.KeyLabel}");
            }
            if (page == Page.Settings && group == SettingsGroup.Device)
            {
                if (deviceAuthAvailable)
                    AddAction(L.T("presence_register_candidate"), () => ShowPresenceReport(() => Presence.Register(this, core.Socket)));
                var assemblyVersion = typeof(Desktop).Assembly.GetName().Version;
                var desktopVersion = assemblyVersion is null ? null
                    : $"{assemblyVersion.ToString(3)} ({assemblyVersion.Revision})";
                Field(L.T("settings_desktop_version"), Reported(desktopVersion));
                Field(L.T("settings_node_version"), Reported(v.Self?.Version));
                Field(L.T("settings_node_commit"), Reported(v.Self?.Commit));
                lines.Add("\r\n" + L.T("report_settings_note"));
                if (v.VoiceInput?.Supported == true) AddAction(L.T("voice_title"), EditVoiceInput);
                AddAction(L.T("report_open"), ReportProblem);
            }
            if (page == Page.Settings && group == SettingsGroup.LlmApi)
            {
                lines.AddRange(LlmApiDialog.Describe(v.Gateway, v.AxAgent?.Supported == true));
                if (v.Gateway?.Supported == true) AddAction(L.T("llm_edit"), EditLlmApi);
            }
            if (page == Page.Settings && group == SettingsGroup.Updates)
            {
                if (update is not { Supported: true })
                    lines.Add(L.T("desktop_update_unavailable"));
                else
                {
                    Field(L.T("desktop_update_status"), DesktopUpdates.Describe(update.Status));
                    if (update.Version.Length > 0) Field(L.T("desktop_update_new_version"), update.Version);
                    if (update.Error.Length > 0) lines.Add(update.Error);
                    if (update.Automatic) lines.Add(DesktopUpdates.AutomaticFootnote);
                    if (update.CanCheck)
                        Act(L.T("desktop_update_check"), () => DesktopUpdates.Action(DesktopUpdateAction.Types.Action.Check));
                    if (update.CanDownload)
                        Act(L.T("desktop_update_download"), () => DesktopUpdates.Action(DesktopUpdateAction.Types.Action.Download));
                    if (update.CanInstall)
                        Act(L.T("desktop_update_install"), () => DesktopUpdates.Action(DesktopUpdateAction.Types.Action.Install));
                }
            }
            if (page == Page.Onboarding || page == Page.Settings && group == SettingsGroup.Network)
            {
                var self = v.Self;
                var state = self?.State;
                Field(L.T("settings_local_relay"), self == null ? L.T("common_not_reported") : self.Relay.Length == 0 ? L.T("settings_relay_none") : self.Relay);
                Field(L.T("settings_relay_registration"), Reported(state?.Relay));
                if (page == Page.Settings)
                {
                    Field(L.T("settings_assigned_vip"), Reported(state?.Vip));
                    Field(L.T("settings_local_vnet"), state?.VnetUp switch
                    {
                        true => L.T("settings_vnet_up"), false => L.T("settings_vnet_down"), null => L.T("common_not_reported")
                    });
                    if (state?.CanRetryVnet == true)
                        Act(L.T("settings_retry_vnet"), () => new() { DesktopSetupAction = new() { Action = DesktopSetupAction.Types.Action.RetryVnet } });
                }
                if (self != null)
                    AddAction(L.T("settings_change_relay"), () =>
                    {
                        using var editor = new RelayDialog(self.Relay);
                        if (editor.ShowDialog(this) == DialogResult.OK)
                            Send(new() { SetRelay = new() { Relay = editor.Endpoint } });
                    });
            }
            if (page == Page.Settings && group == SettingsGroup.Members && v.Network is { AccessMode.Length: > 0 } modeNetwork)
            {
                lines.Add(L.F("settings_access_mode", modeNetwork.AccessMode switch {
                    "basic" => L.T("settings_access_basic"), "advanced" => L.T("settings_access_advanced"), var mode => mode }));
                if (v.CanInvite)
                {
                    var next = modeNetwork.AccessMode == "basic" ? "advanced" : "basic";
                    Act(next == "basic" ? L.T("settings_use_basic_access") : L.T("settings_use_advanced_access"),
                        () => new() { SetNetworkAccessMode = new() { Mode = next } });
                }
            }
            if (ShowGroup(SettingsGroup.Members) && v.Network != null)
            {
                lines.Add(v.Network.VnetCidr);
                foreach (var m in v.Network.Members)
                {
                    var parts = new[] { m.Name, m.IsSelf ? L.T("device_this_device_inline") : "", AccessDialog.RoleLabel(m.Role), m.Vip, m.Link };
                    Row(string.Join(" · ", parts.Where(part => part.Length > 0)),
                        new() { SelectDevice = new() { DeviceId = m.DeviceId } });
                }
            }
            if (ShowGroup(SettingsGroup.Members) && v.Network?.HasNetwork != true)
            {
                placeholder = L.T("network_name_or_invite");
                Act(L.T("network_create"), () => new() { CreateNetwork = new() { Name = input.Text.Trim() } });
                Act(L.T("network_join_with_invite"), () => new() { JoinNetwork = new() { InviteText = input.Text.Trim(),
                                                                            DeviceName = v.Self?.Name ?? "",
                                                                            DeviceKind = v.Self?.Kind ?? "" } });
            }
            if (ShowGroup(SettingsGroup.Members) && v.CanInvite)
            {
                Act(L.T("invite_create"), () => new() { ShowInvite = new() });
                foreach (var p in v.Pending)
                {
                    AddAction(L.F("network_review_device", p.Name),
                              () =>
                              {
                                  using var dialog =
                                      new AccessDialog(L.T("network_approve_device"), p.Name + "\r\n" + p.Fingerprint, v.JoinAccess);
                                  if (dialog.ShowDialog(this) == DialogResult.OK)
                                      Send(new() { DecideJoin = new() { DeviceId = p.DeviceId, Approve = true,
                                                                        Scopes = { dialog.Scopes } } });
                              });
                    Act(L.F("network_decline_device", p.Name), () => new() { DecideJoin = new() { DeviceId = p.DeviceId } });
                }
            }
            if (ShowGroup(SettingsGroup.Members) && v.SelectedDevice.Length > 0 && v.SelectedDeviceHasServices)
            {
                Act(L.T("device_open_agents"), () => new() { OpenAgents = new() { DeviceId = v.SelectedDevice } });
                Act(L.T("device_open_terminals"), () => new() { OpenTerminals = new() { DeviceId = v.SelectedDevice } });
            }
            if (page == Page.Settings && group == SettingsGroup.Sharing && v.Policy is {} policy)
            {
                // The agents and desktop apps Rust offers, by scope and by bundle identifier.
                AgentControlChoice[] agentChoices = [.. v.ApplicationAccess?.Agents ?? []];
                if (v.Network is {} network && network.AccessMode.Length > 0)
                {
                    void EditService(string name, string wholeScope, string placeholder,
                                     Func<Muster.V1.ServiceGrants, Muster.V1.GrantSet?> read,
                                     Action<Muster.V1.ServiceGrants, Muster.V1.GrantSet?> write)
                    {
                        var original = read(policy.ServiceGrants ?? new());
                        bool agents = wholeScope == "agents";
                        string summary = agents ? L.T("sharing_member_permissions") : L.T("sharing_existing_policy");
                        if (original?.AllDevices == true) summary = L.T("sharing_all_paired_devices");
                        else if (original != null)
                        {
                            var assignments = original.Rules
                                .Where(rule => placeholder.Length > 0 || rule.Scope == wholeScope)
                                .Select(rule => (
                                    Selector: rule.Scope == wholeScope ? L.T("sharing_selector_all")
                                        : agentChoices.FirstOrDefault(choice => agents && choice.Scope == rule.Scope)?.Label ?? rule.Scope,
                                    Devices: network.Members.Where(member => rule.DeviceIds.Contains(member.DeviceId))
                                        .Select(member => member.Name).ToArray()))
                                .Where(rule => rule.Devices.Length > 0)
                                .Select(rule => rule.Selector + " → " + string.Join(", ", rule.Devices));
                            summary = string.Join("; ", assignments); // i18n: separator between rules
                            if (summary.Length == 0) summary = L.T("sharing_no_assigned_devices");
                        }
                        lines.Add(L.F("sharing_access_rules_summary", name, summary));
                        string rulesTitle = L.F("sharing_access_rules", name);
                        AddAction(rulesTitle, () =>
                        {
                            using var dialog = new ServiceGrantsDialog(rulesTitle, wholeScope, placeholder,
                                network.Members.Where(member => !member.IsSelf && (wholeScope != "desktop.mouse" || member.Kind is "desktop" or "phone")), original,
                                agents ? agentChoices : null);
                            if (dialog.ShowDialog(this) != DialogResult.OK || current?.Screen != Page.Settings ||
                                current.Policy is not {} latest) return;
                            if (!Equals(original, read(latest.ServiceGrants ?? new())))
                            {
                                MessageBox.Show(this, L.T("sharing_rules_changed"), name);
                                return;
                            }
                            var updated = latest.Clone();
                            updated.ServiceGrants ??= new();
                            write(updated.ServiceGrants, dialog.Grants);
                            Send(new() { SetPolicy = new() { Policy = updated } });
                        });
                    }
                    EditService(L.T("common_agents"), "agents", L.F("sharing_scopes_two", "agents", "agents:codex"), rules => rules.Agents,
                        (rules, value) => rules.Agents = value);
                    EditService(L.T("common_terminals"), "terminals", L.F("sharing_scopes_three", "terminals", "terminal.view", "terminal.control"),
                        rules => rules.Terminals, (rules, value) => rules.Terminals = value);
                    EditService(L.T("sharing_service_desktop"), "desktop.mouse", L.F("sharing_scopes_two", "desktop.view", "desktop.mouse"),
                        rules => rules.Desktop, (rules, value) => { rules.Desktop = value; rules.ManagesDesktop = true; });
                    EditService(L.T("common_network"), "net:*", network.AccessMode == "advanced" ? L.F("sharing_scopes_two", "net:*", "net:tcp/443") : "",
                        rules => rules.Network, (rules, value) => rules.Network = value);
                    lines.Add(L.F("sharing_network_offer", policy.HasOfferNetwork
                        ? OnOff(policy.OfferNetwork) : L.T("sharing_existing_port_policy")));
                    Intent NetworkOffer(bool enabled)
                    {
                        var updated = policy.Clone();
                        updated.OfferNetwork = enabled;
                        return new() { SetPolicy = new() { Policy = updated } };
                    }
                    if (!policy.HasOfferNetwork || !policy.OfferNetwork)
                        Act(L.T("sharing_enable_network"), () => NetworkOffer(true));
                    if (!policy.HasOfferNetwork || policy.OfferNetwork)
                        Act(L.T("sharing_disable_network"), () => NetworkOffer(false));
                }
                lines.Add(L.F("sharing_agent_access", OnOff(policy.OfferAgent)) +
                          "\r\n" + L.F("sharing_terminal_access", OnOff(policy.OfferTerminal)));
                if (v.Network?.AccessMode != "basic")
                {
                    Field(L.T("sharing_open_ports"), policy.OpenPorts.Count == 0 ? L.T("common_none") : string.Join(", ", policy.OpenPorts));
                    AddAction(L.T("sharing_edit_open_ports"), () =>
                    {
                        using var dialog = new OpenPortsDialog(policy.OpenPorts);
                        if (dialog.ShowDialog(this) != DialogResult.OK || current?.Screen != Page.Settings ||
                            current.Policy is not {} latest) return;
                        if (!policy.OpenPorts.SequenceEqual(latest.OpenPorts))
                        {
                            MessageBox.Show(this, L.T("sharing_open_ports_changed"), L.T("sharing_open_ports"));
                            return;
                        }
                        var updated = latest.Clone();
                        updated.OpenPorts.Clear();
                        updated.OpenPorts.Add(dialog.Rules);
                        Send(new() { SetPolicy = new() { Policy = updated } });
                    });
                }
                lines.Add(L.F("sharing_scheduler_tasks", OnOff(policy.OfferTasks)));
                lines.Add(L.F("sharing_locked_control", OnOff(policy.AllowLockedControl)));
                lines.Add(L.F("sharing_allowed_apps", policy.AxAllowlist.Count > 0 ? string.Join(", ", policy.AxAllowlist.Select(id =>
                    agentChoices.FirstOrDefault(choice => choice.BundleId == id)?.Label ?? id)) : L.T("common_none")));
                lines.Add(L.F("sharing_web_origin", policy.WebWindow?.Origin ?? L.T("common_off")));
                AddAction(L.T("sharing_edit_permissions"), () =>
                {
                    using var dialog = new SharingDialog(policy, v.Network?.AccessMode == "basic", agentChoices);
                    if (dialog.ShowDialog(this) != DialogResult.OK || current?.Screen != Page.Settings ||
                        current.Policy is not {} latest) return;
                    if (!policy.Equals(latest) || current.Network?.AccessMode != v.Network?.AccessMode)
                    {
                        MessageBox.Show(this, L.T("sharing_permissions_changed"), L.T("settings_group_sharing"));
                        return;
                    }
                    Send(new() { SetPolicy = new() { Policy = dialog.Apply(latest) } });
                });
            }
            break;
        case Page.DesktopChats:
            title.Text = L.T("common_chats");
            break;
        case Page.Chat:
            if (v.Chat is {} chatView)
            {
                if (inWorkspaceTerminal || inRelated) break;
                if (inTrace)
                {
                    if (chatView.HasEarlier)
                        Act(L.T("chat_earlier_messages"), () => new() { AgentLoadEarlier = new() });
                    break;
                }
                lines.Add(chatView.CodeError);
                if (chatKey != null && chatView.CodeRuns.Count > 0)
                    AddAction(L.T("run_recent_runs"), () =>
                    {
                        using var dialog = new RunHistoryDialog(chatView, Send);
                        runHistory = dialog;
                        try { dialog.ShowDialog(this); }
                        finally { runHistory = null; }
                    });
                if (chatView.Session is { ParentSessionId.Length: > 0 } child)
                    Act(L.T("chat_open_parent"), () => new() { OpenAgent = new() { Session = child.ParentSessionId, DeviceId = chatView.DeviceId } });
                transcript.AppendTo(lines, images, blocks, links, speakers, styles, compactMessages: true, toggles: toggles);
                if (transcript.HasCode)
                {
                    int copyIndex = actionIndex;
                    AddAction(L.T("chat_copy_code"), () =>
                    {
                        var menu = transcript.CopyCode(text => CopySource(text, diff: false));
                        if (menu == null) return;
                        var anchor = actions.Controls[copyIndex];
                        menu.ShowBelow(anchor);
                    });
                }
                if (images.Count > 0)
                {
                    int menuIndex = actionIndex;
                    AddAction(L.T("chat_open_image"), () => transcript.ImageMenu(OpenImage)?.ShowBelow(actions.Controls[menuIndex]));
                }
                if (transcript.HasReplyActions)
                {
                    int menuIndex = actionIndex;
                    AddAction(L.T("translation_reply_menu"), () => transcript.ReplyMenu(Send, AdjustTerm).ShowBelow(actions.Controls[menuIndex]));
                }
                if (transcript.HasDiffs)
                {
                    int menuIndex = actionIndex;
                    AddAction(L.T("chat_file_diffs_menu"), () =>
                    {
                        var menu = transcript.DiffMenu(text => CopySource(text, diff: true),
                            () => { if (current != null) Render(current); });
                        menu.ShowBelow(actions.Controls[menuIndex]);
                    });
                }
                if (transcript.HasStepsMenu)
                {
                    int menuIndex = actionIndex;
                    AddAction(L.T("chat_work_steps"), () =>
                    {
                        var menu = transcript.Menu(core.Send, () => { if (current != null) Render(current); });
                        var anchor = actions.Controls[menuIndex];
                        menu.ShowBelow(anchor);
                    });
                }
                var changedTurns = WorktreeNavigation.ChangedTurns(chatView.Timeline).ToArray();
                if (changedTurns.Length > 0)
                {
                    int menuIndex = actionIndex;
                    AddAction(L.T("chat_changed_files"), () =>
                    {
                        var menu = new ContextMenuStrip();
                        WorktreeNavigation.AddChanges(menu, changedTurns, Send);
                        var anchor = actions.Controls[menuIndex];
                        menu.ShowBelow(anchor);
                    });
                }
                lines.Add(chatView.LoadError);
                if (chatView.ResponseError != chatView.Queue?.Error) lines.Add(chatView.ResponseError);
                lines.Add(chatView.ComposerDisabledReason);
                bool busy = chatView.Sending || chatView.Completing || chatView.HandoffBusy;
                bool canSubmit = input.CanSubmit;
                if (!input.FitsAttachmentLimits)
                    lines.Add(L.T("chat_attachment_limits_changed"));
                foreach (var attachment in input.Attachments)
                {
                    lines.Add(L.F("chat_attachment_size", attachment.Name, attachment.Data.Length));
                    if (attachment.MediaType.StartsWith("image/", StringComparison.OrdinalIgnoreCase))
                        AddAction(L.F("chat_preview_attachment", attachment.Name), () => ShowPreview(attachment));
                    if (!busy)
                        AddAction(L.F("chat_remove_attachment", attachment.Name), () =>
                        {
                            input.RemoveAttachment(attachment);
                            if (current != null) Render(current);
                        });
                }
                composerButtons.Add((sendDraft, true));
                if (chatView.Unconfirmed is {} refusal)
                {
                    lines.Add(L.T("chat_delivery_unconfirmed"));
                    lines.Add(refusal.Message);
                    if (canSubmit)
                        ComposerButton(L.T("chat_retry_draft"), true, () => Submit(refusal.Token));
                    if (!busy)
                        Act(L.T("chat_dismiss_delivery_notice"), () => new() { ResolveAgentSend = new() { Token = refusal.Token, Dismiss = true } });
                }
                if (chatView.CanComplete && !busy)
                    ComposerButton(L.T("chat_read_suggestion"), false, () => Send(new() { ComposerComplete = new() }));
                // The placeholder already shows the suggestion; Tab or this button accepts it.
                if (chatView.ComposerSuggestion.Length > 0 && !busy)
                {
                    composerSuggestion = chatView.ComposerSuggestion;
                    ComposerButton(L.T("chat_use_suggestion"), false, () => input.Text = chatView.ComposerSuggestion);
                }
                if (chatView.CanComplete) lines.Add(chatView.CompletionError);
                foreach (var i in chatView.Interactions)
                {
                    // The exact command to approve must not look like one more reply.
                    if (i.Kind == "approval") styles.Add(new(lines.Count, 0, i.Prompt.ReplaceLineEndings("\n").Length, TextStyle.Code));
                    lines.Add(i.Prompt);
                    if (chatView.ResponseUnknown || chatView.RespondingInteraction.Length > 0)
                        continue;
                    bool wrapUp = chatView.CompactWrapUpIds.Contains(i.Id);
                    if (wrapUp)
                    {
                        // The prompt is only the recap; the reply buttons answer this question.
                        lines.Add(i.Questions[0].Prompt);
                        foreach (var option in i.Questions[0].Options)
                            AddAction(option.Label, () => Send(Questions.Reply(i, option)), hint: option.Description);
                    }
                    if (wrapUp ? i.Questions[0].AllowText : i.Questions.Count > 0)
                        AddAction(L.T("chat_answer_questions"),
                                  () =>
                                  {
                                      using var dialog = new Questions(i);
                                      if (dialog.ShowDialog(this) == DialogResult.OK)
                                          Send(new() { AgentRespond = new() { Interaction = i.Id,
                                                                              Answers = { dialog.Answers } } });
                                  });
                    else if (!wrapUp)
                        foreach (var action in i.Actions) // Rust supplies the labels; the id goes back
                            Act(action.Label, () => new() { AgentRespond = new() { Interaction = i.Id, Option = action.Id } });
                }
                if (chatView.CanCreateSideChat)
                    Act(L.T("chat_start_side_chat"), () => new() { SideChatAction = new() });
                if (chatView.CanEndSideChat)
                    AddAction(L.T("chat_end_side_chat"), () => ConfirmEndSideChat(chatView));
                if (chatView.EndProcessKey is { Length: > 0 } endKey)
                    AddAction(L.T("agent_end_process"), () =>
                    {
                        if (ConfirmEndProcess(endKey, fromChat: true))
                            Send(new() { AgentEndProcess = new() { RowKey = endKey } });
                    });
                if (chatView.HasNewer)
                    Act(L.T("chat_newer_messages"), () => new() { AgentLoadEarlier = new() { Newer = true } });
                if (chatView.CanInterrupt)
                    Act(L.T("chat_interrupt"), () => new() { AgentInterrupt = new() });
                if (chatView.HasEarlier)
                    Act(L.T("chat_earlier_messages"), () => new() { AgentLoadEarlier = new() });
            }
            break;
        case Page.Terminal:
            if (v.Terminal is {} term)
            {
                var session = v.Terminals?.Sessions.FirstOrDefault(s => s.Id == term.Session && s.DeviceId == term.DeviceId);
                title.Text = session is { Title.Length: > 0 } ? session.Title : L.T("common_terminal");
                if (status.Text.Length == 0)
                    status.Text = term.Ended && term.Status.Length > 0 ? L.T("terminal_ended") + " · " + term.Status
                                  : term.Ended ? L.T("terminal_ended") : term.Status;
                if (term.CanPaste && !term.Ended)
                    AddAction(L.T("terminal_paste_shortcut"), () => { terminal.PasteClipboard(); terminal.Focus(); });
                Act(L.T("terminal_close"), () => new() { CloseTerminal = new() });
            }
            break;
        case Page.Files:
            if (v.Files is {} files)
            {
                title.Text = files.Path.Length == 0 ? L.T("files_title") : files.Path;
                if (files.Path.Length != 0)
                    Row("↑  " + L.T("files_parent_directory"), WorktreeNavigation.Parent(files.Path));
                AddAction(L.T("files_open_link_menu"), () =>
                {
                    string link = Microsoft.VisualBasic.Interaction.InputBox(L.T("files_link_prompt"), L.T("files_open_link"));
                    if (!string.IsNullOrWhiteSpace(link)) Send(new() { OpenFileLink = new() { Url = link.Trim() } });
                });
                if (files.Loading) lines.Add(L.T("files_loading_directory"));
                foreach (var entry in files.Entries)
                {
                    string label = entry.Dir ? entry.Name + "/" : $"{entry.Name}    {entry.Size:N0} B"; // i18n: B is the byte unit symbol
                    Row(label, WorktreeNavigation.Entry(files.Path, entry));
                }
            }
            break;
        case Page.File:
            if (v.File is {} file)
            {
                title.Text = file.TranscriptImage ? L.T("chat_image_preview") : file.Path;
                preview.ShowFile(file);
                if (file.IsDiff && file.CurrentPath.Length > 0)
                    Act(L.T("files_current_file"), () => new() { OpenFile = new() { Path = file.CurrentPath } });
            }
            break;
        case Page.Git:
            if (v.Git is {} git)
            {
                if (git.DiffCommit.Length != 0)
                {
                    title.Text = L.T("git_diff");
                    preview.ShowCommit(git);
                    Act(L.T("git_log"), () => new() { OpenGit = new() });
                }
                else
                {
                    title.Text = L.T("git_log");
                    if (git.Loading) lines.Add(L.T("git_loading_commits"));
                    foreach (var commit in git.Commits)
                        Row($"{commit.Subject}    {commit.Hash[..Math.Min(8, commit.Hash.Length)]} · {commit.Author} {WorktreeNavigation.Time(commit.TsUnix)}",
                            new() { OpenGit = new() { DiffCommit = commit.Hash } });
                }
            }
            break;
        case Page.Browser:
            title.Text = "Muster Extension"; // i18n: product name of the Chrome extension
            break;
        case Page.Multica:
            if (v.MulticaWorkspace is {} space)
            {
                foreach (var d in space.Devices)
                    Row(d.Name, new() { MulticaSelect = new() { DeviceId = d.DeviceId } });
                if (v.Multica != null)
                    lines.Add(v.Multica.Message);
                if (v.MulticaPage is {} mp)
                {
                    lines.Add(mp.Error);
                    foreach (var ws in mp.Workspaces)
                        Row(ws.Name, new() { MulticaBrowse = new() { WorkspaceId = ws.Id } });
                    foreach (var issue in mp.Issues)
                        Row(issue.Identifier + "  " + issue.Title,
                            new() { MulticaBrowse = new() { WorkspaceId = mp.WorkspaceId, IssueId = issue.Id } });
                    foreach (var agent in mp.Agents)
                        Row(agent.Name,
                            new() { MulticaBrowse = new() { WorkspaceId = mp.WorkspaceId, AgentId = agent.Id } });
                    if (mp.Issue != null)
                        lines.Add(mp.Issue.Description);
                    if (mp.Agent != null)
                        lines.Add(mp.Agent.Description);
                    foreach (var comment in mp.Comments)
                        lines.Add(comment.Content);
                    foreach (var run in mp.Runs)
                        lines.Add(run.Status + "  " + run.FailureReason);
                    if (mp.Offset != 0)
                        Act(L.T("common_previous_page"), () => new() { MulticaBrowse = new() { WorkspaceId = mp.WorkspaceId,
                                                                                   Offset = mp.PreviousOffset } });
                    if (mp.HasMore)
                        Act(L.T("common_next_page"), () => new() { MulticaBrowse = new() { WorkspaceId = mp.WorkspaceId,
                                                                               Offset = mp.NextOffset } });
                }
            }
            break;
        }
        if (input.PlaceholderText != placeholder) input.PlaceholderText = placeholder;
        UpdateComposerButtons();
        while (actions.Controls.Count > actionIndex)
            actions.Controls[actions.Controls.Count - 1].Dispose();
        if (!rows.SequenceEqual(list.Items.Cast<Row>()))
        {
            var old = list.SelectedItem as Row;
            list.BeginUpdate();
            list.Items.Clear();
            list.Items.AddRange(rows.ToArray());
            var memberId = old?.Action.SelectDevice?.DeviceId ?? v.SelectedDevice;
            var memberRow = rows.Find(row => row.Action.SelectDevice?.DeviceId == memberId);
            if (memberRow != null || old != null)
                list.SelectedItem = memberRow ?? old;
            list.EndUpdate();
        }
        bool showChatSidebar = page == Page.DesktopChats || (split && v.Workspace == Page.DesktopChats);
        bool showAgents = page == Page.Agents || (split && v.Workspace == Page.Agents);
        agentSidebar.Visible = showAgents;
        agentSidebar.Display(showAgents ? v.Agents : null, v.DevicePicker, chatKey);
        chatWelcome.Visible = page is Page.Agents or Page.DesktopChats;
        if (chatWelcome.Visible) chatWelcome.Display(page == Page.DesktopChats, v.DesktopChats);
        chatSidebar.Visible = showChatSidebar;
        chatSidebar.Display(showChatSidebar ? v.DesktopChats : null, chatKey?.Device ?? "", chatKey?.Session ?? "");
        bool showingSource = page == Page.File && v.File != null || page == Page.Git && v.Git is { DiffCommit.Length: > 0 };
        preview.Visible = showingSource;
        if (!showingSource) preview.Release();
        bool showingTerminal = page == Page.Terminal && v.Terminal != null;
        conversationTerminal.Visible = inWorkspaceTerminal;
        conversationTerminal.Display(inWorkspaceTerminal ? v.Chat : null, inWorkspaceTerminal ? v.Terminal : null);
        if (!aside) readingScope = selectedTab == SessionTab.Conversation ? chatKey : null;
        bool latestPage = v.Chat?.HasNewer == false;
        // Keep a single selectable document across notices, prompts and streamed replies.
        bool showHistory = conversation != null;
        related.Visible = inRelated;
        related.Display(inRelated ? v.Chat : null, selectedTab);
        trace.Visible = inTrace;
        trace.Display(inTrace ? v.Chat : null);
        history.Visible = showHistory;
        browserPanel.Display(page == Page.Browser ? v.Browser : null);
        invitePanel.Display(page == Page.Invite && v.CanInvite ? v.Invite : null, page == Page.Invite && v.CanInvite);
        terminalDirectory.Display(page == Page.Terminals ? v.Terminals : null, v.DevicePicker, v.Busy);
        output.Visible = page is not (Page.Invite or Page.Browser or Page.Remote or Page.Terminals) && !inRelated && !inTrace && !showHistory && page is not (Page.DesktopChats or Page.Agents) && !showingSource && !showingTerminal && !inWorkspaceTerminal && appearance == null;
        terminal.Visible = showingTerminal;
        list.Visible = rows.Count > 0;
        if (focusNetworkList && page == Page.Settings)
        {
            focusNetworkList = false;
            FocusNetworkList();
        }
        terminal.Display(showingTerminal ? v.Terminal : null);
        if (!aside) history.Display(readingScope, showHistory ? lines : [], images, blocks, latestPage, links, speakers, styles, toggles,
            transcript.HoldsPlace);
        var text = showHistory ? "" : string.Join("\r\n", lines.Where(x => !string.IsNullOrEmpty(x)));
        if (output.Text != text)
        {
            int pos = output.SelectionStart;
            output.Text = text;
            output.Select(Math.Min(pos, text.Length), 0);
        }
        if (readingScope != null && previousScope != readingScope)
        {
            // Taking focus scrolls the native caret into view. On a fresh
            // latest page keep it with the tail instead of the first line.
            history.Select(latestPage ? history.TextLength : 0, 0);
            if (latestPage) TranscriptViewport.End(history);
        }
        jump.Display(readingScope != null ? v.Chat : null, history);
        // The reader's own message belongs on screen once Rust admits it, wherever they had scrolled to.
        // A refused one stays listed, and is the last again once a later one has been delivered.
        if (!aside)
        {
            if (previousScope != readingScope) admitted.Clear();
            var sent = v.Chat?.Timeline.Where(b => b.Kind == "admitted_send").Select(b => b.Id).ToArray() ?? []; // i18n: protocol block kind
            bool more = !admitted.IsSupersetOf(sent);
            admitted.UnionWith(sent);
            if (more && readingScope != null && previousScope == readingScope) jump.ToLatest();
        }
    }
}
