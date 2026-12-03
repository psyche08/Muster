using Muster.App;
using Muster.V1;

namespace Muster.Windows;

internal sealed class AgentSessionDialog : Form
{
    readonly ComboBox device = Picker("Device"), provider = Picker("Provider");
    readonly TextBox directory = new() { Name = "Directory", Dock = DockStyle.Fill };
    readonly TextBox prompt = new() { Name = "Prompt", Dock = DockStyle.Fill, Multiline = true,
                                      AcceptsReturn = true, ScrollBars = ScrollBars.Vertical };
    readonly TextBox catbossModel = new() { Name = "CatBossModel", Dock = DockStyle.Fill };
    readonly bool desktop;

    static ComboBox Picker(string name) => new()
        { Name = name, Dock = DockStyle.Fill, DropDownStyle = ComboBoxStyle.DropDownList };

    public AgentSessionDialog(AgentsView agents, bool desktop)
    {
        SuspendLayout();
        this.desktop = desktop;
        Text = desktop ? "New desktop session" : "New CLI session";
        StartPosition = FormStartPosition.CenterParent;
        MinimizeBox = MaximizeBox = false;
        ShowInTaskbar = false;
        AutoScaleDimensions = new SizeF(96, 96);
        AutoScaleMode = AutoScaleMode.Dpi;
        ClientSize = new Size(480, desktop ? 410 : 325);
        MinimumSize = new Size(340, 230);
        var viewport = new Panel { Dock = DockStyle.Fill, AutoScroll = true };
        var fields = new TableLayoutPanel { Dock = DockStyle.Top, Padding = new Padding(14),
                                            ColumnCount = 1, AutoSize = true, AutoSizeMode = AutoSizeMode.GrowAndShrink };
        viewport.Controls.Add(fields);
        fields.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        void Add(Control control)
        {
            int row = fields.RowCount++;
            fields.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            fields.Controls.Add(control, 0, row);
        }
        void Field(string label, Control control)
        {
            Add(new Label { Text = label, AutoSize = true });
            control.AccessibleName = label;
            Add(control);
        }
        Field(desktop ? "Mac" : "Device", device);
        Field(desktop ? "App" : "CLI agent", provider);
        Field("Absolute directory on the selected device", directory);
        if (!desktop) Field("CatBoss model ID (optional)", catbossModel);
        if (desktop)
        {
            prompt.MinimumSize = new Size(0, 80);
            Field("First message", prompt);
        }
        Add(new Label { Text = desktop
            ? "Create and send opens a Code session on the selected Mac and sends the first message."
            : "Leave the model empty to use the CLI’s usual account. A CatBoss session uses the gateway on the selected device.",
            AutoSize = true, MaximumSize = new Size(430, 0) });

        var buttons = new FlowLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true,
                                           FlowDirection = FlowDirection.RightToLeft, Padding = new Padding(6) };
        var submit = new Button { Name = "Submit", Text = desktop ? "Create and send" : "Create",
                                  DialogResult = DialogResult.OK, AutoSize = true };
        var cancel = new Button { Text = "Cancel", DialogResult = DialogResult.Cancel, AutoSize = true };
        buttons.Controls.Add(submit);
        buttons.Controls.Add(cancel);
        Controls.Add(viewport);
        Controls.Add(buttons);
        CancelButton = cancel;
        if (!desktop) AcceptButton = submit;

        var draft = desktop ? agents.NativeCreateDraft : null;
        device.DisplayMember = nameof(MemberView.Name);
        device.Items.AddRange((desktop ? agents.NativeCreateHosts : agents.CreateHosts).ToArray());
        if (!desktop)
        {
            provider.FormattingEnabled = true;
            provider.Format += (_, e) => {
                if (e.ListItem is string key && agents.CreateAgentLabels.TryGetValue(key, out var title))
                    e.Value = title;
            };
        }
        provider.Items.AddRange((desktop ? agents.NativeCreateApps : agents.CreateAgents).ToArray());
        if (draft != null)
        {
            device.SelectedItem = device.Items.Cast<MemberView>().FirstOrDefault(m => m.DeviceId == draft.DeviceId);
            provider.SelectedItem = draft.Provider;
            directory.Text = draft.Directory;
            prompt.Text = draft.Prompt;
        }
        else
        {
            if (device.Items.Count > 0) device.SelectedIndex = 0;
            if (provider.Items.Count > 0) provider.SelectedIndex = 0;
        }
        void EnableSubmit() => submit.Enabled = device.SelectedItem != null && provider.SelectedItem != null
            && !string.IsNullOrWhiteSpace(directory.Text) && (!desktop || !string.IsNullOrWhiteSpace(prompt.Text));
        device.SelectedIndexChanged += (_, _) => EnableSubmit();
        provider.SelectedIndexChanged += (_, _) => EnableSubmit();
        directory.TextChanged += (_, _) => EnableSubmit();
        prompt.TextChanged += (_, _) => EnableSubmit();
        EnableSubmit();
        ResumeLayout(true);
    }

    public Intent Request()
    {
        string target = ((MemberView)device.SelectedItem!).DeviceId;
        string app = (string)provider.SelectedItem!;
        return desktop
            ? new Intent { NativeCreate = new() { DeviceId = target, Provider = app, Directory = directory.Text, Prompt = prompt.Text } }
            : new Intent { OrcaCreate = new() { DeviceId = target, Agent = app, Directory = directory.Text, CatbossModel = catbossModel.Text } };
    }
}
