using Muster.App;
using Muster.V1;
using Muster.Windows;

internal static class LlmApiDialogTests
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    internal static GatewayView Configured() => new()
    {
        Supported = true,
        Config = new()
        {
            Revision = "revision-1",
            Gateways = { new LlmGateway { Id = "gateway-a", Name = "Fixture gateway", BaseUrl = "https://api.example.com" },
                         new LlmGateway { Id = "gateway-b", Name = "Second gateway", BaseUrl = "https://api.example.net" } },
            AxGateway = "gateway-b", AxModel = "fixture-ax", AxApiKeyHeader = true,
            TranslationGateway = "gateway-a", TranslationModel = "fixture-translate",
            AsrGateway = "gateway-b", AsrModel = "fixture-hear", Glossary = "示例 = sample\n草稿 = draft"
        }
    };

    static IEnumerable<Control> All(Control root) => root.Controls.Cast<Control>().SelectMany(child => All(child).Prepend(child));

    static void Dialog(GatewayView view, bool ax, Func<bool> confirm, Action<LlmApiDialog, List<Intent>> checks)
    {
        var sent = new List<Intent>();
        using var dialog = new LlmApiDialog(view, ax, sent.Add, confirm) { Opacity = 0 };
        NewSessionDialogTests.Modal(dialog, () => checks(dialog, sent));
    }

    public static void Run(string? captures)
    {
        T Find<T>(Form form, string name) where T : Control => (T)form.Controls.Find(name, true).Single();
        Func<bool> never = () => throw new InvalidOperationException("asked to clear");

        // Editing, keys and a save the host accepts.
        Dialog(Configured(), ax: false, never, (dialog, sent) =>
        {
            var view = Configured();
            var tabs = Find<TabControl>(dialog, "LlmApiTabs");
            var list = Find<ListBox>(dialog, "GatewayList");
            var name = Find<TextBox>(dialog, "GatewayName");
            var url = Find<TextBox>(dialog, "GatewayUrl");
            var key = Find<TextBox>(dialog, "GatewayKey");
            var save = Find<Button>(dialog, "LlmApiSave");
            var clear = Find<Button>(dialog, "LlmApiClear");
            var reload = Find<Button>(dialog, "LlmApiReload");
            var status = Find<Label>(dialog, "LlmApiStatus");
            Check(dialog.Text == "Gateway settings" && sent.Count == 0 && list.Items.Count == 2 && list.Text == "Fixture gateway" && url.Text == "https://api.example.com" && save.Enabled,
                  "the projected gateways");
            Check(key.UseSystemPasswordChar && key.TextLength == 0 && key.PlaceholderText == L.T("llm_key_keep"), "a stored key is never shown");
            key.Text = "fixture-key-a";
            list.SelectedIndex = 1;
            Check(key.TextLength == 0 && name.Text == "Second gateway", "a key belongs to one gateway");
            key.Text = "  ";
            name.Text = "Renamed gateway";
            Check(list.Text == "Renamed gateway" && name.Focused == name.ContainsFocus, "the list follows the name");
            Find<Button>(dialog, "GatewayAdd").PerformClick();
            Check(list.Items.Count == 3 && list.Text == "Unnamed gateway" && dialog.ActiveControl == name && name.TextLength == 0 &&
                  key.PlaceholderText == L.T("voice_key_required"), "a new gateway needs a name and a key");
            name.Text = "Third gateway";
            url.Text = "https://api.example.org/v1";
            key.Text = "fixture-key-c";
            tabs.SelectedIndex = 1;
            var translation = Find<ComboBox>(dialog, "TranslationGateway");
            Check(dialog.Controls.Find("AxGateway", true).Length == 0 && dialog.Controls.Find("AxApiKeyHeader", true).Length == 0,
                  "no AX route on a host without the AX agent");
            Check(translation.Items.Cast<object>().Select(item => item.ToString()).SequenceEqual(["Default", "Fixture gateway", "Renamed gateway", "Third gateway"]) &&
                  translation.Text == "Fixture gateway" && Find<TextBox>(dialog, "TranslationModel").Text == "fixture-translate", "a service's choices");
            translation.SelectedIndex = 3;
            Find<TextBox>(dialog, "TranslationModel").Text = "fixture-new";
            var tts = Find<ComboBox>(dialog, "TtsGateway");
            Check(tts.Text == "Default", "an unset service uses the default");
            tts.SelectedIndex = 1;
            Find<TextBox>(dialog, "TtsModel").Text = "fixture-speak";
            Find<TextBox>(dialog, "TtsVoice").Text = "fixture-voice";
            tabs.SelectedIndex = 2;
            var glossary = Find<TextBox>(dialog, "LlmGlossary");
            Check(glossary.Lines.SequenceEqual(["示例 = sample", "草稿 = draft"]) && glossary.AcceptsReturn, "one term a line");
            glossary.AppendText("\r\n会话 = session");
            var names = All(dialog).Where(c => c is TextBoxBase or ComboBox or ListBox).Select(c => c.AccessibleName ?? "").ToArray();
            Check(names.All(n => n.Length > 0) && names.Distinct().Count() == names.Length, "every field has its own name");
            save.PerformClick();
            var request = sent.Single().GatewaySettings;
            string added = request.Config.Gateways[2].Id;
            Check(request.Keys.Count == 2 && request.Keys["gateway-a"] == "fixture-key-a" && request.Keys[added] == "fixture-key-c",
                  "typed keys go out once, blank ones never");
            Check(!request.Clear && request.Config.Revision == "revision-1" && request.Config.Gateways[1].Name == "Renamed gateway" &&
                  request.Config.Gateways[2].BaseUrl == "https://api.example.org/v1" && request.Config.TranslationGateway == added &&
                  request.Config.TranslationModel == "fixture-new" && request.Config.TtsGateway == "gateway-a" &&
                  request.Config.TtsModel == "fixture-speak" && request.Config.Voice == "fixture-voice" &&
                  request.Config.Glossary == "示例 = sample\n草稿 = draft\n会话 = session", "the whole draft with its revision");
            Check(request.Config is { AxGateway: "gateway-b", AxModel: "fixture-ax", AxApiKeyHeader: true }, "hidden AX settings go back as they came");
            tabs.SelectedIndex = 0;
            Check(key.TextLength == 0 && !save.Enabled, "the key is gone as soon as it is sent");

            // A frame from before the save changes nothing.
            dialog.Display(view);
            Check(list.Items.Count == 3 && !status.Visible, "an old frame does not answer the save");
            view.Busy = true;
            dialog.Display(view);
            Check(!save.Enabled && !clear.Enabled && !reload.Enabled && !name.Enabled && Find<ProgressBar>(dialog, "LlmApiBusy").Visible &&
                  Find<Button>(dialog, "LlmApiClose").Enabled, "busy leaves only Close");
            view = new() { Supported = true, Config = request.Config.Clone() };
            view.Config.Revision = "revision-2";
            view.Config.Gateways[2].BaseUrl = "https://api.example.org";
            dialog.Display(view);
            list.SelectedIndex = 2;
            Check(url.Text == "https://api.example.org" && key.PlaceholderText == L.T("llm_key_keep") && status.Text == L.T("llm_saved") && save.Enabled,
                  "a saved draft becomes the host's own settings");
            url.Text = "https://api.example.org/other";
            Check(!status.Visible, "editing ends the note about the save");
            save.PerformClick();
            Check(sent[^1].GatewaySettings is { Config.Revision: "revision-2", Keys.Count: 0 }, "the next save has the new revision and no old key");
        });

        // A save the host refuses: a wrong field, then settings changed elsewhere.
        Dialog(Configured(), ax: false, never, (dialog, sent) =>
        {
            var view = Configured();
            var name = Find<TextBox>(dialog, "GatewayName");
            var key = Find<TextBox>(dialog, "GatewayKey");
            var save = Find<Button>(dialog, "LlmApiSave");
            var status = Find<Label>(dialog, "LlmApiStatus");
            name.Text = "Edited here";
            key.Text = "fixture-key";
            save.Focus();
            save.PerformClick();
            view.Busy = true;
            dialog.Display(view.Clone());
            Check(dialog.ActiveControl != save, "a busy form keeps no focus on Save");
            view.Busy = false;
            view.Error = "Fixture refusal";
            dialog.Display(view.Clone());
            Check(status.Visible && status.Text == "Fixture refusal" + Environment.NewLine + L.T("llm_key_retype") && name.Text == "Edited here" &&
                  key.TextLength == 0 && save.Enabled && dialog.ActiveControl == save, "a refusal keeps the draft and asks for the key again");
            // The fresh read that follows a refusal keeps the error; the same revision keeps the draft.
            view.Busy = true;
            dialog.Display(view.Clone());
            view.Busy = false;
            dialog.Display(view.Clone());
            Check(name.Text == "Edited here" && status.Text.StartsWith("Fixture refusal"), "an unchanged revision keeps the draft");
            key.Text = "fixture-key";
            Check(status.Text == "Fixture refusal", "a retyped key ends its note");
            save.PerformClick();
            Check(sent[^1].GatewaySettings.Config.Revision == "revision-1", "still the settings it started from");
            view.Busy = true;
            view.Error = "";
            dialog.Display(view.Clone());
            view.Busy = false;
            view.Error = "Fixture conflict";
            dialog.Display(view.Clone());
            view.Config.Revision = "revision-9";
            view.Config.Gateways[0].Name = "Edited elsewhere";
            dialog.Display(view.Clone());
            Check(name.Text == "Edited here" && !save.Enabled && status.Text.StartsWith("Fixture conflict") &&
                  status.Text.EndsWith(L.T("llm_changed_elsewhere")), "an edited draft never moves to another revision");
            sent.Clear();
            Find<Button>(dialog, "LlmApiReload").PerformClick();
            Check(name.Text == "Edited elsewhere" && save.Enabled && sent.Single().Navigate is { Screen: Muster.App.Screen.Settings, Back: false },
                  "Reload discards the draft and reads the host again");
            name.Text = "Edited again";
            save.PerformClick();
            Check(sent[^1].GatewaySettings.Config.Revision == "revision-9", "the reloaded draft has the current revision");

            // Refused at once, with no busy view; the read a Reload asks for is not the save's answer.
            view.Error = "Fixture refusal";
            dialog.Display(view.Clone());
            Find<Button>(dialog, "LlmApiReload").PerformClick();
            view.Error = "";
            view.Busy = true;
            dialog.Display(view.Clone());
            view.Busy = false;
            dialog.Display(view.Clone());
            Check(status.Text != L.T("llm_saved") && name.Text == "Edited elsewhere", "Reload after a refusal says Saved");
        });

        // A conflict without edits, removal of a gateway in use, and clearing.
        bool agreed = false;
        int asked = 0;
        Dialog(Configured(), ax: true, () => { asked++; return agreed; }, (dialog, sent) =>
        {
            var view = Configured();
            view.Config.Revision = "revision-5";
            view.Config.Gateways[0].Name = "Newer name";
            dialog.Display(view.Clone());
            var name = Find<TextBox>(dialog, "GatewayName");
            Check(name.Text == "Newer name" && !Find<Label>(dialog, "LlmApiStatus").Visible, "an untouched form follows the host");
            Find<Button>(dialog, "GatewayRemove").PerformClick();
            Check(Find<ListBox>(dialog, "GatewayList").Focused && name.Text == "Second gateway", "the next gateway takes the place of the removed one");
            Find<TabControl>(dialog, "LlmApiTabs").SelectedIndex = 1;
            var translation = Find<ComboBox>(dialog, "TranslationGateway");
            Check(translation.Text == "Newer name (removed)", "a service keeps showing the gateway it lost");
            Check(Find<ComboBox>(dialog, "AxGateway").Text == "Second gateway" && Find<CheckBox>(dialog, "AxApiKeyHeader").Checked, "the AX route where the host has one");
            Find<CheckBox>(dialog, "AxApiKeyHeader").Checked = false;
            Find<Button>(dialog, "LlmApiSave").PerformClick();
            Check(sent.Single().GatewaySettings.Config is { TranslationGateway: "gateway-a", Gateways.Count: 1, AxApiKeyHeader: false }, "the host decides about it");
            dialog.Display(view.Clone());
            var clear = Find<Button>(dialog, "LlmApiClear");
            clear.PerformClick();
            Check(asked == 1 && sent.Count == 1, "a declined Clear all sends nothing");
            agreed = true;
            clear.PerformClick();
            Check(asked == 2 && sent[^1].GatewaySettings is { Clear: true, Config: null, Keys.Count: 0 }, "clear all");
            // The answer came between two frames, so no busy view was seen.
            dialog.Display(new() { Supported = true, Config = new() });
            Check(Find<ListBox>(dialog, "GatewayList").Items.Count == 0 && !name.Enabled && translation.Text == "Default" && translation.Items.Count == 1 &&
                  Find<Label>(dialog, "LlmApiStatus").Text == L.T("llm_saved"), "cleared settings replace the draft");
            Find<Button>(dialog, "LlmApiSave").PerformClick();
            Check(sent[^1].GatewaySettings.Config.Revision == "", "empty settings can be saved again");
        });

        // A host that stores nothing answers Clear all with the same empty settings.
        Dialog(new() { Supported = true, Config = new() }, ax: false, () => true, (dialog, sent) =>
        {
            Find<Button>(dialog, "GatewayAdd").PerformClick();
            Find<TextBox>(dialog, "GatewayName").Text = "Unsaved gateway";
            Find<Button>(dialog, "LlmApiClear").PerformClick();
            Check(sent.Single().GatewaySettings.Clear && Find<ListBox>(dialog, "GatewayList").Items.Count == 0, "Clear all keeps an unsaved gateway");
        });

        // DeepSeek's speech takes no model; the form says so and sends the empty ones as they are.
        Dialog(Configured(), ax: false, never, (dialog, sent) =>
        {
            Find<TabControl>(dialog, "LlmApiTabs").SelectedIndex = 1;
            string note = All(dialog).OfType<Label>().Single(label => label.Text == L.T("llm_services_note")).Text;
            foreach (string named in new[] { "Codex, Claude and DeepSeek", "drafts, replies and reasoning", "https://api.deepseek.com", "stella or tide", "TTS gateway" })
                Check(note.Contains(named), "the note names " + named);
            Find<ComboBox>(dialog, "TtsGateway").SelectedIndex = 1;
            Find<TextBox>(dialog, "TtsVoice").Text = "tide";
            Find<TextBox>(dialog, "AsrModel").Clear();
            Find<Button>(dialog, "LlmApiSave").PerformClick();
            Check(sent.Single().GatewaySettings.Config is { TtsGateway: "gateway-a", TtsModel: "", Voice: "tide", AsrGateway: "gateway-b", AsrModel: "" },
                  "speech without a model");
        });

        // Settings that were never read cannot be saved, but can be cleared and read again.
        Dialog(new() { Supported = true, Error = "Fixture storage error" }, ax: false, () => true, (dialog, sent) =>
        {
            Check(!Find<Button>(dialog, "LlmApiSave").Enabled && !Find<Button>(dialog, "GatewayAdd").Enabled &&
                  Find<Button>(dialog, "LlmApiClear").Enabled && Find<Label>(dialog, "LlmApiStatus").Text == "Fixture storage error", "nothing was read");
            Find<Button>(dialog, "LlmApiReload").PerformClick();
            Check(sent.Single().Navigate.Screen == Muster.App.Screen.Settings, "read again");
            dialog.Display(Configured());
            Check(Find<Button>(dialog, "LlmApiSave").Enabled && Find<TextBox>(dialog, "GatewayName").Text == "Fixture gateway", "the first answer fills the form");
        });

        var lines = string.Join("\n", LlmApiDialog.Describe(Configured(), ax: false));
        Check(lines.Contains("Fixture gateway    https://api.example.com") && lines.Contains("Translation agent    Fixture gateway · fixture-translate") &&
              lines.Contains("Read aloud (TTS)    Default") && lines.Contains("Glossary terms: 2") && !lines.Contains("AX"), "the page's summary");
        foreach (var none in new GatewayView?[] { null, new() })
            Check(LlmApiDialog.Describe(none, ax: false).SequenceEqual(["This device has no API gateway settings."]), "a device without gateway settings says so");
        if (captures != null) Capture(captures);
        Console.WriteLine("Passed the LLM API settings: gateways, write-only keys, services, glossary, refusals, revisions and clearing.");
    }

    static void Capture(string captures)
    {
        using var dialog = new LlmApiDialog(Configured(), false, _ => { }) { StartPosition = FormStartPosition.Manual, Location = new(-20000, -20000) };
        dialog.Show();
        var tabs = (TabControl)dialog.Controls.Find("LlmApiTabs", true).Single();
        for (int page = 0; page < 3; page++)
        {
            tabs.SelectedIndex = page;
            Screenshots.Save(dialog, captures, $"llm-api-{page + 1}.png");
        }
        tabs.SelectedIndex = 0;
        ((TextBox)dialog.Controls.Find("GatewayName", true).Single()).Text = "Edited here";
        var changed = Configured();
        changed.Config.Revision = "revision-9";
        changed.Error = "Fixture error: these settings changed.";
        dialog.Display(changed);
        Screenshots.Save(dialog, captures, "llm-api-conflict.png");
    }
}

internal static class Screenshots
{
    // A form drawn off screen, whole and with its native child controls.
    internal static void Save(Form form, string directory, string name)
    {
        Application.DoEvents();
        using var bitmap = new Bitmap(form.Width, form.Height);
        form.DrawToBitmap(bitmap, new Rectangle(Point.Empty, form.Size));
        bitmap.Save(Path.Combine(directory, name), System.Drawing.Imaging.ImageFormat.Png);
    }
}
