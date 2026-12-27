using Muster.App;
using Muster.V1;
using Muster.Windows;
using VoiceAction = Muster.V1.VoiceInputRequest.Types.Action;

internal static class VoiceInputDialogTests
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static VoiceInputStatus Unset() => new()
    {
        Supported = true, Enabled = true,
        Presets = {
            new VoiceInputPreset { Id = "deepseek", Label = "DeepSeek", ApiFormat = "deepseek",
                                   BaseUrl = "https://api.example.com", Hint = "Fixture DeepSeek hint" },
            new VoiceInputPreset { Id = "openai", Label = "OpenAI", ApiFormat = "openai",
                                   BaseUrl = "https://api.example.net/v1", Model = "fixture-transcribe" },
            new VoiceInputPreset { Id = "custom", Label = "Custom", ApiFormat = "openai" }
        }
    };

    static void Modal(VoiceInputDialog dialog, Action checks, DialogResult expected)
    {
        Exception? failure = null;
        dialog.Shown += (_, _) => dialog.BeginInvoke(new Action(() =>
        {
            try { checks(); }
            catch (Exception error) { failure = error; dialog.DialogResult = DialogResult.Abort; }
        }));
        var result = dialog.ShowDialog();
        if (failure != null) throw new InvalidOperationException("Voice settings", failure);
        Check(result == expected, $"voice settings closed with {result}");
    }

    static void Capture(string captures)
    {
        var status = Unset();
        status.KeyStored = true;
        status.BaseUrl = "https://api.example.com";
        status.ApiFormat = "deepseek";
        status.Message = "Fixture message";
        using var dialog = new VoiceInputDialog(status, _ => { }, closesWhenReady: false)
            { StartPosition = FormStartPosition.Manual, Location = new(-20000, -20000) };
        dialog.Show();
        Screenshots.Save(dialog, captures, "voice-input.png");
    }

    public static void Run(string? captures)
    {
        var sent = new List<Intent>();
        var status = Unset();
        using (var dialog = new VoiceInputDialog(status, sent.Add) { Opacity = 0 })
        {
            T Find<T>(string name) where T : Control => (T)dialog.Controls.Find(name, true).Single();
            var preset = Find<ComboBox>("VoicePreset");
            var url = Find<TextBox>("VoiceBaseUrl");
            var model = Find<TextBox>("VoiceModel");
            var key = Find<TextBox>("VoiceApiKey");
            var enabled = Find<CheckBox>("VoiceEnabled");
            var test = Find<Button>("VoiceTest");
            var clear = Find<Button>("VoiceClearKey");
            var message = Find<Label>("VoiceMessage");
            Modal(dialog, () =>
            {
                Check(sent.Single().VoiceInput.Action == VoiceAction.Get, "read the settings on open");
                Check(preset.Text == "DeepSeek" && url.Text == "https://api.example.com" && !model.Visible &&
                      Find<Label>("VoiceHint").Text == "Fixture DeepSeek hint", "nothing saved starts on the first preset");
                Check(Find<Label>("VoiceRoute") is { Visible: true } route && route.Text == L.T("voice_asr_override"), "what an ASR gateway changes");
                Check(key.UseSystemPasswordChar && key.PlaceholderText == L.T("voice_key_required") && !test.Enabled && !clear.Visible,
                      "a key is required before testing");
                preset.SelectedIndex = 1;
                Check(model.Visible && model.Text == "fixture-transcribe" && url.Text == "https://api.example.net/v1",
                      "a preset fills its fields");
                key.Text = "fixture-key";
                Find<Button>("VoiceSave").PerformClick();
                Check(sent[^1].VoiceInput is { Action: VoiceAction.Save, ApiFormat: "openai", BaseUrl: "https://api.example.net/v1",
                      Model: "fixture-transcribe", ApiKey: "fixture-key", Enabled: true } && key.TextLength == 0,
                      "save sends the fields and the key once");
                var saved = status.Clone();
                saved.KeyStored = true;
                saved.ApiFormat = "openai";
                saved.BaseUrl = "https://api.example.net/v1";
                saved.Message = "Fixture saved";
                dialog.Display(saved, false);
                Check(test.Enabled && clear.Visible && key.PlaceholderText == L.T("voice_key_saved") && message.Text == "Fixture saved" &&
                      model.Text == "fixture-transcribe", "a stored key enables testing; typed fields stay");
                test.PerformClick();
                Check(sent[^1].VoiceInput.Action == VoiceAction.Test, "test");
                saved.Busy = true;
                dialog.Display(saved, false);
                Check(!test.Enabled && !clear.Enabled && !Find<Button>("VoiceSave").Enabled, "busy");
                saved.Busy = false;
                dialog.Display(saved, false);
                clear.PerformClick();
                Check(sent[^1].VoiceInput.Action == VoiceAction.ClearKey && !enabled.Checked, "clear the stored key");
                dialog.Display(new VoiceInputStatus { Message = "Fixture unsupported" }, false);
                Check(!Find<TableLayoutPanel>("VoiceSettings").Visible && !Find<Label>("VoiceRoute").Visible && message.Visible && message.Text == "Fixture unsupported",
                      "unsupported shows only the message");
                dialog.Display(saved, true);
            }, DialogResult.OK);
        }

        var stored = Unset();
        stored.KeyStored = true;
        stored.Enabled = false;
        stored.ApiFormat = "openai";
        stored.BaseUrl = "https://api.example.net/v1";
        stored.Model = "fixture-saved";
        using (var dialog = new VoiceInputDialog(stored, sent.Add) { Opacity = 0 })
            Modal(dialog, () =>
            {
                T Find<T>(string name) where T : Control => (T)dialog.Controls.Find(name, true).Single();
                Check(Find<ComboBox>("VoicePreset").Text == "OpenAI" && Find<TextBox>("VoiceModel").Text == "fixture-saved" &&
                      !Find<CheckBox>("VoiceEnabled").Checked, "saved settings select their preset");
                dialog.CancelButton!.PerformClick();
            }, DialogResult.Cancel);
        // Settings opens it for someone who may be set up already.
        using (var dialog = new VoiceInputDialog(stored, sent.Add, closesWhenReady: false) { Opacity = 0 })
            Modal(dialog, () =>
            {
                dialog.Display(stored, true);
                Check(dialog.DialogResult == DialogResult.None && dialog.Controls.Find("VoiceSave", true).Single().Enabled, "a ready microphone keeps the settings open");
                dialog.CancelButton!.PerformClick();
            }, DialogResult.Cancel);
        if (captures != null) Capture(captures);
        Console.WriteLine("Passed voice settings: presets, write-only key, save, test, clear, unsupported and closing when ready.");
    }
}
