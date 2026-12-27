using System.Diagnostics;
using Muster.App;
using Kind = Muster.App.ReportAction.Types.Kind;

namespace Muster.Windows;

// Report a problem (ADR 0022). Rust owns the devices, the sessions and every
// step: the chosen device redacts its logs and the chosen sessions and hands
// them back, they are read here, and only Publish files them as an issue in
// the owner's private repository. This form keeps what is typed and checked.
internal sealed class ReportDialog : Form
{
    // One report holds at most this many (ADR 0022), as the note below the list says.
    const int SessionLimit = 8;

    sealed record Choice(string Id, string Label)
    {
        public override string ToString() => Label;
    }

    readonly Action<Intent> send;
    readonly Action<Uri> open;
    readonly Panel choose = Stage("ReportChoose"), review = Stage("ReportReview"), filed = Stage("ReportFiled");
    readonly ComboBox device = new() { Name = "ReportDevice", AccessibleName = L.T("common_device"), Dock = DockStyle.Fill,
        DropDownStyle = ComboBoxStyle.DropDownList };
    readonly Label noDevices = Note(L.T("report_no_devices"), "ReportNoDevices"),
        noSessions = Note(L.T("report_no_sessions"), "ReportNoSessions");
    readonly CheckBox logs = new() { Name = "ReportLogs", Text = L.T("report_logs"), AutoSize = true, Checked = true };
    readonly TextBox description = new() { Name = "ReportDescription", AccessibleName = L.T("report_description"),
        PlaceholderText = L.T("report_description_hint"), Dock = DockStyle.Fill, Multiline = true, AcceptsReturn = true,
        ScrollBars = ScrollBars.Vertical, Height = 76 };
    readonly CheckedListBox sessions = new() { Name = "ReportSessions", AccessibleName = L.T("report_sessions"),
        Dock = DockStyle.Fill, CheckOnClick = true, IntegralHeight = false };
    readonly TextBox title = new() { Name = "ReportTitle", AccessibleName = L.T("report_issue_title"), Dock = DockStyle.Fill };
    readonly ListBox files = new() { Name = "ReportFiles", AccessibleName = L.T("report_files"), Dock = DockStyle.Fill,
        IntegralHeight = false };
    readonly TextBox excerpt = new() { Name = "ReportExcerpt", AccessibleName = L.T("report_excerpt"), Dock = DockStyle.Fill,
        Multiline = true, ReadOnly = true, WordWrap = false, ScrollBars = ScrollBars.Both,
        Font = new Font("Consolas", WorkspaceStyle.CodePoints) }; // i18n: font name
    readonly LinkLabel issue = new() { Name = "ReportIssue", AutoSize = true, Dock = DockStyle.Fill, UseMnemonic = false };
    readonly Label error = new() { Name = "ReportError", AutoSize = true, Dock = DockStyle.Fill, UseMnemonic = false, Visible = false,
        LiveSetting = System.Windows.Forms.Automation.AutomationLiveSetting.Assertive, Padding = new Padding(0, 6, 0, 2) };
    readonly ProgressBar working = new() { Name = "ReportBusy", AccessibleName = L.T("report_working"), Width = 90,
        Style = ProgressBarStyle.Marquee, Anchor = AnchorStyles.Left };
    readonly Button startOver = Command("ReportStartOver", L.T("report_start_over")), prepare = Command("ReportPrepare", L.T("report_prepare")),
        publish = Command("ReportPublish", L.T("report_publish")),
        close = Command("ReportClose", L.T("common_cancel"));
    // The sessions checked here, by id: the list may be renewed under them.
    readonly HashSet<string> chosen = new();
    ReportView? view;
    bool rendering;

    static Panel Stage(string name) => new() { Name = name, Dock = DockStyle.Fill, Visible = false };
    static Button Command(string name, string text) => new() { Name = name, Text = text, AutoSize = true,
        AutoSizeMode = AutoSizeMode.GrowAndShrink, Padding = new Padding(4, 1, 4, 1) };
    static Label Caption(string text) => new() { Text = text, AutoSize = true, Margin = new Padding(3, 8, 3, 2) };
    static Label Note(string text, string name = "") => new() { Name = name, Text = text, AutoSize = true, Dock = DockStyle.Fill,
        ForeColor = WorkspaceStyle.Muted };

