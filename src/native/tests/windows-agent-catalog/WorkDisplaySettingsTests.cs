using System.Runtime.InteropServices;
using Muster.App;
using Muster.Windows;
using Group = Muster.App.WorkDisplay.Types.Group;
using Merge = Muster.App.WorkDisplay.Types.Merge;
using Presentation = Muster.App.WorkDisplay.Types.Presentation;
using Style = Muster.App.WorkDisplay.Types.Style;

internal static class WorkDisplaySettingsTests
{
    [DllImport("user32.dll", EntryPoint = "SendMessageW")]
    static extern nint SendMessage(nint window, int message, nint wParam, nint lParam);

    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static IEnumerable<Control> All(Control root) => root.Controls.Cast<Control>().SelectMany(child => All(child).Prepend(child));

    // What Rust projects until a reader changes it.
    internal static WorkDisplay Projected() => new()
    {
        Rows = new()
        {
            Prompts = Presentation.Direct, Replies = Presentation.Direct, Reasoning = Presentation.Direct, Commands = Presentation.Collapsed,
            Searches = Presentation.Collapsed, Reads = Presentation.Expanded, Tools = Presentation.Collapsed,
            Merging = new() { Commands = Merge.SameType, Searches = Merge.SameType, Reads = Merge.SameType, Tools = Merge.SameType }
        },
        Groups = { "ABCDEF".Select((letter, index) => new Group { Id = Merge.GroupA + index, DefaultName = "Group " + letter, Inactive = index > 2 }) }
    };

