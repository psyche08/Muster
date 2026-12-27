using Muster.App;
using Muster.V1;

namespace Muster.Windows;

internal sealed class ServiceGrantsDialog : Form
{
    sealed record Choice(string Scope, string Label)
    {
        public override string ToString() => Label;
    }

    readonly ComboBox audience = new() { DropDownStyle = ComboBoxStyle.DropDownList, Dock = DockStyle.Fill };
    readonly FlowLayoutPanel rows = new() { Dock = DockStyle.Fill, FlowDirection = FlowDirection.TopDown,
        WrapContents = false, AutoScroll = true };
    readonly List<DeviceGrant> rules;
    readonly MemberView[] members;
    readonly string wholeScope, placeholder;
    // The agents Rust offers for the agents service; null for the others.
    readonly AgentControlChoice[]? agents;

    public GrantSet? Grants => audience.SelectedIndex switch
    {
        1 => new() { AllDevices = true, Rules = { rules } },
        2 => new() { Rules = { rules } },
        _ => null,
    };

    // title: the window title, such as "Agents access rules".
    public ServiceGrantsDialog(string title, string wholeScope, string placeholder,
                               IEnumerable<MemberView> members, GrantSet? initial,
                               IEnumerable<AgentControlChoice>? agents = null)
    {
        this.agents = agents?.ToArray();
        this.wholeScope = wholeScope;
        this.placeholder = placeholder;
        this.members = members.ToArray();
        rules = initial?.Rules.Select(rule => rule.Clone()).ToList() ?? [];
        Text = title;
        StartPosition = FormStartPosition.CenterParent;
        ClientSize = LogicalToDeviceUnits(new Size(500, 520));
        MinimumSize = LogicalToDeviceUnits(new Size(425, 300));
        var layout = new TableLayoutPanel { Dock = DockStyle.Fill, Padding = new Padding(12),
            RowCount = 3, ColumnCount = 1 };
        layout.ColumnStyles.Add(new(SizeType.Percent, 100));
        layout.RowStyles.Add(new(SizeType.AutoSize));
        layout.RowStyles.Add(new(SizeType.Percent, 100));
        layout.RowStyles.Add(new(SizeType.AutoSize));
        audience.AccessibleName = L.T("sharing_allow_access_for");
        audience.Items.AddRange([this.agents == null ? L.T("sharing_existing_policy") : L.T("sharing_member_permissions"),
            wholeScope == "desktop.mouse" ? L.T("sharing_all_paired_desktops") : L.T("sharing_all_paired_devices"), L.T("sharing_assigned_devices")]);
        audience.SelectedIndex = initial == null ? 0 : initial.AllDevices ? 1 : 2;
        audience.SelectedIndexChanged += (_, _) => RenderRules();
        layout.Controls.Add(audience, 0, 0);
        layout.Controls.Add(rows, 0, 1);
        var buttons = new FlowLayoutPanel { AutoSize = true, Anchor = AnchorStyles.Right, WrapContents = false };
        var save = new Button { Text = L.T("common_save"), AutoSize = true, DialogResult = DialogResult.OK };
        var cancel = new Button { Text = L.T("common_cancel"), AutoSize = true, DialogResult = DialogResult.Cancel };
        buttons.Controls.Add(save);
        buttons.Controls.Add(cancel);
        layout.Controls.Add(buttons, 0, 2);
        Controls.Add(layout);
        AcceptButton = save;
        CancelButton = cancel;
        RenderRules();
    }

    void RenderRules()
    {
        rows.SuspendLayout();
        while (rows.Controls.Count > 0) rows.Controls[0].Dispose();
        if (audience.SelectedIndex == 2)
        {
            foreach (var rule in rules.Where(rule => placeholder.Length > 0 || rule.Scope == wholeScope))
                AddRuleRow(rule);
            var add = new Button { Text = L.T("sharing_add_rule"), AutoSize = true };
            add.Click += (_, _) =>
            {
                rules.Add(new DeviceGrant { Scope = wholeScope });
                RenderRules();
            };
            rows.Controls.Add(add);
        }
        rows.ResumeLayout();
    }

    void AddRuleRow(DeviceGrant rule)
    {
        var group = new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.TopDown,
            WrapContents = false, Padding = new Padding(4, 8, 4, 8) };
        if (agents != null)
            group.Controls.Add(AgentPicker(rule, agents));
        else if (placeholder.Length == 0)
            group.Controls.Add(new Label { Text = L.T("sharing_whole_network"), AutoSize = true });
        else
        {
            var selector = new ComboBox { AccessibleName = L.T("sharing_service_selector"), Width = LogicalToDeviceUnits(365),
                DropDownStyle = wholeScope is "desktop.mouse" or "terminals" ? ComboBoxStyle.DropDownList : ComboBoxStyle.DropDown };
            string[] choices = wholeScope switch
            {
                "desktop.mouse" => ["desktop.view", "desktop.mouse"],
                "terminals" => ["terminals", "terminal.view", "terminal.control"],
                _ => [wholeScope]
            };
            selector.Items.AddRange(choices);
            if (!selector.Items.Contains(rule.Scope)) selector.Items.Add(rule.Scope);
            selector.SelectedItem = rule.Scope;
            if (selector.DropDownStyle == ComboBoxStyle.DropDown)
                group.Controls.Add(new Label { AutoSize = true, Text = placeholder });
            selector.TextChanged += (_, _) => rule.Scope = selector.Text.Trim();
            group.Controls.Add(selector);
            if (wholeScope == "desktop.mouse")
            {
                // desktop.mouse is control: mouse and keyboard together.
                rule.Keyboard = false;
                group.Controls.Add(new Label { AutoSize = true,
                    Text = L.F("sharing_desktop_mouse_note", "desktop.mouse") });
            }
        }
        foreach (var member in members)
        {
            var box = new CheckBox { Text = member.Name, AutoSize = true, UseMnemonic = false,
                Checked = rule.DeviceIds.Contains(member.DeviceId) };
            box.CheckedChanged += (_, _) =>
            {
                rule.DeviceIds.Remove(member.DeviceId);
                if (box.Checked) rule.DeviceIds.Add(member.DeviceId);
            };
            group.Controls.Add(box);
        }
        var remove = new Button { Text = L.T("sharing_remove_rule"), AutoSize = true };
        remove.Click += (_, _) =>
        {
            rules.Remove(rule);
            RenderRules();
        };
        group.Controls.Add(remove);
        rows.Controls.Add(group);
    }

    // Every agent Rust offers, CLIs included, by its label. A stored scope it
    // does not offer stays listed as it is, so saving never drops the rule.
    ComboBox AgentPicker(DeviceGrant rule, AgentControlChoice[] agents)
    {
        var picker = new ComboBox { Name = "AgentScope", AccessibleName = L.T("sharing_service_selector"),
            Width = LogicalToDeviceUnits(365), DropDownStyle = ComboBoxStyle.DropDownList };
        var choices = agents.Select(agent => new Choice(agent.Scope, agent.Label))
            .Prepend(new(wholeScope, L.T("sharing_all_agents"))).ToList();
        if (choices.All(choice => choice.Scope != rule.Scope)) choices.Add(new(rule.Scope, rule.Scope));
        picker.Items.AddRange(choices.ToArray());
        picker.SelectedIndex = choices.FindIndex(choice => choice.Scope == rule.Scope);
        picker.SelectedIndexChanged += (_, _) => { if (picker.SelectedItem is Choice choice) rule.Scope = choice.Scope; };
        return picker;
    }
}
