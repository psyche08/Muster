using Muster.App;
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
    // The desktop apps Rust names; the box below holds every other identifier.
    readonly CheckBox[] agents;
    readonly TextBox apps = new() { Name = "OtherApplications", Multiline = true, Width = 400, Height = 84,
        AccessibleName = L.T("sharing_app_identifiers"), ScrollBars = ScrollBars.Vertical };
    static CheckBox Option(string text) => new() { AutoSize = true, Text = text };

    public SharingDialog(Policy original, bool basic, IEnumerable<AgentControlChoice> choices)
    {
        agents = choices.Where(choice => choice.BundleId.Length > 0).Select(choice => new CheckBox { Text = choice.Label,
            Tag = choice.BundleId, Checked = choice.Enabled, AutoSize = true, UseMnemonic = false }).ToArray();
        SuspendLayout();
        Text = L.T("sharing_permissions_title");
        StartPosition = FormStartPosition.CenterParent;
        AutoScaleDimensions = new SizeF(96, 96);
        AutoScaleMode = AutoScaleMode.Dpi;
        ClientSize = new Size(470, 560);
        MinimumSize = new Size(360, 300);
        var fields = new FlowLayoutPanel { Dock = DockStyle.Fill, AutoScroll = true,
            FlowDirection = FlowDirection.TopDown, WrapContents = false, Padding = new Padding(16) };
        agent.Checked = original.OfferAgent;
        terminal.Checked = original.OfferTerminal;
        tasks.Checked = original.OfferTasks;
        locked.Checked = original.AllowLockedControl;
        origin.Text = original.WebWindow?.Origin ?? "";
        apps.Lines = original.AxAllowlist.Where(id => agents.All(box => (string)box.Tag! != id)).ToArray();
        fields.Controls.AddRange([agent, terminal,
            new Label { Text = L.T("sharing_terminal_hint"), AutoSize = true, MaximumSize = new Size(400, 0),
                ForeColor = WorkspaceStyle.Muted, Font = WorkspaceStyle.SecondaryFont },
            tasks, locked]);
        if (agents.Length > 0)
        {
            fields.Controls.Add(new Label { Text = L.T("sharing_agent_control"), AutoSize = true, Margin = new Padding(3, 10, 3, 0) });
            fields.Controls.AddRange(agents);
            fields.Controls.Add(new Label { Text = L.T("sharing_agent_control_hint"), AutoSize = true, MaximumSize = new Size(400, 0),
                ForeColor = WorkspaceStyle.Muted, Font = WorkspaceStyle.SecondaryFont });
        }
        fields.Controls.AddRange([
            new Label { Text = L.T("sharing_app_identifiers_hint"), AutoSize = true, Margin = new Padding(3, 8, 3, 0) }, apps,
            new Label { Text = L.T("sharing_web_origin_hint"), AutoSize = true, Margin = new Padding(3, 8, 3, 0) }, origin]);
        if (basic && original.OpenPorts.Count > 0)
        {
            fields.Controls.Add(new Label { Text = L.F("sharing_saved_ports", string.Join(", ", original.OpenPorts)),
                AutoSize = true, MaximumSize = new Size(400, 0) });
            fields.Controls.Add(clearPorts);
        }
        var buttons = new FlowLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true,
            FlowDirection = FlowDirection.RightToLeft, Padding = new Padding(8) };
        var save = new Button { Text = L.T("common_save"), DialogResult = DialogResult.OK, AutoSize = true, AutoSizeMode = AutoSizeMode.GrowAndShrink };
        var cancel = new Button { Text = L.T("common_cancel"), DialogResult = DialogResult.Cancel, AutoSize = true, AutoSizeMode = AutoSizeMode.GrowAndShrink };
        buttons.Controls.AddRange([save, cancel]);
        Controls.Add(fields);
        Controls.Add(buttons);
        AcceptButton = save;
        CancelButton = cancel;
        ResumeLayout(true);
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
        var allowed = agents.Where(box => box.Checked).Select(box => (string)box.Tag!)
            .Concat(apps.Lines.Select(line => line.Trim()).Where(line => line.Length > 0)).Distinct().ToArray();
        // What stays keeps its place, so an untouched list is sent as it was.
        policy.AxAllowlist.Clear();
        policy.AxAllowlist.Add(original.AxAllowlist.Intersect(allowed).Union(allowed));
        return policy;
    }
}
