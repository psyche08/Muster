using System.Windows.Forms.Automation;
using Muster.App;
using Group = Muster.App.WorkDisplay.Types.Group;
using Presentation = Muster.App.WorkDisplay.Types.Presentation;

namespace Muster.Windows;

// The name, heading and first state of one group of merged steps (ADR 0010).
// Rust owns the heading's syntax: every edit goes there as a draft, and its
// answer is the example or the error shown here. Only an answer to the draft
// as it stands allows Save; until then nothing is stored.
internal sealed class MergeGroupDialog : Form
{
    sealed record Choice(Presentation Value, string Label)
    {
        public override string ToString() => Label;
    }

    static readonly string[] Variables = ["name", "types", "count", "reasoning", "updates", "commands", "searches", "reads", "tools", "completed"];

    readonly Action<Intent> send;
    readonly Func<bool> confirmDelete;
    readonly Group draft;
    readonly TextBox name = new() { Name = "MergeGroupName", AccessibleName = L.T("merge_group_name"), Dock = DockStyle.Fill },
        heading = new() { Name = "MergeGroupHeading", AccessibleName = L.T("merge_group_format"), Dock = DockStyle.Fill,
            PlaceholderText = L.T("merge_group_name_count"), Multiline = true, ScrollBars = ScrollBars.Vertical, Height = 62,
            Font = new Font("Consolas", WorkspaceStyle.BodyFont.SizeInPoints) }; // i18n: font name
    readonly SettingPicker presentation = new() { Name = "MergeGroupPresentation", AccessibleName = L.T("merge_group_initial"), Dock = DockStyle.Fill };
    readonly Label example = new() { Name = "MergeGroupExample", AutoSize = true, UseMnemonic = false, Visible = false,
        LiveSetting = AutomationLiveSetting.Polite };
    readonly ProgressBar waiting = new() { Name = "MergeGroupWaiting", AccessibleName = L.T("merge_group_checking"),
        Style = ProgressBarStyle.Marquee, Width = 90, Height = 18 };
    readonly Button presets = Command("MergeGroupPresets", L.T("merge_group_presets")), insert = Command("MergeGroupInsert", L.T("merge_group_insert")),
        save = Command("MergeGroupSave", L.T("common_save")), cancel = Command("MergeGroupCancel", L.T("common_cancel")),
        delete = Command("MergeGroupDelete", L.T("merge_group_delete"));
    GroupPreview? answer;

    static Button Command(string name, string text) => new() { Name = name, Text = text, AutoSize = true,
        AutoSizeMode = AutoSizeMode.GrowAndShrink, Padding = new Padding(4, 1, 4, 1) };
    static Label Caption(string text) => new() { Text = text, AutoSize = true, Margin = new Padding(3, 8, 3, 2) };
    static Label Note(string text) => new() { Text = text, AutoSize = true, ForeColor = WorkspaceStyle.Muted, Margin = new Padding(3, 2, 3, 4) };

    // `group` is one of Rust's places; an inactive one becomes a new group.
    public MergeGroupDialog(Group group, GroupPreview? answer, Action<Intent> send, Func<bool>? confirmDelete = null)
    {
        this.answer = answer;
        this.send = send;
        this.confirmDelete = confirmDelete ?? (() => MessageBox.Show(this, L.T("merge_group_delete_confirm"), L.T("merge_group_delete"),
            MessageBoxButtons.OKCancel, MessageBoxIcon.Warning, MessageBoxDefaultButton.Button2) == DialogResult.OK);
        draft = group.Clone();
        draft.Inactive = false;
        SuspendLayout();
        Text = group.Inactive ? L.T("merge_group_add") : L.T("merge_group_edit");
        StartPosition = FormStartPosition.CenterParent;
        MinimizeBox = false;
        ShowInTaskbar = false;
        AutoScaleDimensions = new SizeF(96, 96);
        AutoScaleMode = AutoScaleMode.Dpi;
        ClientSize = new Size(520, 640);
        MinimumSize = new Size(400, 300);
        Padding = new Padding(12);

        name.PlaceholderText = draft.DefaultName;
        name.Text = draft.Name;
        heading.Text = draft.Heading;
        Choice[] states = [new(Presentation.Unspecified, L.T("merge_group_default")), new(Presentation.Expanded, L.T("message_display_expanded")),
            new(Presentation.Collapsed, L.T("message_display_collapsed"))];
        presentation.Items.AddRange(states);
        presentation.SelectedItem = states.FirstOrDefault(state => state.Value == draft.Presentation);
        foreach (var menu in new[] { presets, insert })
        {
            menu.AccessibleName = menu.Text;
            menu.Text += "  ▾";
        }

        var tools = new FlowLayoutPanel { AutoSize = true, Margin = Padding.Empty, Dock = DockStyle.Fill };
        tools.Controls.AddRange([presets, insert]);
        // As high as one line of the answer, so that waiting moves nothing.
        var result = new TableLayoutPanel { AutoSize = true, ColumnCount = 1, Margin = Padding.Empty, Dock = DockStyle.Fill, MinimumSize = new Size(0, 26) };
        result.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        result.Controls.Add(waiting, 0, 0);
        result.Controls.Add(example, 0, 1);
        var sample = new TextBox { Name = "MergeGroupSample", AccessibleName = L.T("merge_group_conditions"), Dock = DockStyle.Fill, ReadOnly = true,
            Font = heading.Font, Text = "{if commands > 1}{commands} × {name}{else}{types}{end}" }; // i18n: heading syntax
        var page = new ChoicesPanel(Caption(name.AccessibleName!), name, Caption(presentation.AccessibleName!), presentation,
            Caption(heading.AccessibleName!), heading, tools, Note(L.T("merge_group_format_note")),
            Caption(L.T("merge_group_preview")), result, Note(L.T("merge_group_preview_note")),
            Caption(L.T("merge_group_conditions")), Note(L.T("merge_group_conditions_note")), Note(L.T("merge_group_completed_note")), sample)
            { AutoSize = false, Dock = DockStyle.Fill, Margin = Padding.Empty, Visible = true };
        var buttons = new TableLayoutPanel { AutoSize = true, Dock = DockStyle.Fill, ColumnCount = 3, RowCount = 1, Margin = new Padding(0, 8, 0, 0) };
        buttons.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        buttons.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        buttons.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        buttons.Controls.Add(save, 1, 0);
        buttons.Controls.Add(cancel, 2, 0);
        if (!group.Inactive) buttons.Controls.Add(delete, 0, 0);
        var layout = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 1, RowCount = 2 };
        layout.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        layout.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
        layout.RowStyles.Add(new RowStyle(SizeType.AutoSize));
        layout.Controls.Add(page, 0, 0);
        layout.Controls.Add(buttons, 0, 1);
        Controls.Add(layout);
        cancel.DialogResult = DialogResult.Cancel;
        AcceptButton = save;
        CancelButton = cancel;

