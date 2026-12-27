using Muster.App;
using Group = Muster.App.WorkDisplay.Types.Group;
using Merge = Muster.App.WorkDisplay.Types.Merge;
using Presentation = Muster.App.WorkDisplay.Types.Presentation;
using Rows = Muster.App.WorkDisplay.Types.Rows;
using Style = Muster.App.WorkDisplay.Types.Style;

namespace Muster.Windows;

// How much of a running and of a finished turn conversations show, how each
// type of message starts, and which steps share a heading (ADR 0010). Rust
// keeps the choices and applies them; this only shows and sends them.
internal sealed class WorkDisplaySettings : TableLayoutPanel
{
    sealed record Choice(Enum Value, string Label)
    {
        public override string ToString() => Label;
    }

    // One group of the list: its name, how its heading reads, and Edit.
    sealed record GroupRow(SettingRow Row, Label Format, Button Edit);

    static readonly Font HeadingFont = new(WorkspaceStyle.BodyFont, FontStyle.Bold);

    // The last projection, with what was chosen since. Rust drops an edit that
    // leaves one of the rows out, so each edit sends all of them, and a second
    // one before Rust's answer must not take the first back.
    WorkDisplay? shown;
    readonly List<Action> pickers = new();
    readonly List<GroupRow> groupRows = new();
    readonly TableLayoutPanel messages, merging, headings, groups = Table("MergeGroups");
    readonly CheckBox expanded = new() { Name = "MergeExpanded", Text = L.T("merge_expanded"), AutoSize = true };
    readonly Button add = new() { Name = "MergeGroupAdd", Text = L.T("merge_group_add"), AutoSize = true };
    bool rendering;

    public event Action<Intent>? Intent;
    // The person wants to edit this group, or to fill this free place.
    public event Action<Group>? EditGroup;

    public WorkDisplaySettings()
    {
        Name = "WorkDisplaySettings";
        Setup(this);
        Dock = DockStyle.Top;
        Add(this, Turn("WorkingStyle", L.T("work_display_working"), completed: false, [
            new(Style.LatestStep, L.T("work_display_latest_step")), new(Style.Issues, L.T("work_display_issues")),
            new(Style.StepList, L.T("work_display_step_list")), .. Shared()]));
        Add(this, Turn("WorkedStyle", L.T("work_display_worked"), completed: true, [
            new(Style.OneLine, L.T("work_display_one_line")), new(Style.Issues, L.T("work_display_issue_history")),
            new(Style.ChangesAndChecks, L.T("work_display_changes_checks")), .. Shared()]));
        Add(this, Note(L.T("work_display_note")));

        messages = Section("MessageDisplay", L.T("message_display"),
            Message("Prompts", L.T("message_display_prompts"), rows => rows.Prompts, (rows, value) => rows.Prompts = value),
            Message("Replies", L.T("message_display_replies"), rows => rows.Replies, (rows, value) => rows.Replies = value),
            Message("Reasoning", L.T("message_display_reasoning"), rows => rows.Reasoning, (rows, value) => rows.Reasoning = value),
            Message("Commands", L.T("message_display_commands"), rows => rows.Commands, (rows, value) => rows.Commands = value),
            Message("Searches", L.T("message_display_searches"), rows => rows.Searches, (rows, value) => rows.Searches = value),
            Message("Reads", L.T("message_display_reads"), rows => rows.Reads, (rows, value) => rows.Reads = value),
            Message("Tools", L.T("message_display_tools"), rows => rows.Tools, (rows, value) => rows.Tools = value),
            Note(L.T("message_display_note")));

        merging = Section("MergeMessages", L.T("merge_messages"),
            Merged("Reasoning", L.T("message_display_reasoning"), tool: false, rows => rows.Reasoning, (rows, value) => rows.Reasoning = value),
            Merged("Updates", L.T("merge_updates"), tool: false, rows => rows.Updates, (rows, value) => rows.Updates = value),
            Merged("Commands", L.T("message_display_commands"), tool: true, rows => rows.Commands, (rows, value) => rows.Commands = value),
            Merged("Searches", L.T("message_display_searches"), tool: true, rows => rows.Searches, (rows, value) => rows.Searches = value),
            Merged("Reads", L.T("message_display_reads"), tool: true, rows => rows.Reads, (rows, value) => rows.Reads = value),
            Merged("Tools", L.T("message_display_tools"), tool: true, rows => rows.Tools, (rows, value) => rows.Tools = value),
            expanded, Note(L.T("merge_note")));
        expanded.Margin = new Padding(0, LogicalToDeviceUnits(2), 0, LogicalToDeviceUnits(4));
        expanded.CheckedChanged += (_, _) => { if (!rendering) Change(rows => rows.Merging.Expanded = expanded.Checked); };

        WorkspaceStyle.StyleButton(add);
        add.Margin = new Padding(0, LogicalToDeviceUnits(2), 0, LogicalToDeviceUnits(4));
        add.Click += (_, _) => { if (shown?.Groups.FirstOrDefault(group => group.Inactive) is {} free) EditGroup?.Invoke(free.Clone()); };
        headings = Section("MergeGroupHeadings", L.T("merge_group_headings"), Note(L.T("merge_group_headings_note")), groups, add);
        Render();
    }

