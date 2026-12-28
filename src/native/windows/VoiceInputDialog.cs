using Muster.App;
using Muster.V1;
using VoiceAction = Muster.V1.VoiceInputRequest.Types.Action;

namespace Muster.Windows;

// The owner's own speech-to-text service (ADR 0010), opened from the
// composer's microphone before voice input is set up (ADR 0020) or from
// Settings. Presets fill the fields, the key is write-only, and Shared Rust
// validates, stores and tests; the composer's dialog closes once Rust reports
// the microphone available, the one from Settings stays for further changes.
// In a conversation whose host recognizes speech itself, the composer's dialog
// only turns the microphone on.
internal sealed class VoiceInputDialog : Form
{
    sealed record Choice(string Id, string Label)
    {
        public override string ToString() => Label;
    }

    readonly Action<Intent> send;
    readonly bool closesWhenReady;
    readonly ComboBox preset = new() { Name = "VoicePreset", AccessibleName = L.T("voice_service"), Dock = DockStyle.Fill,
        DropDownStyle = ComboBoxStyle.DropDownList };
    readonly TextBox baseUrl = Field("VoiceBaseUrl", L.T("voice_api_url")), model = Field("VoiceModel", L.T("chat_options_model")),
        language = Field("VoiceLanguage", L.T("voice_language")), apiKey = Field("VoiceApiKey", L.T("voice_api_key"));
    readonly CheckBox enabled = new() { Name = "VoiceEnabled", Text = L.T("voice_show_microphone"), AutoSize = true, Checked = true };
    readonly Button save = Command("VoiceSave", L.T("common_save")), test = Command("VoiceTest", L.T("voice_test")),
        clearKey = Command("VoiceClearKey", L.T("voice_delete_key")), enable = Command("VoiceEnable", L.T("voice_enable_microphone"));
    readonly Label message = Note("VoiceMessage"), hint = Note("VoiceHint"), route = Note("VoiceRoute");
    readonly TableLayoutPanel settings = new() { Name = "VoiceSettings", Dock = DockStyle.Top, AutoSize = true, ColumnCount = 2 };
    readonly FlowLayoutPanel gateway = new() { Name = "VoiceGateway", Dock = DockStyle.Top, AutoSize = true };
    readonly Control[] openai;
    VoiceInputStatus status = new();
    string chosen = "custom", format = "openai";
    bool loaded, rendering, hostHears;

    static TextBox Field(string name, string label) => new() { Name = name, AccessibleName = label, Dock = DockStyle.Fill };
    static Button Command(string name, string text) => new() { Name = name, Text = text, AutoSize = true,
        AutoSizeMode = AutoSizeMode.GrowAndShrink };
    static Label Note(string name) => new() { Name = name, AutoSize = true, Dock = DockStyle.Top,
        ForeColor = WorkspaceStyle.Muted, Padding = new Padding(0, 6, 0, 0), MaximumSize = new Size(400, 0) };

