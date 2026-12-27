using Muster.App;
using Muster.Windows;
using Style = Muster.App.WorkDisplay.Types.Style;

internal static class WorkDisplaySettingsTests
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    public static void Run()
    {
        using var form = new Form { ShowInTaskbar = false, Opacity = 0, StartPosition = FormStartPosition.Manual, Location = new(-20000, -20000) };
        var settings = new WorkDisplaySettings { Visible = true };
        var sent = new List<Intent>();
        settings.Intent += sent.Add;
        form.Controls.Add(settings);
        form.Show();
        var working = (ComboBox)settings.Controls.Find("WorkingStyle", true).Single();
        var worked = (ComboBox)settings.Controls.Find("WorkedStyle", true).Single();
        string[] Options(ComboBox box) => box.Items.Cast<object>().Select(item => item.ToString()!).ToArray();
        Check(Options(working).SequenceEqual(["Latest step only", "Issues only", "Step list", "Show all steps", "Collapse commands", "Final output only"]),
              "the choices for a running turn");
        Check(Options(worked).SequenceEqual(["One-line summary", "Issue history", "Changes and checks", "Show all steps", "Collapse commands", "Final output only"]),
              "the choices for a finished turn");
        Check(working.AccessibleName == "Working" && worked.AccessibleName == "Worked", "named pickers");
        var view = new WorkDisplay { Working = Style.LatestStep, Worked = Style.OneLine };
        settings.Display(view);
        Check(working.Text == "Latest step only" && worked.Text == "One-line summary" && sent.Count == 0, "showing the projection sends nothing");
        working.SelectedIndex = 2;
        Check(sent.Count == 1 && sent[0].SetWorkDisplay is { Completed: false, Style: Style.StepList }, "a running turn's choice");
        worked.SelectedIndex = 1;
        Check(sent.Count == 2 && sent[1].SetWorkDisplay is { Completed: true, Style: Style.Issues }, "a finished turn's choice");
        settings.Display(view);
        Check(working.Text == "Latest step only" && worked.Text == "One-line summary" && sent.Count == 2, "Rust's answer decides what is shown");
        view = new WorkDisplay { Working = Style.CollapseCommands, Worked = Style.FinalOnly };
        settings.Display(view);
        Check(working.Text == "Collapse commands" && worked.Text == "Final output only" && sent.Count == 2, "a new projection");
        Console.WriteLine("Passed the Working and Worked appearance choices.");
    }
}