    static Choice[] Shared() => [new(Style.ShowAll, L.T("work_display_show_all")),
        new(Style.CollapseCommands, L.T("work_display_collapse")), new(Style.FinalOnly, L.T("work_display_final"))];

    static Choice[] Presentations() => [new(Presentation.Direct, L.T("message_display_direct")),
        new(Presentation.Expanded, L.T("message_display_expanded")), new(Presentation.Collapsed, L.T("message_display_collapsed"))];

    static TableLayoutPanel Table(string name)
    {
        var table = new TableLayoutPanel { Name = name };
        Setup(table);
        return table;
    }

    static void Setup(TableLayoutPanel table)
    {
        table.Dock = DockStyle.Fill;
        table.AutoSize = true;
        table.Margin = Padding.Empty;
        table.ColumnCount = 1;
        table.RowCount = 0;
        table.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
    }

    static void Add(TableLayoutPanel table, Control control)
    {
        table.RowStyles.Add(new RowStyle(SizeType.AutoSize));
        table.Controls.Add(control, 0, table.RowCount++);
    }

    Label Note(string text) => new() { Text = text, AutoSize = true, ForeColor = WorkspaceStyle.Muted, Margin = Padding.Empty,
        Padding = new Padding(0, 0, 0, LogicalToDeviceUnits(8)) };

    // Two sections have a picker for the same types; the group's name tells
    // which one a screen reader is in.
    TableLayoutPanel Section(string name, string title, params Control[] rows)
    {
        var section = Table(name);
        section.AccessibleName = title;
        section.AccessibleRole = AccessibleRole.Grouping;
        Add(section, new Label { Text = title, AutoSize = true, Font = HeadingFont, Margin = Padding.Empty,
            Padding = new Padding(0, LogicalToDeviceUnits(8), 0, LogicalToDeviceUnits(6)) });
        foreach (var row in rows) Add(section, row);
        Add(this, section);
        return section;
    }

    SettingRow Turn(string name, string label, bool completed, Choice[] choices) => Pick(name, label,
        view => completed ? view.Worked : view.Working,
        value =>
        {
            var style = (Style)value;
            if (completed) shown!.Worked = style;
            else shown!.Working = style;
            Intent?.Invoke(new() { SetWorkDisplay = new() { Completed = completed, Style = style } });
        }, () => choices);

    SettingRow Message(string name, string label, Func<Rows, Presentation> read, Action<Rows, Presentation> write) =>
        Pick(name + "Presentation", label, view => view.Rows is {} rows ? read(rows) : null,
            value => Change(rows => write(rows, (Presentation)value)), Presentations);

    // Rust refuses "Same type" where every step is a message of its own.
    SettingRow Merged(string name, string label, bool tool, Func<WorkDisplay.Types.Merging, Merge> read, Action<WorkDisplay.Types.Merging, Merge> write) =>
        Pick(name + "Merge", label, view => view.Rows?.Merging is {} merging ? read(merging) : null,
            value => Change(rows => write(rows.Merging, (Merge)value)),
            () => [new(Merge.Separate, L.T("merge_separate")), .. tool ? [new Choice(Merge.SameType, L.T("merge_same_type"))] : Array.Empty<Choice>(),
                .. shown?.Groups.Where(group => !group.Inactive).Select(group => new Choice(group.Id, Title(group))) ?? []]);

