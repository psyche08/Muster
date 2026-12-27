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
        var reconnect = Find<Button>("TranslationReconnect");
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
        Check(bar.Visible && auto.Visible && !auto.Enabled && hint.Visible && hint.Text.Contains("Settings → Agent") && !adjust.Visible
            && !progress.Visible, "an unavailable switch says where to set it up");
        void Fits(string when) => Check(hint.Height >= hint.GetPreferredSize(new Size(hint.Width, 0)).Height && hint.Right <= bar.ClientSize.Width
            && hint.Bottom <= reconnect.Top && reconnect.Right <= bar.ClientSize.Width && bar.Height >= reconnect.Bottom, "the hint wraps in a narrow column " + when);
        Fits("without an error");
        Capture("translation-unavailable.png");
        chat.AutoTranslation.Error = string.Join(' ', Enumerable.Repeat("Fixture host offline.", 8));
        bar.Display(chat);
        Check(hint.Text == chat.AutoTranslation.Error && reconnect.Visible && reconnect.Text == "Retry translation connection", "a failed lookup is shown as it is");
        Fits("with a long error");
        Capture("translation-offline.png");
        reconnect.PerformClick();
        Check(intents.Single().TranslationAction is { Action: TermAction.Reconnect, Device: "fixture-w", Session: "fixture-session" }, "another try for this conversation");
        intents.Clear();
        chat.AutoTranslation = new() { Busy = true };
        bar.Display(chat);
        Check(!auto.Enabled && !hint.Visible && !reconnect.Visible, "asking the host is not a refusal");
        // Pressed with the keyboard, the button stays: the next stop is the composer, where Enter sends the draft.
        chat.AutoTranslation = new() { Error = "Fixture host offline." };
        bar.Display(chat);
        form.ActiveControl = reconnect;
        chat.AutoTranslation = new() { Busy = true };
        bar.Display(chat);
        Check(form.ActiveControl == reconnect && reconnect is { Visible: true, Focused: true } && !hint.Visible, "the keyboard left the button while the host is asked");
        reconnect.PerformClick();
        Check(intents.Count == 0, "one question at a time");
        chat.AutoTranslation = new() { Error = "Fixture host offline." };
        bar.Display(chat);
        reconnect.PerformClick();
        Check(form.ActiveControl == reconnect && intents.Count == 1, "another try from the same button");
        intents.Clear();
        chat.AutoTranslation = new() { Available = true };
        bar.Display(chat);
        Check(form.ActiveControl == auto && !reconnect.Visible, "the switch takes over once the host answers");
        chat.AutoTranslation = new() { Available = true };
        bar.Display(chat);
        int line = bar.Height;
        Check(auto.Enabled && !auto.Checked && !hint.Visible && !reconnect.Visible, "available");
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
        Console.WriteLine($"Passed the translation switch, hint, reconnect, draft term and progress at {form.DeviceDpi} DPI.");
    }
}