    public VoiceInputDialog(VoiceInputStatus? status, Action<Intent> send, bool closesWhenReady = true, bool gatewayAsr = false)
    {
        this.send = send;
        this.closesWhenReady = closesWhenReady;
        SuspendLayout();
        Text = L.T("voice_title");
        StartPosition = FormStartPosition.CenterParent;
        MinimizeBox = MaximizeBox = false;
        ShowInTaskbar = false;
        AutoScaleDimensions = new SizeF(96, 96);
        AutoScaleMode = AutoScaleMode.Dpi;
        ClientSize = new Size(440, 400);
        MinimumSize = new Size(340, 220);
        Padding = new Padding(14);
        apiKey.UseSystemPasswordChar = true;
        model.PlaceholderText = L.T("voice_model_placeholder");
        language.PlaceholderText = L.T("voice_language_placeholder");
        settings.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
        settings.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        Control Row(string label, Control field)
        {
            int row = settings.RowCount++;
            settings.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            var caption = new Label { Text = label, AutoSize = true, Anchor = AnchorStyles.Left };
            settings.Controls.Add(caption, 0, row);
            settings.Controls.Add(field, 1, row);
            return caption;
        }
        Row(L.T("voice_service"), preset);
        Row(L.T("voice_api_url"), baseUrl);
        openai = [Row(L.T("chat_options_model"), model), model, Row(L.T("voice_language"), language), language];
        Row(L.T("voice_api_key"), apiKey);
        settings.Controls.Add(enabled, 1, settings.RowCount++);
        var commands = new FlowLayoutPanel { AutoSize = true, Dock = DockStyle.Fill, Margin = Padding.Empty };
        commands.Controls.AddRange([save, test, clearKey]);
        settings.Controls.Add(commands, 1, settings.RowCount++);
        var done = Command("VoiceDone", L.T("common_done"));
        done.DialogResult = DialogResult.Cancel;
        var buttons = new FlowLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true, FlowDirection = FlowDirection.RightToLeft };
        buttons.Controls.Add(done);
        gateway.Controls.Add(enable);
        Controls.AddRange([route, hint, message, gateway, settings, buttons]);
        CancelButton = done;
        preset.SelectedIndexChanged += (_, _) =>
        {
            if (!rendering && preset.SelectedItem is Choice choice) Choose(choice.Id);
        };
        foreach (var field in new[] { baseUrl, model, language, apiKey }) field.TextChanged += (_, _) => ShowCommands();
        enabled.CheckedChanged += (_, _) => ShowCommands();
        save.Click += (_, _) => Save();
        // The stored service stays as it is: the host's gateway hears the recording. One without its key cannot be
        // turned on; naming none tells Rust that none is needed.
        enable.Click += (_, _) =>
        {
            if (this.status.Busy) return;
            send(new() { VoiceInput = new() { Action = VoiceAction.Save, Enabled = true, ApiFormat = this.status.ApiFormat,
                BaseUrl = this.status.KeyStored ? this.status.BaseUrl : "", Model = this.status.Model, Language = this.status.Language } });
        };
        test.Click += (_, _) => send(new() { VoiceInput = new() { Action = VoiceAction.Test } });
        clearKey.Click += (_, _) =>
        {
            apiKey.Clear();
            enabled.Checked = false;
            send(new() { VoiceInput = new() { Action = VoiceAction.ClearKey } });
        };
        Shown += (_, _) => send(new() { VoiceInput = new() { Action = VoiceAction.Get } });
        // Also once loaded: scaling for the display's DPI has scaled the first widths too.
        Resize += (_, _) => WrapNotes();
        Load += (_, _) => WrapNotes();
        Display(status, false, gatewayAsr);
        ResumeLayout(true);
    }

    void WrapNotes() => message.MaximumSize = hint.MaximumSize = route.MaximumSize =
        new Size(Math.Max(1, ClientSize.Width - Padding.Horizontal), 0);

    VoiceInputPreset? Current => status.Presets.FirstOrDefault(p => p.Id == chosen);

    // A preset fills the fields; Custom keeps what is typed. A key typed for one service never goes to another.
    void Choose(string id)
    {
        chosen = id;
        if (status.Presets.FirstOrDefault(p => p.Id == id) is {} next)
        {
            format = next.ApiFormat.Length == 0 ? "openai" : next.ApiFormat;
            if (next.BaseUrl.Length > 0 && next.BaseUrl != baseUrl.Text.Trim())
            {
                apiKey.Clear();
                baseUrl.Text = next.BaseUrl;
            }
            if (id != "custom") model.Text = next.Model;
            if (format != "openai") language.Text = "";
        }
        ShowPreset();
    }

    void ShowPreset()
    {
        bool was = rendering;
        rendering = true;
        try { preset.SelectedIndex = preset.Items.Cast<Choice>().ToList().FindIndex(c => c.Id == chosen); }
        finally { rendering = was; }
        foreach (var control in openai) control.Visible = format == "openai";
        baseUrl.PlaceholderText = Current is { BaseUrl.Length: > 0 } url ? url.BaseUrl : "https://example.com/v1"; // i18n: example URL
        hint.Text = Current?.Hint ?? "";
        hint.Visible = hint.Text.Length > 0 && status.Supported && !hostHears;
        ShowCommands();
    }

    bool Edits => enabled.Checked != status.Enabled || format != status.ApiFormat || baseUrl.Text.Trim() != status.BaseUrl ||
        model.Text.Trim() != status.Model || language.Text.Trim() != status.Language || apiKey.TextLength > 0;

    void ShowCommands()
    {
        save.Enabled = clearKey.Enabled = !status.Busy;
        // Rust tests the saved service, which must be the one on screen.
        test.Enabled = !status.Busy && status.KeyStored && status.BaseUrl.Length > 0 && !Edits;
        // Disabling the focused button would hand the keyboard to Done.
        enable.Enabled = !status.Busy && status.Presets.Count > 0 || enable.Focused;
        // Rust sends the stored key only to the address it was saved for.
        apiKey.PlaceholderText = status.KeyStored && baseUrl.Text.Trim().TrimEnd('/') == status.KeyBaseUrl
            ? L.T("voice_key_saved") : L.T("voice_key_required");
    }

    void Restore()
    {
        if (loaded || status.Presets.Count == 0) return;
        loaded = true;
        if (!status.KeyStored && status.BaseUrl.Length == 0)
        {
            Choose(status.Presets[0].Id);
            return;
        }
        format = status.ApiFormat.Length == 0 ? "openai" : status.ApiFormat;
        baseUrl.Text = status.BaseUrl;
        model.Text = status.Model;
        language.Text = status.Language;
        enabled.Checked = status.Enabled;
        chosen = status.Presets.FirstOrDefault(p => p.Id != "custom" && p.ApiFormat == format && p.BaseUrl == baseUrl.Text)?.Id
            ?? "custom";
        ShowPreset();
    }

    void Save()
    {
        string key = apiKey.Text;
        apiKey.Clear();
        loaded = true;
        send(new() { VoiceInput = new() { Action = VoiceAction.Save, Enabled = enabled.Checked, ApiFormat = format,
            BaseUrl = baseUrl.Text.Trim(), Model = model.Text.Trim(), Language = language.Text.Trim(), ApiKey = key } });
    }

    // `gatewayAsr`: the open conversation's host recognizes speech itself. Settings always edits this device's service.
    public void Display(VoiceInputStatus? next, bool ready, bool gatewayAsr = false)
    {
        if (ready && closesWhenReady)
        {
            DialogResult = DialogResult.OK;
            return;
        }
        status = next ?? new();
        hostHears = gatewayAsr && closesWhenReady;
        var choices = status.Presets.Select(p => new Choice(p.Id, p.Label)).ToArray();
        if (!preset.Items.Cast<Choice>().SequenceEqual(choices))
        {
            rendering = true;
            try
            {
                preset.Items.Clear();
                preset.Items.AddRange(choices);
            }
            finally { rendering = false; }
        }
        Restore();
        ShowPreset();
        settings.Visible = status.Supported && !hostHears;
        gateway.Visible = status.Supported && hostHears;
        route.Visible = status.Supported;
        route.Text = hostHears ? L.T("voice_gateway_note") : L.T("voice_asr_override");
        clearKey.Visible = status.KeyStored;
        message.Text = status.Message;
        message.Visible = status.Message.Length > 0;
    }
}
