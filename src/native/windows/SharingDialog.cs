using Muster.V1;

namespace Muster.Windows;

internal sealed class SharingDialog : Form
{
    readonly CheckBox agent = Option(L.T("sharing_share_agents"));
    readonly CheckBox terminal = Option(L.T("sharing_share_terminals"));
    readonly CheckBox tasks = Option(L.T("sharing_accept_tasks"));
    readonly CheckBox locked = Option(L.T("sharing_allow_locked"));
    readonly CheckBox clearPorts = Option(L.T("sharing_clear_ports"));
    readonly TextBox origin = new() { Width = 400, AccessibleName = L.T("sharing_web_origin_label"), PlaceholderText = "https://example.org" }; // i18n: example URL
    readonly TextBox apps = new() { Multiline = true, Width = 400, Height = 84,
        AccessibleName = L.T("sharing_app_identifiers"), ScrollBars = ScrollBars.Vertical };
    static CheckBox Option(string text) => new() { AutoSize = true, Text = text };

    public SharingDialog(Policy original, bool basic)
    {
        Text = L.T("sharing_permissions_title");
        StartPosition = FormStartPosition.CenterParent;
        ClientSize = new Size(470, 440);
        var fields = new FlowLayoutPanel { Dock = DockStyle.Fill, AutoScroll = true,
            FlowDirection = FlowDirection.TopDown, WrapContents = false, Padding = new Padding(16) };
        agent.Checked = original.OfferAgent;
        terminal.Checked = original.OfferTerminal;
        tasks.Checked = original.OfferTasks;
        locked.Checked = original.AllowLockedControl;
        origin.Text = original.WebWindow?.Origin ?? "";
        apps.Lines = original.AxAllowlist.ToArray();
        fields.Controls.AddRange([agent, terminal,
            new Label { Text = L.T("sharing_terminal_hint"), AutoSize = true, MaximumSize = new Size(400, 0),
                ForeColor = WorkspaceStyle.Muted, Font = WorkspaceStyle.SecondaryFont },
            tasks, locked,
            new Label { Text = L.T("sharing_web_origin_hint"), AutoSize = true }, origin,
            new Label { Text = L.T("sharing_app_identifiers_hint"), AutoSize = true }, apps]);
        if (basic && original.OpenPorts.Count > 0)
        {
            fields.Controls.Add(new Label { Text = L.F("sharing_saved_ports", string.Join(", ", original.OpenPorts)),
                AutoSize = true, MaximumSize = new Size(400, 0) });
            fields.Controls.Add(clearPorts);
        }
        var buttons = new FlowLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true,
            FlowDirection = FlowDirection.RightToLeft, Padding = new Padding(8) };
        var save = new Button { Text = L.T("common_save"), DialogResult = DialogResult.OK, AutoSize = true };
        var cancel = new Button { Text = L.T("common_cancel"), DialogResult = DialogResult.Cancel, AutoSize = true };
        buttons.Controls.AddRange([save, cancel]);
        Controls.Add(fields);
        Controls.Add(buttons);
        AcceptButton = save;
        CancelButton = cancel;
    }

    public Policy Apply(Policy original)
    {
        var policy = original.Clone();
        if (clearPorts.Checked) policy.OpenPorts.Clear();
        policy.OfferAgent = agent.Checked;
        policy.OfferTerminal = terminal.Checked;
        policy.OfferTasks = tasks.Checked;
        policy.AllowLockedControl = locked.Checked;
        string updatedOrigin = origin.Text.Trim();
        if ((original.WebWindow?.Origin ?? "") != updatedOrigin)
            policy.WebWindow = updatedOrigin.Length == 0 ? null : new() { Origin = updatedOrigin };
        policy.AxAllowlist.Clear();
        policy.AxAllowlist.Add(apps.Lines.Select(line => line.Trim()).Where(line => line.Length > 0));
        return policy;
    }
}
