using Muster.App;
using Muster.V1;
using Muster.Windows;
using Organize = Muster.V1.AgentOrganizeRequest.Types.Action;

internal static class Program
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static T Field<T>(Form form, string name) where T : Control =>
        (T)form.Controls.Find(name, true).Single();

    [STAThread]
    static void Main(string[] args)
    {
        // Expectations are the English catalog's text, whatever this machine's display language.
        System.Globalization.CultureInfo.DefaultThreadCurrentUICulture = System.Globalization.CultureInfo.CurrentUICulture =
            System.Globalization.CultureInfo.GetCultureInfo("en-US");
        Application.SetHighDpiMode(HighDpiMode.SystemAware);
        Application.EnableVisualStyles();
        Application.SetDefaultFont(WorkspaceStyle.BodyFont);
        Application.SetCompatibleTextRenderingDefault(false);
        string? captures = args switch {
            [] => null,
            ["--screenshots", var directory] => Directory.CreateDirectory(directory).FullName,
            _ => throw new ArgumentException("Usage: WindowsAgentCatalog [--screenshots DIRECTORY]")
        };
        DesktopViewerTests.Run();
        using (var ports = new OpenPortsDialog(["tcp/22", "udp/5353"]))
        {
            var field = Field<TextBox>(ports, "PortRules");
            var save = ports.Controls.OfType<TableLayoutPanel>().Single().Controls.OfType<FlowLayoutPanel>()
                .Single().Controls.OfType<Button>().Single(b => b.Text == "Save");
            Check(!save.Enabled && ports.Rules.SequenceEqual(["tcp/22", "udp/5353"]), "Port editor lost its initial list");
            field.Lines = [" udp/53 ", "", "tcp/8080"];
            Check(save.Enabled && ports.Rules.SequenceEqual(["udp/53", "tcp/8080"]), "Port editor changed the draft");
            field.Clear();
            Check(save.Enabled && ports.Rules.Length == 0, "Cannot clear all ports");
            ports.Shown += (_, _) => ports.BeginInvoke(() => ports.CancelButton!.PerformClick());
            Check(ports.ShowDialog() == DialogResult.Cancel, "Cancel accepted a port edit");
        }
        WorkspaceLayoutTests.Run(captures);
        PowerMenuTests.Run();
        Console.WriteLine("Passed power preferences, GUI thread requests, persistence and release.");
        LanguageTests.Run();
        Console.WriteLine("Passed language preferences and the English and Simplified Chinese catalogs.");
        LockedUseStatusTests.Run(captures);
        QueuedMessagesTests.Run(captures);
        AgentSidebarTests.Run(captures);
        BrowserPanelTests.Run();
        PresencePromptTests.Run();
        ChatOptionsTests.Run();
        Console.WriteLine("Passed conversation options, refresh and scope changes.");
        InvitePanelTests.Run();
        Console.WriteLine("Passed network invite pixel decoding, copy, renewal, expiry and clearing.");
        DesktopChatSidebarTests.Run(captures);
        DevicePickerTests.Run();
        NewSessionDialogTests.Run(captures);
        VoiceInputDialogTests.Run(captures);
        WorkDisplaySettingsTests.Run();
        MergeGroupDialogTests.Run();
        TranslationSettingsTests.Run(captures);
        LlmApiDialogTests.Run(captures);
        ReportDialogTests.Run(captures);
        SharingDialogTests.Run(captures);
        GlossaryDialogTests.Run();
        TranslationBarTests.Run(captures);
        HandoffMenuTests.Run();
        VoiceRecorderTests.Run(captures);
        SpeechPlayerTests.Run();
        DesktopDiagnosticsTests.Run();
        const string host = "fixture-m";
        var row = new AgentCatalogRow {
            Key = "issued-row-key", Session = new() { Id = "child", DeviceId = host, ParentSessionId = "parent" },
            CanOrganize = true, CanArchive = true
        };
        var sent = new List<Intent>();
        using (var menu = new ContextMenuStrip())
        {
            AgentRowMenu.Populate(menu, row, sent.Add, _ => throw new InvalidOperationException("End was not offered"));
            foreach (ToolStripItem item in menu.Items) item.PerformClick();
            Check(sent.Count == 3 && sent[0].AgentOrganize.Action == Organize.Pin
                && sent[1].AgentOrganize.Action == Organize.Archive
                && sent.Take(2).All(i => i.AgentOrganize.RowKey == row.Key)
                && sent[2].OpenAgent.DeviceId == host && sent[2].OpenAgent.Session == "parent",
                "typed actions use the selected row");
        }
        row.Session.Pinned = true;
        row.CanArchive = false;
        row.Organizing = true;
        using (var menu = new ContextMenuStrip())
        {
            AgentRowMenu.Populate(menu, row, sent.Add, _ => throw new InvalidOperationException("End was not offered"));
            Check(menu.Items.Count == 2 && menu.Items[0].Text == "Unpin" && !menu.Items[0].Enabled
                && menu.Items[1].Enabled, "pending organization and independent parent navigation");
        }
        // End process (ADR 0008) asks first and sends only the row key captured when the menu was built.
        row.CanEndProcess = true;
        var asked = new List<string>();
        bool confirm = false;
        using (var menu = new ContextMenuStrip())
        {
            AgentRowMenu.Populate(menu, row, sent.Add, key => { asked.Add(key); return confirm; });
            var end = menu.Items.Cast<ToolStripItem>().Single(i => i.Text == "End process");
            Check(end == menu.Items[^1] && end.Enabled, "End process is the last row action");
            row.Key = "reissued-row-key";
            sent.Clear();
            end.PerformClick();
            Check(asked.SequenceEqual(["issued-row-key"]) && sent.Count == 0, "a declined End sends nothing");
            confirm = true;
            end.PerformClick();
            Check(asked.Count == 2 && asked[1] == "issued-row-key" && sent.Count == 1
                && sent[0].AgentEndProcess.RowKey == "issued-row-key", "a confirmed End sends the captured key");
        }
        Console.WriteLine("Passed catalog row actions.");
    }
}
