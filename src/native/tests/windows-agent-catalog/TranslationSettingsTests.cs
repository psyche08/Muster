using System.Runtime.InteropServices;
using Muster.App;
using Muster.Windows;
using Excluded = Muster.App.TranslationPreferences.Types.ExcludedLanguage;

internal static class TranslationSettingsTests
{
    const uint KeyDown = 0x0100, MouseMove = 0x0200, Wheel = 0x020A;

    [DllImport("user32.dll", EntryPoint = "SendMessageW")]
    static extern nint Message(nint window, uint message, nint first, nint second);

    struct Parts { public int Size; public Rectangle Item, Button; public int State; public nint Box, Edit, List; }
    [DllImport("user32.dll")]
    static extern bool GetComboBoxInfo(nint window, ref Parts parts);

    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static T Find<T>(Control root, string name) where T : Control => (T)root.Controls.Find(name, true).Single();
    static void Press(Control control, Keys key) => Message(control.Handle, KeyDown, (nint)key, 0);
    static void Scroll(Control control, int notches) => Message(control.Handle, Wheel, notches * 120 << 16, 0);
    static string[] Options(ComboBox box) => box.Items.Cast<object>().Select(item => item.ToString()!).ToArray();

    public static void Run(string? captures)
    {
        using var form = new Form { ShowInTaskbar = false, Opacity = 0, StartPosition = FormStartPosition.Manual, Location = new(-20000, -20000) };
        form.ClientSize = form.LogicalToDeviceUnits(new Size(560, 600));
        var settings = new TranslationSettings();
        var panel = new ChoicesPanel(settings) { Visible = true };
        var sent = new List<Intent>();
        settings.Intent += sent.Add;
        form.Controls.Add(panel);
        form.Show();
        var exclude = Find<ComboBox>(settings, "NeverTranslate");
        var reply = Find<ComboBox>(settings, "ReplyTarget");
        var draft = Find<ComboBox>(settings, "DraftTarget");
        var shown = Find<ComboBox>(settings, "ShowTranslations");
        var note = Find<Label>(settings, "TranslationNote");
        ComboBox[] all = [exclude, reply, draft, shown];

        // The Mac's order and words, without its engine.
        Check(all.OrderBy(box => box.PointToScreen(Point.Empty).Y).SequenceEqual(all) && exclude.Parent!.Controls.OfType<ComboBox>().Count() == all.Length &&
              all.Select(box => box.AccessibleName).SequenceEqual(["Never translate", "Reply and reasoning target", "Draft target", "Show translations"]), "four named choices");
        Check(Options(exclude).SequenceEqual(["Same as target", "Chinese", "English", "Japanese", "Korean"]) &&
              Options(reply).SequenceEqual(["Simplified Chinese", "English"]) && Options(draft).SequenceEqual(["English", "Simplified Chinese"]) &&
              Options(shown).SequenceEqual(["Original and translation", "Translation only"]), "their values");
        settings.Display(new());
        Check(all.All(box => box.SelectedIndex == 0) && sent.Count == 0, "the first values are the choices of older viewers, and showing them sends nothing");

        // Every change sends the whole message, with one field changed.
        var view = new TranslationPreferences { ExcludedLanguage = Excluded.Japanese, ReplyToEnglish = true, DraftToChinese = true, TranslationOnly = true };
        settings.Display(view);
        Check(string.Join('|', all.Select(box => box.Text)) == "Japanese|English|Simplified Chinese|Translation only" && sent.Count == 0, "the projection");
        void Change(ComboBox box, int index, TranslationPreferences expected)
        {
            sent.Clear();
            settings.Display(view);
            box.SelectedIndex = index;
            Check(sent.Single().TranslationPreferences.Equals(expected), $"{box.Name}: {sent.Single()}");
        }
        Change(exclude, 4, new(view) { ExcludedLanguage = Excluded.Korean });
        Change(reply, 0, new(view) { ReplyToEnglish = false });
        Change(draft, 0, new(view) { DraftToChinese = false });
        Change(shown, 0, new(view) { TranslationOnly = false });
        // The next change keeps one that Rust has not answered yet.
        exclude.SelectedIndex = 1;
        Check(sent[^1].TranslationPreferences is { TranslationOnly: false, ExcludedLanguage: Excluded.Chinese }, "two changes in a row");
        settings.Display(view);
        Check(shown.SelectedIndex == 1 && exclude.SelectedIndex == 3 && sent.Count == 2, "Rust's answer decides what is shown");

        // The wheel belongs to the page while the list is closed.
        sent.Clear();
        foreach (var box in all)
            foreach (int notch in new[] { 1, -1 })
                Scroll(box, notch);
        Check(sent.Count == 0 && exclude.SelectedIndex == 3 && all.Skip(1).All(box => box.SelectedIndex == 1), "the wheel does not change a closed picker");

        // An open list keeps the person's row, and only the row it closes on is a choice.
        exclude.Focus();
        exclude.DroppedDown = true;
        Press(exclude, Keys.Up);
        Press(exclude, Keys.Up);
        Check(exclude.DroppedDown && exclude.SelectedIndex == 1 && sent.Count == 0, "walking the open list asks for nothing");
        settings.Display(new(view) { TranslationOnly = false });
        Check(exclude.SelectedIndex == 1 && shown.SelectedIndex == 0 && sent.Count == 0, "a view that arrives leaves the open list alone");
        Press(exclude, Keys.Enter);
        Check(!exclude.DroppedDown && sent.Count == 1 && sent[0].TranslationPreferences.Equals(
              new(view) { TranslationOnly = false, ExcludedLanguage = Excluded.Chinese }), $"the row it closes on: {exclude.DroppedDown}, {string.Join(", ", sent)}");
        settings.Display(view);
        sent.Clear();
        // Nor is one the arrow keys passed, or the row of a list that closes as it opened over a newer view.
        exclude.DroppedDown = true;
        Press(exclude, Keys.Up);
        Press(exclude, Keys.Escape);
        Application.DoEvents();
        Check(!exclude.DroppedDown && exclude.SelectedIndex == 3 && sent.Count == 0, $"Escape after an arrow key: {exclude.SelectedIndex}, {string.Join(", ", sent)}");
        exclude.DroppedDown = true;
        settings.Display(new(view) { ExcludedLanguage = Excluded.English });
        exclude.DroppedDown = false;
        Application.DoEvents();
        Check(exclude.SelectedIndex == 2 && sent.Count == 0, $"the list follows once it closes: {exclude.SelectedIndex}, {string.Join(", ", sent)}");
        settings.Display(view);
        // A row the pointer only passed over is no choice.
        var parts = new Parts { Size = Marshal.SizeOf<Parts>() };
        Check(GetComboBoxInfo(exclude.Handle, ref parts), "the open list");
        exclude.DroppedDown = true;
        Application.DoEvents();
        for (int x = 4; x < 8; x++) Message(parts.List, MouseMove, 0, x | exclude.ItemHeight / 2 << 16);
        Check(exclude.SelectedIndex == 0, "the pointer marks a row");
        Press(exclude, Keys.Escape);
        Application.DoEvents();
        Check(!exclude.DroppedDown && exclude.SelectedIndex == 3 && sent.Count == 0, $"a cancelled list: {exclude.SelectedIndex}, {string.Join(", ", sent)}");

        // The note is shown whole at any width; a page too short for the choices scrolls them, also over a picker.
        foreach (int width in new[] { 560, 300 })
        {
            form.ClientSize = form.LogicalToDeviceUnits(new Size(width, 600));
            Application.DoEvents();
            Check(note.Height >= note.GetPreferredSize(new Size(note.Width, 0)).Height && note.Right <= settings.ClientSize.Width &&
                  settings.Height >= note.Bottom && settings.Bottom <= panel.ClientSize.Height && !panel.VerticalScroll.Visible &&
                  all.All(box => box.Right <= settings.ClientSize.Width && box.Width >= form.LogicalToDeviceUnits(120)), $"the choices fit {width} units");
        }
        form.ClientSize = form.LogicalToDeviceUnits(new Size(560, 240));
        panel.PerformLayout();
        int top = exclude.PointToScreen(Point.Empty).Y;
        Scroll(exclude, -1);
        Check(panel.VerticalScroll.Visible && exclude.PointToScreen(Point.Empty).Y < top && exclude.SelectedIndex == 3 && sent.Count == 0, "the wheel over a picker scrolls the page");

        if (captures != null)
        {
            using var picture = new Form { ShowInTaskbar = false, StartPosition = FormStartPosition.Manual, Location = new(-20000, -20000) };
            picture.ClientSize = picture.LogicalToDeviceUnits(new Size(560, 300));
            var choices = new TranslationSettings();
            choices.Display(view);
            picture.Controls.Add(choices);
            picture.Show();
            Screenshots.Save(picture, captures, "translation-settings.png");
        }
        Console.WriteLine("Passed the translation languages: whole messages, open lists, the wheel and narrow pages.");
    }

