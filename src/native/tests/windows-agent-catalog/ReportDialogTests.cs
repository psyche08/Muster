using Muster.App;
using Muster.V1;
using Muster.Windows;
using Kind = Muster.App.ReportAction.Types.Kind;

internal static class ReportDialogTests
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static ReportView Opened()
    {
        var view = new ReportView { DeviceId = "fixture-w",
            Devices = { new ReportDevice { DeviceId = "fixture-w", Name = "Workstation" }, new ReportDevice { DeviceId = "fixture-m", Name = "Test Mac" } },
            Selected = { "session-1" } };
        for (int i = 0; i < 10; i++)
            view.Sessions.Add(new ReportSession { Id = "session-" + i, Title = i == 9 ? "" : "Synthetic session " + i, Provider = "codex-cli" });
        return view;
    }

    static ReportView Prepared()
    {
        var view = Opened();
        view.Files.Add(new ReportFile { Name = "musterd.log", Bytes = 12_345, Excerpt = "fixture line one\nfixture line two" });
        view.Files.Add(new ReportFile { Name = "session-1.md", Bytes = 420, Excerpt = "# Synthetic session" });
        return view;
    }

    public static void Run(string? captures)
    {
        var sent = new List<Intent>();
        var links = new List<Uri>();
        using (var dialog = new ReportDialog(null, sent.Add, links.Add) { Opacity = 0 })
        {
            T Find<T>(string name) where T : Control => (T)dialog.Controls.Find(name, true).Single();
            bool Shows(string stage) => new[] { "ReportChoose", "ReportReview", "ReportFiled" }.All(name => Find<Panel>(name).Visible == (name == stage));
            var result = NewSessionDialogTests.Modal(dialog, () =>
            {
                var prepare = Find<Button>("ReportPrepare");
                var publish = Find<Button>("ReportPublish");
                var logs = Find<CheckBox>("ReportLogs");
                var sessions = Find<CheckedListBox>("ReportSessions");
                var device = Find<ComboBox>("ReportDevice");
                var close = Find<Button>("ReportClose");
                Check(!prepare.Enabled && Shows("") && Find<ProgressBar>("ReportBusy").Visible, "nothing to choose before Rust answers");
                dialog.Display(Opened());
                Check(Shows("ReportChoose") && device.Text == "Workstation" && device.Items.Count == 2 && logs.Checked && prepare.Enabled && !publish.Visible,
                      "the devices and sessions Rust offers");
                Check(!Find<Label>("ReportNoDevices").Visible && !Find<Label>("ReportNoSessions").Visible, "nothing is missing");
                Check(sessions.Items.Count == 10 && sessions.CheckedItems.Count == 1 && sessions.GetItemChecked(1) &&
                      sessions.Items[9].ToString() == "Untitled session  ·  codex-cli", "the preselected session");
                sessions.SetItemChecked(1, false);
                logs.Checked = false;
                Check(!prepare.Enabled, "a report needs logs or a session");
                for (int i = 0; i < 10; i++) sessions.SetItemChecked(i, true);
                Check(sessions.CheckedItems.Count == 8 && !sessions.GetItemChecked(8) && prepare.Enabled, "at most eight sessions");
                sessions.SetItemChecked(0, false);
                Find<TextBox>("ReportDescription").Text = "First step\r\nSecond step";
                dialog.Display(Opened());
                Check(sessions.CheckedItems.Count == 7 && !logs.Checked, "a repeated view keeps the choices");
                prepare.PerformClick();
                Check(sent.Single().Report is { Kind: Kind.Prepare, DeviceId: "fixture-w", Logs: false, Description: "First step\nSecond step" } request &&
                      request.Sessions.SequenceEqual(Enumerable.Range(1, 7).Select(i => "session-" + i)), "prepare what is chosen");
                var view = Opened();
                view.Preparing = true;
                dialog.Display(view);
                Check(!prepare.Enabled && !sessions.Enabled && close.Enabled, "preparing");
                view = Opened();
                view.Error = "Fixture failure";
                dialog.Display(view);
                Check(Find<Label>("ReportError") is { Visible: true, Text: "Fixture failure" } && prepare.Enabled && sessions.CheckedItems.Count == 7,
                      "a failure keeps the choices");
                dialog.Display(Prepared());
                var files = Find<ListBox>("ReportFiles");
                var excerpt = Find<TextBox>("ReportExcerpt");
                var title = Find<TextBox>("ReportTitle");
                Check(Shows("ReportReview") && !prepare.Visible && publish.Visible && !publish.Enabled && title.Focused && sent.Count == 1,
                      "every file is shown before anything is published");
                Check(files.Items.Count == 2 && files.Text == "musterd.log    12.3 KB" && excerpt.ReadOnly &&
                      excerpt.Lines.SequenceEqual(["fixture line one", "fixture line two"]), "the redacted text");
                files.SelectedIndex = 1;
                Check(excerpt.Text == "# Synthetic session", "each file");
                title.Text = "  ";
                Check(!publish.Enabled, "a title is needed");
                title.Text = " Fixture title ";
                dialog.Display(Prepared());
                Check(files.SelectedIndex == 1 && title.Text == " Fixture title ", "a repeated view keeps the place");
                Find<Button>("ReportStartOver").PerformClick();
                Check(sent[^1].Report is { Kind: Kind.Open, DeviceId: "fixture-w", Sessions.Count: 7 }, "start over drops the prepared report");
                dialog.Display(Opened());
                Check(Shows("ReportChoose") && sessions.CheckedItems.Count == 7 && Find<TextBox>("ReportDescription").Lines.Length == 2, "and keeps the choices");
                dialog.Display(Prepared());
                Check(title.TextLength == 0 && !publish.Enabled, "another report needs its own title");
                title.Text = "Fixture title";
                Check(sent.All(intent => intent.Report.Kind != Kind.Submit), "nothing published before the click");
                publish.PerformClick();
                Check(sent[^1].Report is { Kind: Kind.Submit, Title: "Fixture title" }, "publish");
                view = Prepared();
                view.Submitting = true;
                dialog.Display(view);
                Check(!publish.Enabled && !Find<Button>("ReportStartOver").Enabled, "publishing");
                view = Opened();
                view.IssueUrl = "https://example.com/reports/1";
                dialog.Display(view);
                var issue = Find<LinkLabel>("ReportIssue");
                Check(Shows("ReportFiled") && issue.Text == view.IssueUrl && close.Text == "Done" && !publish.Visible && !prepare.Visible, "the filed issue");
                typeof(LinkLabel).GetMethod("OnLinkClicked", System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic)!
                    .Invoke(issue, [new LinkLabelLinkClickedEventArgs(issue.Links[0])]);
                Check(links.Single().AbsoluteUri == view.IssueUrl, "open the issue");
                close.PerformClick();
            });
            Check(result == DialogResult.Cancel, "closing");
        }
        // Another device drops the checked sessions; a report that is gone closes the form.
        sent.Clear();
        using (var dialog = new ReportDialog(Opened(), sent.Add, links.Add) { Opacity = 0 })
        {
            T Find<T>(string name) where T : Control => (T)dialog.Controls.Find(name, true).Single();
            var result = NewSessionDialogTests.Modal(dialog, () =>
            {
                Find<ComboBox>("ReportDevice").SelectedIndex = 1;
                Check(sent.Single().Report is { Kind: Kind.Open, DeviceId: "fixture-m", Sessions.Count: 0 }, "another device");
                var view = Opened();
                view.DeviceId = "fixture-m";
                view.Sessions.Clear();
                view.Selected.Clear();
                dialog.Display(view);
                Check(!Find<CheckedListBox>("ReportSessions").Visible && Find<Label>("ReportNoSessions").Visible && Find<Button>("ReportPrepare").Enabled, "its logs alone make a report");
                // The device shown is the device that will be asked, also when Rust keeps another one.
                Find<ComboBox>("ReportDevice").SelectedIndex = 0;
                dialog.Display(view);
                Check(Find<ComboBox>("ReportDevice").Text == "Test Mac", "Rust's device is shown");
                dialog.Display(new ReportView());
                Check(!Find<ComboBox>("ReportDevice").Visible && Find<Label>("ReportNoDevices").Visible && !Find<Button>("ReportPrepare").Enabled, "no device takes reports");
                dialog.Display(null);
                Check(dialog.DialogResult == DialogResult.Cancel, "the report was closed");
            });
            Check(result == DialogResult.Cancel, "closed with its report");
        }
        if (captures != null) Capture(captures);
        Console.WriteLine("Passed the problem report: choices, review before publishing, start over, the filed issue and closing.");
    }

    static void Capture(string captures)
    {
        using var dialog = new ReportDialog(Opened(), _ => { }) { StartPosition = FormStartPosition.Manual, Location = new(-20000, -20000) };
        dialog.Show();
        Screenshots.Save(dialog, captures, "report-choose.png");
        dialog.Display(Prepared());
        Screenshots.Save(dialog, captures, "report-review.png");
        var filed = Opened();
        filed.IssueUrl = "https://example.com/reports/1";
        dialog.Display(filed);
        Screenshots.Save(dialog, captures, "report-filed.png");
    }
}