    static string Title(Group group) => group.Name.Length > 0 ? group.Name : group.DefaultName;

    SettingRow Pick(string name, string label, Func<WorkDisplay, Enum?> read, Action<Enum> choose, Func<Choice[]> offer)
    {
        var picker = new SettingPicker { Name = name, AccessibleName = label };
        picker.Chosen += () =>
        {
            if (!rendering && shown != null && picker.SelectedItem is Choice choice && !choice.Value.Equals(read(shown))) choose(choice.Value);
        };
        // What arrived under the open list. The choice made in it may come after this event.
        picker.DropDownClosed += (_, _) => { if (IsHandleCreated) BeginInvoke(Render); };
        pickers.Add(() =>
        {
            // An open list keeps its choices and the row the person is on.
            if (picker.DroppedDown) return;
            var choices = offer();
            if (!picker.Items.Cast<Choice>().SequenceEqual(choices))
            {
                picker.Items.Clear();
                picker.Items.AddRange(choices);
            }
            var value = shown == null ? null : read(shown);
            picker.SelectedItem = choices.FirstOrDefault(choice => choice.Value.Equals(value));
        });
        return new(label, picker);
    }

    void Change(Action<Rows> change)
    {
        if (shown?.Rows == null) return;
        change(shown.Rows);
        Intent?.Invoke(new() { SetWorkDisplay = new() { Rows = shown.Rows.Clone() } });
    }

    public void Display(WorkDisplay view)
    {
        shown = view.Clone();
        Render();
    }

    void Render()
    {
        rendering = true;
        try
        {
            foreach (var picker in pickers) picker();
            messages.Visible = shown?.Rows != null;
            merging.Visible = headings.Visible = shown?.Rows?.Merging != null;
            expanded.Checked = shown?.Rows?.Merging?.Expanded == true;
        }
        finally { rendering = false; }
        var places = shown?.Groups.ToArray() ?? [];
        while (groupRows.Count < places.Length) AddGroupRow();
        for (int i = 0; i < groupRows.Count; i++)
        {
            var (row, format, edit) = groupRows[i];
            row.Visible = i < places.Length && !places[i].Inactive;
            if (i >= places.Length) continue;
            string title = Title(places[i]);
            row.Rename(title);
            format.Text = places[i].Heading switch { "" => L.T("merge_group_name_count"), "{name}" => L.T("merge_group_name_only"), var own => own };
            edit.AccessibleName = L.F("merge_group_edit_named", title);
            edit.AccessibleDescription = format.Text;
        }
        add.Visible = places.Any(group => group.Inactive);
    }

    // Rows stay with their place in Rust's list, so the keyboard keeps its
    // button when a group is renamed, added or deleted.
    void AddGroupRow()
    {
        int index = groupRows.Count;
        var format = new Label { Name = $"MergeGroupFormat{index + 1}", Dock = DockStyle.Fill, AutoEllipsis = true, UseMnemonic = false,
            TextAlign = ContentAlignment.MiddleLeft, ForeColor = WorkspaceStyle.Muted, Margin = Padding.Empty };
        var edit = new Button { Name = $"MergeGroupEdit{index + 1}", Text = L.T("merge_group_edit_button"), AutoSize = true };
        WorkspaceStyle.StyleButton(edit);
        edit.Click += (_, _) => EditGroup?.Invoke(shown!.Groups[index].Clone());
        var line = Table($"MergeGroup{index + 1}");
        line.ColumnCount = 2;
        line.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        line.RowCount = 1;
        line.RowStyles.Add(new RowStyle(SizeType.AutoSize));
        line.Controls.Add(format, 0, 0);
        line.Controls.Add(edit, 1, 0);
        // The row places it.
        line.Dock = DockStyle.None;
        line.AutoSize = false;
        var row = new SettingRow("", line);
        groupRows.Add(new(row, format, edit));
        Add(groups, row);
    }
}
