using Muster.App;
using Muster.Windows;
using TermAction = Muster.App.TranslationAction.Types.Action;

internal static class TranslationBarTests
{
    public static void Run(string? captures)
    {
        static void Check(bool ok, string name)
        {
            if (!ok) throw new InvalidOperationException(name);
        }
        using var form = new Form { ShowInTaskbar = false, StartPosition = FormStartPosition.Manual,
            Location = new Point(-20000, -20000) };
        form.ClientSize = form.LogicalToDeviceUnits(new Size(400, 180));
        var bar = new TranslationBar();
        form.Controls.Add(bar);
        form.Show();
        var intents = new List<Intent>();
        int adjusted = 0;
        bar.Intent += intents.Add;
        bar.Adjust += () => adjusted++;
        T Find<T>(string name) where T : Control => (T)bar.Controls.Find(name, true).Single();
        var auto = Find<CheckBox>("AutoTranslate");
        var adjust = Find<Button>("AdjustDraftTerm");
        var hint = Find<Label>("TranslationHint");
        var progress = Find<Label>("TranslationProgress");
        void Capture(string name)
        {
            if (captures == null) return;
            using var image = new Bitmap(bar.Width, bar.Height);
            bar.DrawToBitmap(image, bar.ClientRectangle);
            image.Save(Path.Combine(captures, name), System.Drawing.Imaging.ImageFormat.Png);
        }
        bar.Display(null);
        Check(!bar.Visible, "no conversation");
        var chat = new ChatView { DeviceId = "fixture-w", Session = new() { Id = "fixture-session" } };
        bar.Display(chat);
        Check(!bar.Visible, "Rust offers no translation here");
        chat.AutoTranslation = new();
        bar.Display(chat);
        Check(bar.Visible && auto.Visible && !auto.Enabled && hint.Visible && hint.Text.Contains("LLM API") && !adjust.Visible
            && !progress.Visible, "an unavailable switch says where to set it up");
        Check(hint.Height >= hint.GetPreferredSize(new Size(hint.Width, 0)).Height && hint.Right <= bar.ClientSize.Width
            && bar.Height >= hint.Bottom, "the hint wraps in a narrow column");
        Capture("translation-unavailable.png");
        chat.AutoTranslation.Busy = true;
        bar.Display(chat);
        Check(!auto.Enabled && !hint.Visible, "asking the host is not a refusal");
        chat.AutoTranslation = new() { Available = true };
        bar.Display(chat);
        int line = bar.Height;
        Check(auto.Enabled && !auto.Checked && !hint.Visible, "available");
        auto.Focus();
        typeof(CheckBox).GetMethod("OnClick", System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic)!
            .Invoke(auto, [EventArgs.Empty]);
        Check(!auto.Checked && intents.Single().TranslationAction is { Action: TermAction.SetEnabled, Enabled: true,
            Device: "fixture-w", Session: "fixture-session" }, "the switch waits for Rust");
        chat.AutoTranslation.Enabled = chat.TranslationEnabled = true;
        bar.Display(chat);
        Check(auto.Checked && !adjust.Visible, "a term needs a draft");
        bar.Drafting(true);
        Check(adjust.Visible && adjust.Enabled, "a term of the draft");
        adjust.PerformClick();
        Check(adjusted == 1 && intents.Count == 1, "the dialog asks for the term");
        chat.Sending = chat.Translating = true;
        bar.Display(chat);
        Check(progress.Visible && progress.Text.StartsWith("Translating before") && !adjust.Enabled && bar.Height == line,
            "translating before sending does not change the bar's height");
        Check(auto.Right <= adjust.Left && adjust.Right <= progress.Left && progress.Right <= bar.ClientSize.Width
            && progress.GetPreferredSize(Size.Empty) is var text && text.Width <= progress.Width && text.Height <= progress.Height && adjust.Bottom <= line, "one line without overlap");
        Capture("translation-sending.png");
        chat.Sending = chat.Translating = false;
        chat.ComposerDisabledReason = "Fixture read only";
        bar.Display(chat);
        Check(bar.Visible && auto.Enabled && !adjust.Visible, "a read-only conversation keeps the switch");
        Console.WriteLine($"Passed the translation switch, hint, draft term and progress at {form.DeviceDpi} DPI.");
    }
}
