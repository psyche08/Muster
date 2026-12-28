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
        status.BaseUrl = status.KeyBaseUrl = "https://api.example.com";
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
                key.Text = "fixture-other-key";
                preset.SelectedIndex = 1;
                Check(model.Visible && model.Text == "fixture-transcribe" && url.Text == "https://api.example.net/v1",
                      "a preset fills its fields");
                Check(key.TextLength == 0, "a key typed for one service does not go to another");
                key.Text = "fixture-key";
                preset.SelectedIndex = 2;
                preset.SelectedIndex = 1;
                Check(key.Text == "fixture-key" && url.Text == "https://api.example.net/v1", "the same service keeps the key");
                Find<Button>("VoiceSave").PerformClick();
                Check(sent[^1].VoiceInput is { Action: VoiceAction.Save, ApiFormat: "openai", BaseUrl: "https://api.example.net/v1",
                      Model: "fixture-transcribe", ApiKey: "fixture-key", Enabled: true } && key.TextLength == 0,
                      "save sends the fields and the key once");
                var saved = status.Clone();
                saved.KeyStored = true;
                saved.ApiFormat = "openai";
                saved.BaseUrl = saved.KeyBaseUrl = "https://api.example.net/v1";
                saved.Model = "fixture-transcribe";
                saved.Message = "Fixture saved";
                dialog.Display(saved, false);
                Check(test.Enabled && clear.Visible && key.PlaceholderText == L.T("voice_key_saved") && message.Text == "Fixture saved" &&
                      model.Text == "fixture-transcribe", "a stored key enables testing; typed fields stay");
                test.PerformClick();
                Check(sent[^1].VoiceInput.Action == VoiceAction.Test, "test");
                foreach (var (edit, undo) in new (Action, Action)[] {
                    (() => model.Text = "fixture-edited", () => model.Text = "fixture-transcribe"),
                    (() => Find<TextBox>("VoiceLanguage").Text = "zh", () => Find<TextBox>("VoiceLanguage").Clear()),
                    (() => key.Text = "fixture-new-key", key.Clear), (() => enabled.Checked = false, () => enabled.Checked = true),
                    (() => preset.SelectedIndex = 0, () => preset.SelectedIndex = 1) })
                {
                    edit();
                    Check(!test.Enabled, "the test would check the saved service, not the one on screen");
                    undo();
                    Check(test.Enabled, "nothing left to save");
                }
                // Another service needs its own key; another spelling of the same one does not.
                preset.SelectedIndex = 0;
                Check(key.PlaceholderText == L.T("voice_key_required"), "the stored key belongs to the other preset");
                preset.SelectedIndex = 1;
                Check(key.PlaceholderText == L.T("voice_key_saved"), "back on the key's own service");
                url.Text = "https://api.example.org/v1";
                Check(key.PlaceholderText == L.T("voice_key_required"), "an address typed by hand");
                dialog.Display(saved, false);
                Check(key.PlaceholderText == L.T("voice_key_required"), "an answer keeps what the edited address needs");
                url.Text = " https://api.example.net/v1/ ";
                Check(key.PlaceholderText == L.T("voice_key_saved"), "a trailing slash is the same service");
                url.Text = "https://api.example.net/v1";
                model.Text = "fixture-edited";
                dialog.Display(saved, false);
                Check(!test.Enabled, "an answer about the old service");
                saved.Model = "fixture-edited";
                dialog.Display(saved, false);
                Check(test.Enabled, "the saved service is the one on screen");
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
        stored.BaseUrl = stored.KeyBaseUrl = "https://api.example.net/v1";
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
        // The conversation's host recognizes speech: only the microphone is left to turn on.
        sent.Clear();
        using (var dialog = new VoiceInputDialog(stored, sent.Add, gatewayAsr: true) { Opacity = 0 })
            Modal(dialog, () =>
            {
                T Find<T>(string name) where T : Control => (T)dialog.Controls.Find(name, true).Single();
                var enable = Find<Button>("VoiceEnable");
                var route = Find<Label>("VoiceRoute");
                Check(enable is { Visible: true, Enabled: true, Text: "Enable microphone" } && !Find<TableLayoutPanel>("VoiceSettings").Visible &&
                      !Find<Label>("VoiceHint").Visible && route.Visible && route.Text == L.T("voice_gateway_note"), "no form for a service that will not hear the recording");
                enable.PerformClick();
                Check(sent[^1].VoiceInput is { Action: VoiceAction.Save, Enabled: true, ApiFormat: "openai", BaseUrl: "https://api.example.net/v1",
                      Model: "fixture-saved", Language: "", ApiKey: "" }, "the stored service stays as it is");
                var answer = stored.Clone();
                answer.Busy = true;
                dialog.Display(answer, false, true);
                int asked = sent.Count;
                enable.PerformClick();
                Check(sent.Count == asked && dialog.ActiveControl == enable && enable.Focused, "one request at a time, and the keyboard stays");
                answer.Busy = false;
                answer.Message = "Fixture refusal";
                dialog.Display(answer, false, true);
                Check(enable.Enabled && Find<Label>("VoiceMessage") is { Visible: true, Text: "Fixture refusal" }, "a refusal is shown");
                answer.KeyStored = false;
                dialog.Display(answer, false, true);
                enable.PerformClick();
                Check(sent[^1].VoiceInput is { Action: VoiceAction.Save, Enabled: true, ApiFormat: "openai", BaseUrl: "", ApiKey: "" }, "a service without its key is not turned on");
                dialog.Display(answer, false);
                Check(!enable.Visible && Find<TableLayoutPanel>("VoiceSettings").Visible && route.Text == L.T("voice_asr_override") &&
                      Find<TextBox>("VoiceModel").Text == "fixture-saved", "a host without a gateway needs the service");
                dialog.Display(answer, false, true);
                dialog.Display(answer, true, true);
            }, DialogResult.OK);
        using (var dialog = new VoiceInputDialog(stored, sent.Add, closesWhenReady: false, gatewayAsr: true) { Opacity = 0 })
            Modal(dialog, () =>
            {
                Check(dialog.Controls.Find("VoiceSettings", true).Single().Visible && !dialog.Controls.Find("VoiceEnable", true).Single().Visible,
                      "Settings always edits this device's own service");
                dialog.CancelButton!.PerformClick();
            }, DialogResult.Cancel);
        if (captures != null) Capture(captures);
        Console.WriteLine("Passed voice settings: presets, write-only key, save, test, clear, a host's gateway, unsupported and closing when ready.");
    }
}