        name.TextChanged += (_, _) => Edit(() => draft.Name = name.Text);
        heading.TextChanged += (_, _) => Edit(() => draft.Heading = heading.Text);
        presentation.SelectedIndexChanged += (_, _) =>
        {
            if (presentation.SelectedItem is Choice state) Edit(() => draft.Presentation = state.Value);
        };
        presets.Click += (_, _) => Presets().ShowBelow(presets);
        insert.Click += (_, _) => InsertMenu().ShowBelow(insert);
        save.Click += (_, _) => Finish(draft.Clone());
        delete.Click += (_, _) =>
        {
            if (!this.confirmDelete()) return;
            var deleted = draft.Clone();
            deleted.Inactive = true;
            Finish(deleted);
        };
        // Drops the draft that Rust holds for the example.
        FormClosed += (_, _) => send(new() { SetWorkDisplay = new() { Preview = true } });
        Disposed += (_, _) => heading.Font.Dispose();
        ShowAnswer();
        ResumeLayout(true);
    }

    protected override void OnLoad(EventArgs e)
    {
        base.OnLoad(e);
        var area = System.Windows.Forms.Screen.FromControl(Owner ?? this).WorkingArea;
        Size = new Size(Math.Min(area.Width, Width), Math.Min(area.Height, Height));
        if (Owner != null) CenterToParent();
        Ask();
    }

    internal ContextMenuStrip Presets()
    {
        var menu = new ContextMenuStrip();
        void Preset(string label, string format) => menu.Items.Add(label, null, (_, _) => Write(format));
        Preset(L.T("merge_group_name_count"), "");
        Preset(L.T("merge_group_name_only"), "{name}");
        Preset(L.T("merge_group_types"), "{types} · {count}");
        Preset(L.T("merge_group_if_else"), "{if commands}{name} · {commands}{else}{types}{end}"); // i18n: heading syntax
        return menu;
    }

    internal ContextMenuStrip InsertMenu()
    {
        var menu = new ContextMenuStrip();
        foreach (string variable in Variables.Select(variable => "{" + variable + "}"))
            menu.Items.Add(variable, null, (_, _) => Write(heading.Text + variable));
        return menu;
    }

    // Typing goes on behind what a menu wrote.
    void Write(string format)
    {
        heading.Text = format;
        heading.Select(heading.TextLength, 0);
        heading.Focus();
    }

    void Edit(Action change)
    {
        change();
        ShowAnswer();
        Ask();
    }

    void Ask() => send(new() { SetWorkDisplay = new() { Group = draft.Clone(), Preview = true } });

    void Finish(Group group)
    {
        send(new() { SetWorkDisplay = new() { Group = group } });
        DialogResult = DialogResult.OK;
    }

    public void Display(GroupPreview? next)
    {
        answer = next;
        ShowAnswer();
    }

    void ShowAnswer()
    {
        // An answer to an earlier keystroke says nothing about this draft.
        var current = answer?.Draft is {} asked && asked.Equals(draft) ? answer : null;
        waiting.Visible = current == null;
        example.Visible = current != null;
        example.ForeColor = current?.Error.Length > 0 ? WorkspaceStyle.Attention : WorkspaceStyle.Ink;
        example.Text = current == null ? "" : current.Error.Length > 0 ? current.Error : current.Example;
        save.Enabled = current is { Error.Length: 0 };
    }
}