    // The Agent page of the real window.
    public static void Page(Desktop form, ViewModel view, Action<string> capture)
    {
        var pages = Find<SettingsGroups>(form, "SettingsGroups");
        var settings = Find<TranslationSettings>(form, "TranslationSettings");
        var title = Find<Label>(form, "WorkspaceTitle");
        var reader = All(form).OfType<TextBox>().Single(box => box.ReadOnly && box.AccessibleName == L.F("desktop_page_details", L.T("common_settings")));
        Button[] Edit() => [.. All(form).OfType<Button>().Where(button => button.Visible && button.Text == L.T("llm_edit"))];
        static IEnumerable<Control> All(Control root) => root.Controls.Cast<Control>().SelectMany(child => All(child).Prepend(child));
        int Top(Control control) => control.PointToScreen(Point.Empty).Y;
        void Show(ViewModel next) { form.Render(next); Application.DoEvents(); }

        var vm = view.Clone();
        vm.Screen = Muster.App.Screen.Settings;
        vm.Gateway = LlmApiDialogTests.Configured();
        Show(vm);
        pages.Choose(SettingsGroup.LlmApi);
        Application.DoEvents();
        Check(!settings.Visible && Edit().Length == 1, "no choice without preferences");
        vm.TranslationPreferences = new() { ExcludedLanguage = Excluded.English };
        Show(vm);
        Check(settings.Visible && Find<ComboBox>(settings, "NeverTranslate").Text == "English" && Edit().Length == 1, "the preferences on the Agent page");
        Check(Top(title) + title.Height <= Top(settings) && Top(settings) + settings.Height <= Top(reader), "the choices are between the title and the text");
        capture("settings-translation.png");
        var bounds = form.Size;
        form.Size = form.MinimumSize;
        Application.DoEvents();
        var page = form.RectangleToScreen(form.ClientRectangle);
        Check(Edit().Single() is var edit && page.Contains(edit.RectangleToScreen(edit.ClientRectangle)) && reader.Height > 0,
              "the text and the button keep their room in the smallest window");
        capture("settings-translation-small.png");
        // The choices that do not fit are a scroll bar away, for the wheel and for the keyboard.
        var room = (ChoicesPanel)settings.Parent!.Parent!;
        var last = Find<ComboBox>(settings, "ShowTranslations");
        bool Shown(Control control) => room.RectangleToScreen(room.ClientRectangle).Contains(control.RectangleToScreen(control.ClientRectangle));
        Check(room.VerticalScroll.Visible && !Shown(last), "the smallest window shows all choices at once: this no longer tests the scroll bar");
        last.Focus();
        Application.DoEvents();
        Check(Shown(last), "the last choice cannot be reached in the smallest window");
        Check(room.DisplayRectangle.Bottom <= room.ClientSize.Height + form.LogicalToDeviceUnits(16), $"text below the last stop: {room.DisplayRectangle}");
        form.Size = bounds;
        foreach (var gateway in new GatewayView?[] { new(), null })
        {
            vm.Gateway = gateway;
            Show(vm);
            Check(Edit().Length == 0, "no button without gateway settings");
            // The page holds the choices and says what is missing.
            Check(pages.Current == SettingsGroup.LlmApi && settings.Visible && Find<ComboBox>(settings, "NeverTranslate").Text == "English", "the choices need no gateway");
        }
        pages.Choose(SettingsGroup.Appearance);
        Application.DoEvents();
        Check(!settings.Visible, "only on the Agent page");
        pages.Choose(SettingsGroup.Members);
        Show(view);
        Console.WriteLine("Passed the translation languages on the Agent page.");
    }
}
