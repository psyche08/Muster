using Muster.App;

namespace Muster.Windows;

internal sealed class RunHistoryDialog : Form
{
    sealed record Choice(string Id, string Label)
    {
        public override string ToString() => Label;
    }

    readonly ComboBox runs = new() { Name = "Runs", AccessibleName = L.T("run_recent_runs"),
        Dock = DockStyle.Top, DropDownStyle = ComboBoxStyle.DropDownList };
    readonly TextBox details = new() { Name = "RunDetails", AccessibleName = L.T("run_execution_result"),
        Dock = DockStyle.Fill, Multiline = true, ReadOnly = true, ScrollBars = ScrollBars.Both, WordWrap = false };
    readonly Button returnResult = new() { Name = "ReturnResult", AutoSize = true, Text = L.T("run_return_result") };
    readonly string device, session;
    ChatView? current;

    public RunHistoryDialog(ChatView chat, Action<Intent> send)
    {
        device = chat.DeviceId;
        session = chat.Session.Id;
        Text = L.T("run_recent_runs");
        AutoScaleDimensions = new SizeF(96, 96);
        AutoScaleMode = AutoScaleMode.Dpi;
        MinimumSize = new(330, 220);
        Padding = new(12);
        StartPosition = FormStartPosition.CenterParent;
        ShowInTaskbar = false;
        var close = new Button { AutoSize = true, Text = L.T("common_close"), DialogResult = DialogResult.Cancel };
        var buttons = new FlowLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true,
            FlowDirection = FlowDirection.RightToLeft };
        buttons.Controls.Add(close);
        buttons.Controls.Add(returnResult);
        Controls.Add(details);
        Controls.Add(runs);
        Controls.Add(buttons);
        CancelButton = close;
        runs.SelectedIndexChanged += (_, _) => ShowSelection();
        returnResult.Click += (_, _) =>
        {
            if (Selected() is { CanReturn: true } selection)
                send(new() { CodeAction = new() { Action = CodeAction.Types.Action.Return, Id = selection.Run.Id } });
        };
        Display(chat);
    }

    protected override void OnLoad(EventArgs e)
    {
        base.OnLoad(e);
        var area = System.Windows.Forms.Screen.FromControl(Owner ?? this).WorkingArea;
        var preferred = SizeFromClientSize(LogicalToDeviceUnits(new Size(640, 430)));
        Size = new Size(Math.Min(area.Width, preferred.Width), Math.Min(area.Height, preferred.Height));
        if (Owner != null) CenterToParent();
    }

    CodeRunView? Selected() => runs.SelectedItem is Choice choice
        ? current?.CodeRuns.FirstOrDefault(item => item.Run?.Id == choice.Id) : null;

    public void Display(ChatView? chat)
    {
        if (chat?.Session?.Id != session || chat.DeviceId != device)
        {
            current = null;
            Close();
            return;
        }
        if (current != null && current.CodeRuns.Equals(chat.CodeRuns) && current.CodeError == chat.CodeError) return;
        bool first = current == null;
        var selected = (runs.SelectedItem as Choice)?.Id;
        current = chat;
        var choices = chat.CodeRuns.Where(item => item.Run != null).Select(item =>
        {
            var run = item.Run;
            var line = run.Code.Split('\n', 2)[0].Trim();
            return new Choice(run.Id, $"{run.State} — {line}");
        }).ToArray();
        if (!runs.Items.Cast<Choice>().SequenceEqual(choices))
        {
            runs.BeginUpdate();
            runs.Items.Clear();
            runs.Items.AddRange(choices);
            runs.SelectedIndex = first && choices.Length > 0 ? 0 : Array.FindIndex(choices, c => c.Id == selected);
            runs.EndUpdate();
        }
        ShowSelection();
    }

    void ShowSelection()
    {
        var item = Selected();
        var lines = new List<string>();
        if (current?.CodeError is { Length: > 0 } error) lines.Add(error);
        if (item?.Run is {} run)
        {
            lines.Add(L.F("run_execution", run.State));
            if (item.Delivery.Length > 0) lines.Add(L.F("run_delivery", item.Delivery));
            if (item.Error.Length > 0) lines.Add(item.Error);
            if (run.ExitKnown) lines.Add(L.F("run_exit_code", run.ExitCode));
            if (run.Cwd.Length > 0) lines.Add(L.F("run_directory", run.Cwd));
            if (run.Language.Length > 0) lines.Add(L.F("run_language", run.Language));
            lines.Add("");
            lines.Add(L.T("run_command"));
            lines.Add(run.Code);
            lines.Add("");
            lines.Add(run.Truncated ? L.T("run_output_truncated") : L.T("transcript_output"));
            lines.Add(run.Output.Length > 0 ? run.Output : L.T("run_no_output"));
        }
        else lines.Add(L.T("run_select"));
        string value = string.Join(Environment.NewLine, lines).ReplaceLineEndings(Environment.NewLine);
        if (value != details.Text) details.Text = value;
        returnResult.Visible = item?.CanReturn == true;
    }
}