    public static void Run()
    {
        using var form = new Form { ShowInTaskbar = false, Opacity = 0, StartPosition = FormStartPosition.Manual, Location = new(-20000, -20000) };
        var settings = new WorkDisplaySettings();
        var page = new ChoicesPanel(settings) { Visible = true, AutoSize = false, Dock = DockStyle.Fill };
        var sent = new List<Intent>();
        settings.Intent += sent.Add;
        form.ClientSize = form.LogicalToDeviceUnits(new Size(640, 1200));
        form.Controls.Add(page);
        form.Show();
        ComboBox Picker(string name) => (ComboBox)settings.Controls.Find(name, true).Single();
        Control Part(string name) => settings.Controls.Find(name, true).Single();
        var working = Picker("WorkingStyle");
        var worked = Picker("WorkedStyle");
        string[] Options(ComboBox box) => box.Items.Cast<object>().Select(item => item.ToString()!).ToArray();
        void Choose(ComboBox box, string option) => box.SelectedIndex = Array.IndexOf(Options(box), option);
        Check(Options(working).SequenceEqual(["Latest step only", "Issues only", "Step list", "Show all steps", "By message type", "Final output only"]),
              "the choices for a running turn");
        Check(Options(worked).SequenceEqual(["One-line summary", "Issue history", "Changes and checks", "Show all steps", "By message type", "Final output only"]),
              "the choices for a finished turn");
        Check(working.AccessibleName == "Working" && worked.AccessibleName == "Worked", "named pickers");
        Check(working.SelectedIndex == -1 && sent.Count == 0, "nothing is known before Rust says so");
        var view = new WorkDisplay { Working = Style.LatestStep, Worked = Style.OneLine };
        settings.Display(view);
        Check(working.Text == "Latest step only" && worked.Text == "One-line summary" && sent.Count == 0, "showing the projection sends nothing");
        Check(!Part("MessageDisplay").Visible && !Part("MergeMessages").Visible && !Part("MergeGroupHeadings").Visible,
              "no choices for the messages without a projection of them");
        working.SelectedIndex = 2;
        Check(sent.Count == 1 && sent[0].SetWorkDisplay is { Completed: false, Style: Style.StepList }, "a running turn's choice");
        worked.SelectedIndex = 1;
        Check(sent.Count == 2 && sent[1].SetWorkDisplay is { Completed: true, Style: Style.Issues }, "a finished turn's choice");
        settings.Display(view);
        Check(working.Text == "Latest step only" && worked.Text == "One-line summary" && sent.Count == 2, "Rust's answer decides what is shown");
        Choose(working, "By message type");
        Check(sent[^1].SetWorkDisplay is { Completed: false, Style: Style.CollapseCommands, Rows: null, Group: null, Preview: false },
              "by message type is a turn's style, not an edit of the rows");
        view = new WorkDisplay { Working = Style.CollapseCommands, Worked = Style.FinalOnly };
        settings.Display(view);
        Check(working.Text == "By message type" && worked.Text == "Final output only" && sent.Count == 3, "a new projection");
        Console.WriteLine("Passed the Working and Worked appearance choices.");

        // How each type of message starts.
        view = Projected();
        sent.Clear();
        settings.Display(view);
        Application.DoEvents();
        string[] types = ["Prompts", "Replies", "Reasoning", "Commands", "Searches", "Reads", "Tools"];
        string Shown(string suffix, params string[] names) => string.Join(", ", names.Select(name => Picker(name + suffix).Text));
        Check(Part("MessageDisplay").Visible && Shown("Presentation", types) == "Direct, Direct, Direct, Collapsed, Collapsed, Expanded, Collapsed" &&
              types.All(name => Options(Picker(name + "Presentation")).SequenceEqual(["Direct", "Expanded", "Collapsed"])) && sent.Count == 0,
              "the seven types with their projected state");
        Choose(Picker("SearchesPresentation"), "Direct");
        var expected = view.Rows.Clone();
        expected.Searches = Presentation.Direct;
        Check(sent.Single().SetWorkDisplay is { Group: null, Preview: false } edit && edit.Rows.Equals(expected), "all rows go out with the one change");
        Choose(Picker("ReadsPresentation"), "Collapsed");
        expected.Reads = Presentation.Collapsed;
        Check(sent.Count == 2 && sent[1].SetWorkDisplay.Rows.Equals(expected) && sent[0].SetWorkDisplay.Rows.Reads == Presentation.Expanded,
              "a second change before the answer keeps the first");
        Check(view.Equals(Projected()), "the projection itself is not changed");
        settings.Display(view);
        Check(Picker("SearchesPresentation").Text == "Collapsed" && Picker("ReadsPresentation").Text == "Expanded" && sent.Count == 2,
              "a refused change goes back");

        // Which steps share a heading.
        string[] merged = ["Reasoning", "Updates", "Commands", "Searches", "Reads", "Tools"];
        Check(Shown("Merge", merged) == "Keep separate, Keep separate, Same type, Same type, Same type, Same type", "the six merged types");
        Check(merged[..2].All(name => Options(Picker(name + "Merge")).SequenceEqual(["Keep separate", "Group A", "Group B", "Group C"])) &&
              merged[2..].All(name => Options(Picker(name + "Merge")).SequenceEqual(["Keep separate", "Same type", "Group A", "Group B", "Group C"])),
              "what Rust refuses is not offered: the same type for reasoning and updates, and a group that is not in use");
        Choose(Picker("CommandsMerge"), "Group B");
        expected = view.Rows.Clone();
        expected.Merging.Commands = Merge.GroupB;
        Check(sent.Count == 3 && sent[2].SetWorkDisplay.Rows.Equals(expected), "a type joins a group");
        view.Rows = expected.Clone();
        view.Groups[1].Name = "Sample checks";
        settings.Display(view);
        Check(Picker("CommandsMerge").Text == "Sample checks" && Options(Picker("ReasoningMerge")).SequenceEqual(["Keep separate", "Group A", "Sample checks", "Group C"]) &&
              sent.Count == 3, "a renamed group keeps its members");
        var expanded = (CheckBox)Part("MergeExpanded");
        Check(expanded.Text == "Open merged groups by default" && !expanded.Checked, "groups start closed");
        expanded.Checked = true;
        expected.Merging.Expanded = true;
        Check(sent.Count == 4 && sent[3].SetWorkDisplay.Rows.Equals(expected), "groups start open");
        view.Rows = expected.Clone();
        settings.Display(view);
        Check(expanded.Checked && sent.Count == 4, "the projected switch");
        foreach (string section in new[] { "MessageDisplay", "MergeMessages" })
        {
            var names = All(Part(section)).OfType<ComboBox>().Select(picker => picker.AccessibleName ?? "").ToArray();
            Check(Part(section).AccessibleName!.Length > 0 && names.All(name => name.Length > 0) && names.Distinct().Count() == names.Length,
                  $"every choice of {section} has its own name");
        }

        // A view that arrives under an open list.
        var open = Picker("CommandsMerge");
        open.DroppedDown = true;
        Check(open.DroppedDown, "an open list");
        var next = view.Clone();
        next.Groups[1].Name = "Newer name";
        next.Rows.Merging.Reads = Merge.GroupB;
        next.Rows.Merging.Commands = Merge.Separate;
        next.Rows.Prompts = Presentation.Collapsed;
        settings.Display(next);
        Check(open.Text == "Sample checks" && Options(open).Contains("Sample checks") && open.DroppedDown, "the open list stays as it is");
        Check(Picker("ReadsMerge").Text == "Newer name" && Shown("Merge", "Reasoning", "Updates", "Searches", "Tools") ==
              "Keep separate, Keep separate, Same type, Same type" && Shown("Presentation", types) ==
              "Collapsed, Direct, Direct, Collapsed, Collapsed, Expanded, Collapsed", "the closed ones follow and keep a choice");
        open.DroppedDown = false;
        Application.DoEvents();
        Check(open.Text == "Keep separate" && Options(open).Contains("Newer name") && sent.Count == 4, "the list follows once it closes");
        // Walking the open list chooses nothing until it closes on a row.
        void Press(Keys key) { SendMessage(open.Handle, 0x0100, (int)key, 0); Application.DoEvents(); }
        open.Focus();
        open.DroppedDown = true;
        Press(Keys.Down);
        Press(Keys.Down);
        Check(open.DroppedDown && open.Text == "Group A" && sent.Count == 4, $"walking the open list: {open.Text}, {sent.Count}");
        Press(Keys.Escape);
        Check(!open.DroppedDown && open.Text == "Keep separate" && sent.Count == 4, $"Escape: {open.Text}, {sent.Count}");
        open.DroppedDown = true;
        Press(Keys.Down);
        Press(Keys.Enter);
        Check(!open.DroppedDown && open.Text == "Same type" && sent.Count == 5 && sent[4].SetWorkDisplay.Rows.Merging.Commands == Merge.SameType,
              $"Enter: {open.Text}, {sent.Count}");
        sent.RemoveAt(4);
        Console.WriteLine("Passed the message display and merging choices.");

        // The groups.
        var asked = new List<Group>();
        settings.EditGroup += asked.Add;
        view = Projected();
        view.Groups[1].Heading = "{name}";
        view.Groups[2].Name = "Sample checks";
        view.Groups[2].Heading = "{types} · {count}";
        settings.Display(view);
        Application.DoEvents();
        Button Edit(int place) => (Button)Part($"MergeGroupEdit{place}");
        var add = (Button)Part("MergeGroupAdd");
        Check(Enumerable.Range(1, 6).Select(place => Edit(place).Visible).SequenceEqual([true, true, true, false, false, false]), "the groups in use");
        Check(Edit(1).AccessibleName == "Edit Group A" && Edit(3).AccessibleName == "Edit Sample checks" &&
              string.Join(", ", Enumerable.Range(1, 3).Select(place => Part($"MergeGroupFormat{place}").Text)) == "Name and count, Name only, {types} · {count}",
              "each with its heading");
        Edit(3).PerformClick();
        add.PerformClick();
        Check(asked.Count == 2 && asked[0].Equals(view.Groups[2]) && asked[1].Equals(view.Groups[3]) && sent.Count == 4,
              "Edit names its group and Add the first free place; neither changes a setting");
        foreach (var group in view.Groups) group.Inactive = false;
        settings.Display(view);
        Check(!add.Visible && Edit(6).Visible && Edit(6).AccessibleName == "Edit Group F", "no seventh group");
        view.Groups[0].Inactive = true;
        settings.Display(view);
        Check(add.Visible && !Edit(1).Visible && !Options(Picker("ToolsMerge")).Contains("Group A"), "a deleted group frees its place");

        // A small window: the page scrolls, also from a closed picker, and nothing is cut at the side.
        settings.Display(Projected());
        sent.Clear();
        foreach (int width in new[] { 640, 420, 200 })
        {
            form.ClientSize = form.LogicalToDeviceUnits(new Size(width, 240));
            Application.DoEvents();
            Check(page.VerticalScroll.Visible && !page.HorizontalScroll.Visible, $"the page scrolls at {width}");
            var room = page.RectangleToScreen(page.ClientRectangle);
            var cut = All(settings).Where(control => control.Visible && control is ComboBox or Button or CheckBox or Label &&
                control.RectangleToScreen(control.ClientRectangle) is var box && (box.Left < room.Left || box.Right > room.Right || box.Height < 8)).ToArray();
            Check(cut.Length == 0, $"cut at {width}: " + string.Join(", ", cut.Select(control => control.Name + " " + control.Text)));
            var rows = All(settings).OfType<SettingRow>().Where(row => row.Visible).ToArray();
            Check(rows.Zip(rows.Skip(1)).All(pair => pair.First.Parent != pair.Second.Parent || pair.First.Bottom <= pair.Second.Top) &&
                  rows.All(row => row.Controls[0].Right <= row.Controls[1].Left || row.Controls[0].Bottom <= row.Controls[1].Top), $"nothing overlaps at {width}");
        }
        void Wheel(Control over, int delta) => SendMessage(over.Handle, 0x020A, delta << 16, 0);
        page.AutoScrollPosition = Point.Empty;
        int start = working.SelectedIndex;
        working.Focus();
        page.AutoScrollPosition = Point.Empty;
        Wheel(working, -120);
        int down = page.AutoScrollPosition.Y;
        Check(down < 0 && working.SelectedIndex == start && sent.Count == 0, "the wheel over a closed picker scrolls the page");
        Wheel(working, 120);
        Check(page.AutoScrollPosition.Y > down && working.SelectedIndex == start && sent.Count == 0, "and back");
        form.ActiveControl = add;
        Application.DoEvents();
        Check(page.RectangleToScreen(page.ClientRectangle).Contains(add.RectangleToScreen(add.ClientRectangle)), "the keyboard brings the last control into view");
        Check(page.DisplayRectangle.Bottom <= page.ClientSize.Height + form.LogicalToDeviceUnits(16), $"text below the last stop: {page.DisplayRectangle}");
        var stops = new List<Control>();
        for (var control = settings.GetNextControl(null, true); control != null; control = settings.GetNextControl(control, true))
            if (control.Visible && control is ComboBox or CheckBox or Button) stops.Add(control);
        Check(string.Join(" ", stops.Where(control => control.Visible).Select(control => control.Name)) == "WorkingStyle WorkedStyle " +
              string.Join(" ", types.Select(name => name + "Presentation")) + " " + string.Join(" ", merged.Select(name => name + "Merge")) +
              " MergeExpanded MergeGroupEdit1 MergeGroupEdit2 MergeGroupEdit3 MergeGroupAdd", "Tab goes from top to bottom");
        Console.WriteLine("Passed the list of merge groups, the mouse wheel and the small page.");
    }
}
