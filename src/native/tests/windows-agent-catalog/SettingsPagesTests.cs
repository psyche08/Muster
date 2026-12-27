using System.Diagnostics;
using Muster.App;
using Muster.V1;
using Muster.Windows;
using Page = Muster.App.Screen;
using Style = Muster.App.WorkDisplay.Types.Style;

// The Settings pages of the real window: what is offered, what each page
// shows, and the section Rust asks for.
internal static class SettingsPagesTests
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static IEnumerable<Control> All(Control root) => root.Controls.Cast<Control>().SelectMany(child => All(child).Prepend(child));

    public static void Run(Desktop form, ViewModel view, Action<string> capture)
    {
        var pages = (ListBox)form.Controls.Find("SettingsGroups", true).Single();
        var appearance = form.Controls.Find("WorkDisplaySettings", true).Single();
        var title = form.Controls.Find("WorkspaceTitle", true).Single();
        var reader = All(form).OfType<TextBox>().Single(box => box.ReadOnly && box.AccessibleName == L.F("desktop_page_details", L.T("common_settings")));
        string[] Offered() => pages.Items.Cast<object>().Select(item => item.ToString()!).ToArray();
        void Choose(string label) => pages.SelectedIndex = Array.IndexOf(Offered(), label);
        Button[] Actions(string text) => All(form).OfType<Button>().Where(button => button.Visible && button.Text == text).ToArray();
        void Show(ViewModel next) { form.Render(next); Application.DoEvents(); }

        var vm = view.Clone();
        vm.Screen = Page.Settings;
        vm.Self = new() { Name = "Workstation", Platform = "windows", Fingerprint = "FIXTURE" };
        vm.WorkDisplay = new() { Working = Style.LatestStep, Worked = Style.OneLine };
        Choose("Member permissions");
        Show(vm);
        string[] always = ["Member permissions", "Local sharing", "Network", "This device", "Appearance", "Agent", "Updates"];
        Check(Offered().SequenceEqual(always) && !appearance.Visible, "the pages without gateway support");
        Choose("Appearance");
        Check(appearance.Visible && title.Text == "Appearance" && !reader.Visible &&
              All(appearance).OfType<Label>().Any(label => label.Visible && label.Text == L.T("work_display_note")) &&
              appearance.Controls.Find("WorkedStyle", true).Single().Text == "One-line summary", "the appearance page explains its choices in place");
        // With Rust's rows and groups the page is longer than the window; a
        // choice that could not be saved is still reported under it.
        vm.WorkDisplay = WorkDisplaySettingsTests.Projected();
        vm.Toasts.Add(new Toast { Text = "Fixture notice" });
        Show(vm);
        capture("settings-appearance.png");
        var size = form.Size;
        form.Size = form.MinimumSize;
        Application.DoEvents();
        var choices = (ChoicesPanel)appearance.Parent!.Parent!;
        var notice = All(form).OfType<Label>().Single(label => label.Visible && label.Text == "Fixture notice");
        var client = form.RectangleToScreen(form.ClientRectangle);
        Check(choices.VerticalScroll.Visible && !choices.HorizontalScroll.Visible && choices.Height > choices.Parent!.Height * 9 / 10 &&
              client.Contains(notice.RectangleToScreen(notice.ClientRectangle)) &&
              notice.PointToScreen(Point.Empty).Y >= choices.PointToScreen(new Point(0, choices.Height)).Y, "the whole page scrolls in the smallest window");
        capture("settings-appearance-small.png");
        form.Size = size;
        vm.Toasts.Clear();
        vm.WorkDisplay = null;
        Show(vm);
        Check(!appearance.Visible, "no choice without a projection");
        vm.WorkDisplay = new();

        // Test versions: offered only where Rust has the choice, never changed
        // by the window itself (ADR 0021).
        Choose("Updates");
        var test = (CheckBox)form.Controls.Find("TestUpdates", true).Single();
        var automatic = form.Controls.Find("AutomaticUpdates", true).Single();
        int Top(Control control) => control.PointToScreen(Point.Empty).Y;
        vm.DesktopUpdate = new() { Supported = true, Status = "idle", CanCheck = true, Automatic = true };
        Show(vm);
        Check(automatic.Visible && !test.Visible, "no choice of test versions without one in Rust");
        vm.DesktopUpdate.TestUpdates = false;
        Show(vm);
        var note = test.Parent!.Controls.Find("TestUpdatesNote", true).Single();
        Check(test.Visible && test.Enabled && !test.Checked && note.Visible, "test versions are offered, off, with their explanation");
        Check(Top(automatic) < Top(test) && Top(test) < Top(note) && Top(note) + note.Height <= Top(reader),
              "automatic updates come first, and the explanation is shown whole");
        capture("settings-updates.png");
        // The page follows the window in one step, as when it is maximized, and
        // the text and buttons keep their room however long the note becomes.
        var (bounds, font) = (form.Size, note.Font);
        using var large = new Font(font.FontFamily, font.Size * 2);
        Fits("at first", cut: false);
        void Fits(string when, bool cut)
        {
            Application.DoEvents();
            var setting = test.Parent!;
            var rows = setting.Parent!;
            var choices = (ScrollableControl)rows.Parent!;
            Check(choices.VerticalScroll.Visible == cut && !choices.HorizontalScroll.Visible && rows.Width == choices.ClientSize.Width &&
                  (cut ? rows.Height > choices.ClientSize.Height : rows.Height == choices.Height), $"the choices scroll only when they are cut {when}");
            Check(setting.Height == note.Bottom, $"no gap under the explanation {when}: {setting.Height}, {note.Bottom}");
            var update = Actions(L.T("desktop_update_check")).Single();
            var page = pages.FindForm()!.RectangleToScreen(pages.FindForm()!.ClientRectangle);
            Check(reader.Height > 0 && update.Height > 0 && page.Contains(update.RectangleToScreen(update.ClientRectangle)),
                  $"the status and the buttons stay on the page {when}");
        }
        form.Size = form.MinimumSize;
        note.Font = large;
        Fits("in the smallest window", cut: true);
        capture("settings-updates-small.png");
        var panel = (ChoicesPanel)test.Parent!.Parent!.Parent!;
        panel.AutoScrollPosition = Point.Empty;
        automatic.Focus();
        test.Focus();
        Application.DoEvents();
        var (above, below) = (Top(test) - Top(panel), Top(note) + note.Height - Top(panel) - panel.ClientSize.Height);
        Check(form.ActiveControl == test && above >= 0 && (below <= 0 || above == 0), $"the keyboard brings the explanation along: {above}, {below}");
        // The page stays scrolled for the larger window.
        reader.Focus();
        Check(panel.AutoScrollPosition.Y < 0, "the page is scrolled");
        form.Size = new(2200, 1200);
        Fits("in a large window", cut: false);
        note.Font = font;
        Fits("with less text", cut: false);
        form.Size = bounds;
        Fits("as before", cut: false);
        vm.DesktopUpdate.TestUpdates = true;
        vm.DesktopUpdate.CanCheck = false;
        Show(vm);
        Check(test.Checked && !test.Enabled, "on, and still while an update step runs");
        Choose("Appearance");
        Check(!test.Visible, "only on the Updates page");
        vm.DesktopUpdate = null;
        // The box asks and waits: Windows may still refuse the approval.
        using var asking = new NotedSwitch("Asking", "Text", "Explanation");
        bool? asked = null;
        asking.Toggled += on => asked = on;
        asking.Display(false, ready: true);
        var box = (CheckBox)asking.Controls.Find("Asking", true).Single();
        typeof(CheckBox).GetMethod("OnClick", System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic)!
            .Invoke(box, [EventArgs.Empty]);
        Check(asked == true && !box.Checked, "a click asks for the change and shows the old state");
        asked = null;
        asking.Display(true, ready: false);
        typeof(CheckBox).GetMethod("OnClick", System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic)!
            .Invoke(box, [EventArgs.Empty]);
        Check(asked == null && box.Checked, "nothing is asked while a change could not start");

        // The Agent page is there with and without a gateway; what a gateway
        // needs is not.
        Choose("Agent");
        Check(title.Text == "Agent" && Actions(L.T("llm_edit")).Length == 0, "the agent page without gateway support");
        vm.Gateway = LlmApiDialogTests.Configured();
        Show(vm);
        Check(Offered().SequenceEqual(always) && title.Text == "Agent" && reader.Text.Contains("Fixture gateway    https://api.example.com") && Actions(L.T("llm_edit")).Length == 1 &&
              !appearance.Visible, "the gateways on the agent page");
        capture("settings-llm-api.png");
        vm.Gateway.Supported = false;
        Show(vm);
        Check(Offered().SequenceEqual(always) && title.Text == "Agent" && Actions(L.T("llm_edit")).Length == 0 && !reader.Text.Contains("Fixture gateway"),
              "the page stays when the gateways go away");
        vm.Gateway.Supported = true;
        Choose("Updates");

        // A requested section is followed once, never repeated over a choice.
        vm.SettingsSection = new() { Id = 1, Section = SettingsSection.LlmApi };
        Show(vm);
        Check(title.Text == "Agent", "the requested page");
        Choose("Network");
        Show(vm);
        Check(title.Text == "Network", "the person's own choice stays");
        vm.SettingsSection = new() { Id = 2, Section = SettingsSection.LlmApi };
        Show(vm);
        Check(title.Text == "Agent", "the same page asked for again");
        vm.SettingsSection = new() { Id = 3, Section = SettingsSection.Unspecified };
        Show(vm);
        vm.SettingsSection = new() { Id = 4, Section = SettingsSection.Displays };
        Show(vm);
        Check(title.Text == "Agent", "a page this app does not have changes nothing");
        ulong request = 4;
        foreach (var (section, expected) in new[] { (SettingsSection.Access, "Local sharing"), (SettingsSection.Appearance, "Appearance"),
            (SettingsSection.Network, "Network"), (SettingsSection.General, "Appearance"), (SettingsSection.AxAgent, "Agent"),
            (SettingsSection.Members, "Member permissions"), (SettingsSection.Integrations, "Member permissions"), (SettingsSection.ThisDevice, "This device") })
        {
            vm.SettingsSection = new() { Id = ++request, Section = section };
            Show(vm);
            Check(title.Text == expected && pages.Text == expected, $"{section} opens {expected}: {title.Text}");
        }

        // Voice input and the problem report.
        Choose("This device");
        Check(Actions("Voice input").Length == 0 && Actions(L.T("report_open")).Length == 1 && reader.Text.EndsWith(L.T("report_settings_note")),
              "no voice settings on a host without them");
        vm.VoiceInput = new() { Supported = true };
        Show(vm);
        capture("settings-device.png");

        // The dialogs follow the projection while they are open.
        void Open<T>(string action, Action<T> checks) where T : Form => Click(action, Actions(action).Single(), checks);
        void Click<T>(string action, Button button, Action<T> checks) where T : Form
        {
            Exception? failure = null;
            var waited = Stopwatch.StartNew();
            using var poll = new System.Windows.Forms.Timer { Interval = 30 };
            poll.Tick += (_, _) =>
            {
                if (Application.OpenForms.OfType<T>().FirstOrDefault(f => f.Visible) is not {} dialog)
                {
                    if (waited.Elapsed.TotalSeconds > 10) { poll.Stop(); failure = new Exception("no dialog"); }
                    return;
                }
                poll.Stop();
                dialog.Opacity = 0;
                try { checks(dialog); }
                catch (Exception error) { failure = error; }
                if (dialog.DialogResult == DialogResult.None) dialog.DialogResult = DialogResult.Cancel;
            };
            poll.Start();
            button.PerformClick();
            if (failure != null) throw new InvalidOperationException(action, failure);
        }
        Open<VoiceInputDialog>("Voice input", dialog =>
        {
            vm.Chat = new() { Voice = new() { Available = true } };
            Show(vm);
            Check(dialog.DialogResult == DialogResult.None && dialog.Visible, "a microphone that is ready does not close the settings");
        });
        Open<ReportDialog>(L.T("report_open"), dialog =>
        {
            vm.Report = new() { DeviceId = "sample", Devices = { new ReportDevice { DeviceId = "sample", Name = "Workstation" } } };
            Show(vm);
            Check(dialog.Controls.Find("ReportDevice", true).Single().Text == "Workstation", "the projected report");
            vm.Report = null;
            Show(vm);
            Check(dialog.DialogResult == DialogResult.Cancel, "the report was closed");
        });
        Choose("Appearance");
        vm.WorkDisplay = WorkDisplaySettingsTests.Projected();
        Show(vm);
        Click<MergeGroupDialog>("a merge group", (Button)appearance.Controls.Find("MergeGroupEdit2", true).Single(), dialog =>
        {
            var save = dialog.Controls.Find("MergeGroupSave", true).Single();
            Check(!save.Enabled, "no answer yet");
            vm.GroupPreview = new() { Draft = vm.WorkDisplay.Groups[1], Example = "Group B (4)" };
            Show(vm);
            Check(save.Enabled && dialog.Controls.Find("MergeGroupExample", true).Single().Text == "Group B (4)", "the projected example");
        });
        vm.GroupPreview = null;
        Choose("Agent");
        Open<LlmApiDialog>(L.T("llm_edit"), dialog =>
        {
            vm.Gateway.Config.Revision = "revision-2";
            vm.Gateway.Config.Gateways[0].Name = "Newer name";
            Show(vm);
            Check(dialog.Controls.Find("GatewayName", true).Single().Text == "Newer name", "the projected settings");
        });

        // Agents and desktop apps by the names Rust gives them.
        Choose("Local sharing");
        vm.Network = new() { HasNetwork = true, AccessMode = "basic", Members = { new MemberView { DeviceId = "fixture-m", Name = "Test Mac" } } };
        vm.Policy = new() { OfferAgent = true, AxAllowlist = { "com.example.codex", "com.example.other" },
            ServiceGrants = new() { Agents = new() { Rules = { new DeviceGrant { Scope = "agents:codex-cli", DeviceIds = { "fixture-m" } } } } } };
        vm.ApplicationAccess = new() { Agents = { SharingDialogTests.Agents() } };
        Show(vm);
        Check(reader.Text.Contains("Agents access rules: Codex CLI → Test Mac") && reader.Text.Contains("Terminals access rules: Existing policy") &&
              reader.Text.Contains("Allowed apps: Codex, com.example.other"), "labels where Rust has one");
        vm.Policy.ServiceGrants = null;
        Show(vm);
        Check(reader.Text.Contains("Agents access rules: Member permissions"), "agents without rules of their own");
        capture("settings-sharing.png");
        Choose("Member permissions");
        vm = view.Clone();
        vm.Screen = Page.Chat;
        Show(vm);
        Check(!appearance.Visible && !pages.Visible, "settings stay out of the other screens");
        form.Render(view);
        Console.WriteLine("Passed the Settings pages, requested sections and their dialogs.");
    }
}
