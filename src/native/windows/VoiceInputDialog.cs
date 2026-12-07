using Muster.App;
using Muster.V1;
using VoiceAction = Muster.V1.VoiceInputRequest.Types.Action;

namespace Muster.Windows;

// The owner's own speech-to-text service (ADR 0377), opened from the
// composer's microphone before voice input is set up (ADR 0389). Presets
// fill the fields, the key is write-only, and Shared Rust validates, stores
// and tests; the dialog closes once Rust reports the microphone available.
internal sealed class VoiceInputDialog : Form
{
    sealed record Choice(string Id, string Label)
    {
        public override string ToString() => Label;
    }

    readonly Action<Intent> send;
    readonly ComboBox preset = new() { Name = "VoicePreset", AccessibleName = "服务", Dock = DockStyle.Fill,
        DropDownStyle = ComboBoxStyle.DropDownList };
    readonly TextBox baseUrl = Field("VoiceBaseUrl", "API 地址"), model = Field("VoiceModel", "模型"),
        language = Field("VoiceLanguage", "语言"), apiKey = Field("VoiceApiKey", "API Key");
    readonly CheckBox enabled = new() { Name = "VoiceEnabled", Text = "在输入框显示麦克风", AutoSize = true, Checked = true };
    readonly Button save = Command("VoiceSave", "保存"), test = Command("VoiceTest", "测试连接"),
        clearKey = Command("VoiceClearKey", "删除 API Key");
    readonly Label message = Note("VoiceMessage"), hint = Note("VoiceHint");
    readonly TableLayoutPanel settings = new() { Name = "VoiceSettings", Dock = DockStyle.Top, AutoSize = true, ColumnCount = 2 };
    readonly Control[] openai;
    VoiceInputStatus status = new();
    string chosen = "custom", format = "openai";
    bool loaded, rendering;

    static TextBox Field(string name, string label) => new() { Name = name, AccessibleName = label, Dock = DockStyle.Fill };
    static Button Command(string name, string text) => new() { Name = name, Text = text, AutoSize = true };
    static Label Note(string name) => new() { Name = name, AutoSize = true, Dock = DockStyle.Top,
        ForeColor = WorkspaceStyle.Muted, Padding = new Padding(0, 6, 0, 0), MaximumSize = new Size(400, 0) };

    public VoiceInputDialog(VoiceInputStatus? status, Action<Intent> send)
    {
        this.send = send;
        Text = "语音输入";
        StartPosition = FormStartPosition.CenterParent;
        MinimizeBox = MaximizeBox = false;
        ShowInTaskbar = false;
        AutoScaleDimensions = new SizeF(96, 96);
        AutoScaleMode = AutoScaleMode.Dpi;
        ClientSize = new Size(440, 360);
        MinimumSize = new Size(340, 220);
        Padding = new Padding(14);
        apiKey.UseSystemPasswordChar = true;
        model.PlaceholderText = "语音转文字模型";
        language.PlaceholderText = "可选，如 zh 或 en；留空自动识别";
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
        Row("服务", preset);
        Row("API 地址", baseUrl);
        openai = [Row("模型", model), model, Row("语言", language), language];
        Row("API Key", apiKey);
        settings.Controls.Add(enabled, 1, settings.RowCount++);
        var commands = new FlowLayoutPanel { AutoSize = true, Dock = DockStyle.Fill, Margin = Padding.Empty };
        commands.Controls.AddRange([save, test, clearKey]);
        settings.Controls.Add(commands, 1, settings.RowCount++);
        var done = new Button { Text = "完成", AutoSize = true, DialogResult = DialogResult.Cancel };
        var buttons = new FlowLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true, FlowDirection = FlowDirection.RightToLeft };
        buttons.Controls.Add(done);
        Controls.AddRange([hint, message, settings, buttons]);
        CancelButton = done;
        preset.SelectedIndexChanged += (_, _) =>
        {
            if (!rendering && preset.SelectedItem is Choice choice) Choose(choice.Id);
        };
        save.Click += (_, _) => Save();
        test.Click += (_, _) => send(new() { VoiceInput = new() { Action = VoiceAction.Test } });
        clearKey.Click += (_, _) =>
        {
            apiKey.Clear();
            enabled.Checked = false;
            send(new() { VoiceInput = new() { Action = VoiceAction.ClearKey } });
        };
        Shown += (_, _) => send(new() { VoiceInput = new() { Action = VoiceAction.Get } });
        Resize += (_, _) => message.MaximumSize = hint.MaximumSize =
            new Size(Math.Max(1, ClientSize.Width - Padding.Horizontal), 0);
        Display(status, false);
    }

    VoiceInputPreset? Current => status.Presets.FirstOrDefault(p => p.Id == chosen);

    // A preset fills the fields; Custom keeps what is typed.
    void Choose(string id)
    {
        chosen = id;
        if (status.Presets.FirstOrDefault(p => p.Id == id) is {} next)
        {
            format = next.ApiFormat.Length == 0 ? "openai" : next.ApiFormat;
            if (next.BaseUrl.Length > 0) baseUrl.Text = next.BaseUrl;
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
        baseUrl.PlaceholderText = Current is { BaseUrl.Length: > 0 } url ? url.BaseUrl : "https://example.com/v1";
        hint.Text = Current?.Hint ?? "";
        hint.Visible = hint.Text.Length > 0 && status.Supported;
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

    public void Display(VoiceInputStatus? next, bool ready)
    {
        if (ready)
        {
            DialogResult = DialogResult.OK;
            return;
        }
        status = next ?? new();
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
        settings.Visible = status.Supported;
        apiKey.PlaceholderText = status.KeyStored ? "已保存；留空则保留" : "必填";
        save.Enabled = !status.Busy;
        test.Enabled = !status.Busy && status.KeyStored && status.BaseUrl.Length > 0;
        clearKey.Visible = status.KeyStored;
        clearKey.Enabled = !status.Busy;
        message.Text = status.Message;
        message.Visible = status.Message.Length > 0;
    }
}
