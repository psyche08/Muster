using Muster.App;
using Muster.Windows;
using Group = Muster.App.WorkDisplay.Types.Group;
using Merge = Muster.App.WorkDisplay.Types.Merge;
using Presentation = Muster.App.WorkDisplay.Types.Presentation;

internal static class MergeGroupDialogTests
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static T Field<T>(Form form, string name) where T : Control => (T)form.Controls.Find(name, true).Single();

    // The intents by the time the dialog has closed.
    static List<Intent> Edit(Group group, GroupPreview? answer, Func<bool> confirm, DialogResult result, Action<MergeGroupDialog, List<Intent>> checks)
    {
        var sent = new List<Intent>();
        using var dialog = new MergeGroupDialog(group, answer, sent.Add, confirm) { Opacity = 0 };
        Check(NewSessionDialogTests.Modal(dialog, () => checks(dialog, sent)) == result, $"the dialog did not end with {result}");
        Check(sent[^1].SetWorkDisplay is { Preview: true, Group: null, Rows: null }, "closing drops the draft in Rust");
        return sent;
    }

    static GroupPreview Answer(Intent asked, string example = "", string error = "") =>
        new() { Draft = asked.SetWorkDisplay.Group.Clone(), Example = example, Error = error };

    public static void Run()
    {
        Func<bool> never = () => throw new InvalidOperationException("asked to delete");
        var group = new Group { Id = Merge.GroupB, Name = "Sample checks", Heading = "{name}", DefaultName = "Group B" };

        // Rust answers each draft; only an answer to the present one allows Save.
        var sent = Edit(group, null, never, DialogResult.OK, (dialog, sent) =>
        {
            var name = Field<TextBox>(dialog, "MergeGroupName");
            var heading = Field<TextBox>(dialog, "MergeGroupHeading");
            var presentation = Field<ComboBox>(dialog, "MergeGroupPresentation");
            var example = Field<Label>(dialog, "MergeGroupExample");
            var waiting = Field<ProgressBar>(dialog, "MergeGroupWaiting");
            var save = Field<Button>(dialog, "MergeGroupSave");
            Check(dialog.Text == "Edit group" && name.Text == "Sample checks" && name.PlaceholderText == "Group B" && heading.Text == "{name}" &&
                  presentation.Text == "Use group default", "the group as it is");
            Check(presentation.Items.Cast<object>().Select(item => item.ToString()).SequenceEqual(["Use group default", "Expanded", "Collapsed"]),
                  "a merged group always has a heading, so Direct is not offered");
            Check(sent.Single().SetWorkDisplay is { Preview: true } first && first.Group.Equals(group), "opening asks for an example");
            Check(!save.Enabled && waiting.Visible && !example.Visible, "nothing to save before the answer");
            dialog.Display(Answer(sent[0], "Sample checks"));
            Check(save.Enabled && !waiting.Visible && example.Visible && example.Text == "Sample checks", "Rust's example");
            heading.Text = "{name} {";
            Check(sent.Count == 2 && sent[1].SetWorkDisplay is { Preview: true, Group.Heading: "{name} {" } && !save.Enabled && !example.Visible,
                  "an edit asks again and takes Save away");
            dialog.Display(Answer(sent[0], "Sample checks"));
            Check(!save.Enabled && waiting.Visible && !example.Visible, "a late answer is not about this draft");
            dialog.Display(null);
            Check(!save.Enabled && waiting.Visible, "a frame without an answer");
            dialog.Display(Answer(sent[1], error: "Fixture error"));
            Check(!save.Enabled && example.Visible && example.Text == "Fixture error", "Rust's error is shown and nothing can be saved");
            save.PerformClick();
            dialog.AcceptButton!.PerformClick();
            Check(sent.Count == 2 && dialog.DialogResult == DialogResult.None, "Enter saves nothing either");
            name.Text = "Renamed";
            heading.Text = "";
            presentation.SelectedIndex = 2;
            Check(sent.Count == 5 && sent[4].SetWorkDisplay.Group is { Id: Merge.GroupB, Name: "Renamed", Heading: "", Presentation: Presentation.Collapsed,
                  Inactive: false, DefaultName: "Group B" }, "the whole draft each time");
            dialog.Display(Answer(sent[3], "Renamed (4)"));
            Check(!save.Enabled, "the answer from before the last change");
            dialog.Display(Answer(sent[4], "Renamed (4)"));
            Check(save.Enabled, "the answer to the last change");
            save.PerformClick();
            Check(sent.Count == 6 && sent[5].SetWorkDisplay is { Preview: false, Rows: null } saved && saved.Group.Equals(sent[4].SetWorkDisplay.Group),
                  "Save sends the checked draft");
        });
        Check(sent.Count == 7 && group is { Name: "Sample checks", Heading: "{name}" }, "the projected group itself is not changed");

        // The menus, and a cancelled edit.
        sent = Edit(group, null, never, DialogResult.Cancel, (dialog, sent) =>
        {
            var heading = Field<TextBox>(dialog, "MergeGroupHeading");
            using (var presets = dialog.Presets())
            {
                Check(presets.Items.Cast<ToolStripItem>().Select(item => item.Text).SequenceEqual(["Name and count", "Name only", "Message types", "If / else"]), "the presets");
                string Preset(int index) { presets.Items[index].PerformClick(); return heading.Text; }
                Check(Preset(0) == "" && Preset(1) == "{name}" && Preset(2) == "{types} · {count}" &&
                      Preset(3) == "{if commands}{name} · {commands}{else}{types}{end}", "what they write");
            }
            Check(sent.Count == 5 && sent[4].SetWorkDisplay.Group.Heading == heading.Text, "a preset is an edit like any other");
            heading.Text = "Steps: ";
            using (var insert = dialog.InsertMenu())
            {
                Check(insert.Items.Cast<ToolStripItem>().Select(item => item.Text).SequenceEqual(["{name}", "{types}", "{count}", "{reasoning}", "{updates}",
                      "{commands}", "{searches}", "{reads}", "{tools}", "{completed}"]), "the variables");
                insert.Items[2].PerformClick();
            }
            Check(heading.Text == "Steps: {count}" && heading.SelectionStart == heading.TextLength && dialog.ActiveControl == heading, "typing goes on after the variable");
            Check(Field<Button>(dialog, "MergeGroupDelete").Visible && Field<Button>(dialog, "MergeGroupPresets").AccessibleName == "Presets", "named commands");
            dialog.CancelButton!.PerformClick();
        });
        Check(sent.All(intent => intent.SetWorkDisplay.Preview), "Cancel saves nothing");

        // Deleting asks first, and does not need a valid draft.
        bool agreed = false;
        int asked = 0;
        sent = Edit(group, null, () => { asked++; return agreed; }, DialogResult.OK, (dialog, sent) =>
        {
            var delete = Field<Button>(dialog, "MergeGroupDelete");
            delete.PerformClick();
            Check(asked == 1 && sent.Count == 1 && dialog.DialogResult == DialogResult.None, "a declined Delete sends nothing");
            agreed = true;
            delete.PerformClick();
        });
        Check(asked == 2 && sent.Count == 3 && sent[1].SetWorkDisplay is { Preview: false, Group: { Id: Merge.GroupB, Inactive: true } }, "the group is given back");
        Check(L.T("merge_group_delete_confirm").Contains("keep its messages separate"), "what happens to its members");

        // A free place becomes a new group.
        var free = new Group { Id = Merge.GroupD, DefaultName = "Group D", Inactive = true };
        sent = Edit(free, null, never, DialogResult.Cancel, (dialog, sent) =>
        {
            Check(dialog.Text == "Add group" && dialog.Controls.Find("MergeGroupDelete", true).Length == 0, "a new group cannot be deleted");
            Check(sent.Single().SetWorkDisplay.Group is { Id: Merge.GroupD, Inactive: false, Name: "" }, "the draft is in use");
        });
        Check(sent.Count == 2 && free.Inactive, "a cancelled new group leaves the place free");

        // Rust may have nothing new to say about a draft it still holds.
        var known = new Group(free) { Inactive = false };
        Edit(free, new() { Draft = known, Example = "Group D (4)" }, never, DialogResult.Cancel, (dialog, sent) =>
            Check(Field<Button>(dialog, "MergeGroupSave").Enabled && Field<Label>(dialog, "MergeGroupExample").Text == "Group D (4)", "the projected answer is used"));

        // The smallest dialog still shows its buttons, and the fields scroll.
        Edit(group, null, never, DialogResult.Cancel, (dialog, sent) =>
        {
            dialog.Size = dialog.MinimumSize;
            Application.DoEvents();
            var page = dialog.Controls.OfType<TableLayoutPanel>().Single().Controls.OfType<ChoicesPanel>().Single();
            var room = dialog.RectangleToScreen(dialog.ClientRectangle);
            Check(page.VerticalScroll.Visible && !page.HorizontalScroll.Visible && new[] { "MergeGroupSave", "MergeGroupCancel", "MergeGroupDelete" }
                .Select(name => Field<Button>(dialog, name)).All(button => room.Contains(button.RectangleToScreen(button.ClientRectangle))), "the smallest dialog");
            Field<TextBox>(dialog, "MergeGroupSample").Focus();
            Application.DoEvents();
            Check(page.AutoScrollPosition.Y < 0 && page.DisplayRectangle.Bottom <= page.ClientSize.Height + dialog.LogicalToDeviceUnits(16),
                  $"text below the last stop: {page.DisplayRectangle}");
        });
        Console.WriteLine("Passed the merge group editor: drafts, late answers, presets, variables, Save and Delete.");
    }
}