    public ReportDialog(ReportView? view, Action<Intent> send, Action<Uri>? open = null)
    {
        this.send = send;
        this.open = open ?? Browse;
        SuspendLayout();
        Text = L.T("report_title");
        StartPosition = FormStartPosition.CenterParent;
        MinimizeBox = false;
        ShowInTaskbar = false;
        AutoScaleDimensions = new SizeF(96, 96);
        AutoScaleMode = AutoScaleMode.Dpi;
        ClientSize = new Size(580, 580);
        MinimumSize = new Size(420, 460);
        Padding = new Padding(14);
        choose.Controls.Add(Column((Caption(L.T("common_device")), 0), (device, 0), (noDevices, 0), (logs, 0), (Note(L.T("report_logs_note")), 0),
            (Caption(L.T("report_description")), 0), (description, 0),
            (Caption(L.T("report_sessions")), 0), (sessions, 100), (noSessions, 0), (Note(L.T("report_sessions_note")), 0)));
        review.Controls.Add(Column((Caption(L.T("report_issue_title")), 0), (title, 0), (Note(L.T("report_review_note")), 0),
            (Caption(L.T("report_files")), 0), (files, 30), (Caption(L.T("report_excerpt")), 0), (excerpt, 70)));
        filed.Controls.Add(Column((Caption(L.T("report_filed")), 0), (issue, 0), (Note(L.T("report_filed_note")), 0)));
        var buttons = new FlowLayoutPanel { AutoSize = true, Anchor = AnchorStyles.Right, WrapContents = false, Margin = Padding.Empty };
        buttons.Controls.AddRange([working, startOver, prepare, publish, close]);
        var stages = new Panel { Dock = DockStyle.Fill, Margin = Padding.Empty };
        stages.Controls.AddRange([choose, review, filed]);
        Controls.Add(Column((stages, 100), (error, 0), (buttons, 0)));
        close.DialogResult = DialogResult.Cancel;
        CancelButton = close;

        device.SelectedIndexChanged += (_, _) =>
        {
            if (!rendering && device.SelectedItem is Choice next && next.Id != this.view?.DeviceId) Restart(next.Id, []);
        };
        logs.CheckedChanged += (_, _) => ShowButtons();
        title.TextChanged += (_, _) => ShowButtons();
        sessions.ItemCheck += (_, e) =>
        {
            if (rendering || sessions.Items[e.Index] is not Choice session) return;
            if (e.NewValue != CheckState.Checked) chosen.Remove(session.Id);
            else if (this.view != null && Chosen(this.view).Count() < SessionLimit) chosen.Add(session.Id);
            else e.NewValue = CheckState.Unchecked;
            ShowButtons();
        };
        files.SelectedIndexChanged += (_, _) => { if (!rendering) ShowExcerpt(); };
        startOver.Click += (_, _) => { if (this.view is {} current) Restart(current.DeviceId, Chosen(current)); };
        prepare.Click += (_, _) =>
        {
            if (this.view is not {} current) return;
            send(new() { Report = new() { Kind = Kind.Prepare, DeviceId = current.DeviceId, Sessions = { Chosen(current) },
                Description = description.Text.ReplaceLineEndings("\n"), Logs = logs.Checked } });
        };
        publish.Click += (_, _) => send(new() { Report = new() { Kind = Kind.Submit, Title = title.Text.Trim() } });
        issue.LinkClicked += (_, _) =>
        {
            if (Uri.TryCreate(this.view?.IssueUrl, UriKind.Absolute, out var url) && url.Scheme is "http" or "https") this.open(url);
        };
        Disposed += (_, _) => excerpt.Font.Dispose();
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

    // Controls below each other; a share of 0 takes the control's own height.
    static TableLayoutPanel Column(params (Control Control, int Share)[] rows)
    {
        var table = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, RowCount = rows.Length };
        table.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        for (int row = 0; row < rows.Length; row++)
        {
            table.RowStyles.Add(rows[row].Share == 0 ? new RowStyle(SizeType.AutoSize) : new RowStyle(SizeType.Percent, rows[row].Share));
            table.Controls.Add(rows[row].Control, 0, row);
        }
        return table;
    }

    void Browse(Uri url)
    {
        try { Process.Start(new ProcessStartInfo(url.AbsoluteUri) { UseShellExecute = true }); }
        catch (System.ComponentModel.Win32Exception ex) { MessageBox.Show(this, ex.Message, L.T("desktop_open_link")); }
    }

    IEnumerable<string> Chosen(ReportView current) => current.Sessions.Select(session => session.Id).Where(chosen.Contains);

