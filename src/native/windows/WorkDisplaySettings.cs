using Muster.App;
using Style = Muster.App.WorkDisplay.Types.Style;

namespace Muster.Windows;

// How much of a running and of a finished turn conversations show (ADR 0010).
// Rust keeps the choice and applies it; this only shows and sends it.
internal sealed class WorkDisplaySettings : TableLayoutPanel
{
    sealed record Choice(Style Style, string Label)
    {
        public override string ToString() => Label;
    }

    readonly ComboBox working = Picker("WorkingStyle", L.T("work_display_working")), worked = Picker("WorkedStyle", L.T("work_display_worked"));
    bool rendering;

    public event Action<Intent>? Intent;

    static ComboBox Picker(string name, string label) => new()
        { Name = name, AccessibleName = label, DropDownStyle = ComboBoxStyle.DropDownList };

    public WorkDisplaySettings()
    {
        Name = "WorkDisplaySettings";
        Dock = DockStyle.Top;
        AutoSize = true;
        Visible = false;
        ColumnCount = 2;
        Padding = new Padding(0, 0, 0, LogicalToDeviceUnits(8));
        ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        Add(working, completed: false, [
            new(Style.LatestStep, L.T("work_display_latest_step")), new(Style.Issues, L.T("work_display_issues")),
            new(Style.StepList, L.T("work_display_step_list")), .. Shared()]);
        Add(worked, completed: true, [
            new(Style.OneLine, L.T("work_display_one_line")), new(Style.Issues, L.T("work_display_issue_history")),
            new(Style.ChangesAndChecks, L.T("work_display_changes_checks")), .. Shared()]);
    }

    static Choice[] Shared() => [new(Style.ShowAll, L.T("work_display_show_all")),
        new(Style.CollapseCommands, L.T("work_display_collapse")), new(Style.FinalOnly, L.T("work_display_final"))];

    void Add(ComboBox picker, bool completed, Choice[] choices)
    {
        int row = RowCount++;
        RowStyles.Add(new RowStyle(SizeType.AutoSize));
        picker.Width = LogicalToDeviceUnits(240);
        picker.Items.AddRange(choices);
        picker.SelectedIndexChanged += (_, _) =>
        {
            if (!rendering && picker.SelectedItem is Choice choice)
                Intent?.Invoke(new() { SetWorkDisplay = new() { Completed = completed, Style = choice.Style } });
        };
        Controls.Add(new Label { Text = picker.AccessibleName, AutoSize = true, Anchor = AnchorStyles.Left }, 0, row);
        Controls.Add(picker, 1, row);
    }

    public void Display(WorkDisplay view)
    {
        rendering = true;
        try
        {
            Select(working, view.Working);
            Select(worked, view.Worked);
        }
        finally { rendering = false; }
        static void Select(ComboBox picker, Style style)
        {
            // An open list keeps the row the person is on.
            if (!picker.DroppedDown) picker.SelectedItem = picker.Items.Cast<Choice>().FirstOrDefault(choice => choice.Style == style);
        }
    }
}