    // Opening again is how Rust changes the device and drops a prepared report.
    void Restart(string id, IEnumerable<string> keep)
    {
        var request = new ReportAction { Kind = Kind.Open, DeviceId = id, Sessions = { keep } };
        chosen.Clear();
        chosen.UnionWith(request.Sessions);
        title.Clear();
        send(new() { Report = request });
    }

    // Null until Rust answers the request to open; afterwards the report is gone.
    public void Display(ReportView? next)
    {
        if (next == null)
        {
            if (view != null) DialogResult = DialogResult.Cancel;
            else ShowButtons();
            return;
        }
        if (view == null) chosen.UnionWith(next.Selected);
        var previous = view;
        view = next;
        rendering = true;
        try
        {
            var devices = next.Devices.Select(item => new Choice(item.DeviceId, item.Name)).ToArray();
            if (!device.Items.Cast<Choice>().SequenceEqual(devices))
            {
                device.Items.Clear();
                device.Items.AddRange(devices);
            }
            device.SelectedIndex = Array.FindIndex(devices, item => item.Id == next.DeviceId);
            var offered = next.Sessions.Select(session => new Choice(session.Id,
                (session.Title.Length > 0 ? session.Title : L.T("report_untitled")) + "  ·  " + session.Provider)).ToArray();
            if (!sessions.Items.Cast<Choice>().SequenceEqual(offered))
            {
                sessions.BeginUpdate();
                sessions.Items.Clear();
                sessions.Items.AddRange(offered);
                sessions.EndUpdate();
            }
            for (int i = 0; i < offered.Length; i++)
                if (sessions.GetItemChecked(i) != chosen.Contains(offered[i].Id)) sessions.SetItemChecked(i, chosen.Contains(offered[i].Id));
            if (previous == null || !next.Files.Equals(previous.Files))
            {
                files.Items.Clear();
                files.Items.AddRange(next.Files.Select(file => file.Name + "    " + FileSize(file.Bytes)).ToArray());
                files.SelectedIndex = next.Files.Count > 0 ? 0 : -1;
            }
        }
        finally { rendering = false; }
        device.Visible = next.Devices.Count > 0;
        noDevices.Visible = next.Devices.Count == 0;
        sessions.Visible = next.Sessions.Count > 0;
        noSessions.Visible = next.Sessions.Count == 0;
        issue.Text = next.IssueUrl;
        error.Visible = next.Error.Length > 0;
        error.Text = next.Error;
        ShowExcerpt();
        ShowButtons();
        ShowStage(next.IssueUrl.Length > 0 ? filed : next.Files.Count > 0 ? review : choose);
        // A refused step gives the focus back to the button that started it.
        if (Busy(previous) && !Busy(next) && ActiveControl == close) (review.Visible ? publish : prepare).Focus();
    }

    static bool Busy(ReportView? view) => view is { Preparing: true } or { Submitting: true };

    void ShowStage(Panel stage)
    {
        if (stage.Visible) return;
        foreach (var other in new[] { choose, review, filed }) other.Visible = other == stage;
        if (stage == review) title.Focus();
        else if (stage == filed) issue.Focus();
    }

    void ShowExcerpt()
    {
        var file = view != null && files.SelectedIndex >= 0 && files.SelectedIndex < view.Files.Count ? view.Files[files.SelectedIndex] : null;
        // The text box draws a line feed alone as nothing.
        string text = file?.Excerpt.ReplaceLineEndings(Environment.NewLine) ?? "";
        if (excerpt.Text != text) excerpt.Text = text;
    }

    void ShowButtons()
    {
        bool busy = view == null || Busy(view), done = view?.IssueUrl.Length > 0, prepared = view?.Files.Count > 0;
        working.Visible = busy;
        choose.Enabled = review.Enabled = !busy;
        prepare.Visible = !done && !prepared;
        prepare.Enabled = !busy && view!.DeviceId.Length > 0 && (logs.Checked || Chosen(view).Any());
        publish.Visible = startOver.Visible = !done && prepared;
        publish.Enabled = !busy && title.Text.Trim().Length > 0;
        startOver.Enabled = !busy;
        close.Text = done ? L.T("common_done") : L.T("common_cancel");
    }

    static string FileSize(ulong bytes) => bytes switch
    {
        < 1000 => $"{bytes} B", // i18n: unit
        < 1_000_000 => $"{bytes / 1000.0:0.#} KB", // i18n: unit
        _ => $"{bytes / 1_000_000.0:0.#} MB" // i18n: unit
    };
}
