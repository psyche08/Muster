using Muster.App;
using Muster.V1;
using Muster.Windows;

internal static class SharingDialogTests
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static IEnumerable<Control> All(Control root) => root.Controls.Cast<Control>().SelectMany(child => All(child).Prepend(child));

    internal static AgentControlChoice[] Agents() => [
        new() { Scope = "agents:codex", Label = "Codex", BundleId = "com.example.codex", Enabled = true },
        new() { Scope = "agents:claude", Label = "Claude", BundleId = "com.example.claude" },
        new() { Scope = "agents:codex-cli", Label = "Codex CLI" }];

    public static void Run(string? captures)
    {
        MemberView[] members = [new() { DeviceId = "fixture-m", Name = "Test Mac" }, new() { DeviceId = "fixture-p", Name = "Test phone" }];
        var grants = new GrantSet { Rules = {
            new DeviceGrant { Scope = "agents:codex-cli", DeviceIds = { "fixture-m" } },
            new DeviceGrant { Scope = "agents:retired", DeviceIds = { "fixture-p" } } } };
        using (var dialog = new ServiceGrantsDialog("Agents access rules", "agents", "agents or agents:codex", members, grants, Agents()) { Opacity = 0 })
        {
            NewSessionDialogTests.Modal(dialog, () =>
            {
                ComboBox[] Pickers() => dialog.Controls.Find("AgentScope", true).Cast<ComboBox>().ToArray();
                string[] Options(ComboBox box) => box.Items.Cast<object>().Select(item => item.ToString()!).ToArray();
                var audience = All(dialog).OfType<ComboBox>().Single(box => box.AccessibleName == L.T("sharing_allow_access_for"));
                Check(Options(audience)[0] == "Member permissions" && audience.SelectedIndex == 2, "agents fall back to the member permissions");
                Check(Pickers().Length == 2 && Pickers().All(box => box.DropDownStyle == ComboBoxStyle.DropDownList) &&
                      Options(Pickers()[0]).SequenceEqual(["All agents", "Codex", "Claude", "Codex CLI"]) && Pickers()[0].Text == "Codex CLI",
                      "a rule names an agent, CLIs included");
                Check(Options(Pickers()[1]).SequenceEqual(["All agents", "Codex", "Claude", "Codex CLI", "agents:retired"]) &&
                      Pickers()[1].Text == "agents:retired", "a stored scope Rust does not offer stays as it is");
                Check(dialog.Grants!.Equals(grants), "showing the rules changes none");
                Pickers()[0].SelectedIndex = 1;
                All(dialog).OfType<Button>().Single(button => button.Text == "Add rule").PerformClick();
                Check(Pickers()[2].Text == "All agents", "a new rule covers all agents");
                All(dialog).OfType<CheckBox>().Last(box => box.Text == "Test phone").Checked = true;
                Check(dialog.Grants!.Rules.Select(rule => rule.Scope).SequenceEqual(["agents:codex", "agents:retired", "agents"]) &&
                      dialog.Grants.Rules[2].DeviceIds.SequenceEqual(["fixture-p"]), "the chosen scopes are sent");
            });
        }
        using (var dialog = new ServiceGrantsDialog("Terminals access rules", "terminals", "terminals", members, null) { Opacity = 0 })
            NewSessionDialogTests.Modal(dialog, () => Check(dialog.Grants == null &&
                All(dialog).OfType<ComboBox>().Single().Items[0]!.ToString() == "Existing policy", "other services keep their own words"));

        var policy = new Policy { OfferAgent = true, AxAllowlist = { "com.example.other", "com.example.codex" } };
        T Named<T>(Form form, string text) where T : Control => All(form).OfType<T>().Single(control => control.Text == text);
        using (var dialog = new SharingDialog(policy, basic: false, Agents()) { Opacity = 0 })
        {
            NewSessionDialogTests.Modal(dialog, () =>
            {
                var codex = Named<CheckBox>(dialog, "Codex");
                var claude = Named<CheckBox>(dialog, "Claude");
                var others = (TextBox)dialog.Controls.Find("OtherApplications", true).Single();
                Check(codex.Checked && !claude.Checked && All(dialog).OfType<CheckBox>().All(box => box.Text != "Codex CLI"), "one switch per desktop app");
                Check(others.Lines.SequenceEqual(["com.example.other"]) && others.AccessibleName == "Other application identifiers", "the rest are listed by identifier");
                Check(dialog.Apply(policy).Equals(policy), "an untouched form changes nothing");
                claude.Checked = true;
                others.Lines = [" com.example.other ", "", "com.example.new", "com.example.claude"];
                Check(dialog.Apply(policy).AxAllowlist.SequenceEqual(["com.example.other", "com.example.codex", "com.example.claude", "com.example.new"]),
                      "additions follow, each once");
                codex.Checked = false;
                others.Lines = ["com.example.other"];
                Check(dialog.Apply(policy).AxAllowlist.SequenceEqual(["com.example.other", "com.example.claude"]) && policy.AxAllowlist.Count == 2,
                      "only what was unchecked goes, and the original stays");
            });
        }
        if (captures != null) Capture(captures);
        Console.WriteLine("Passed agent choices in the access rules and the sharing permissions.");
    }

    static void Capture(string captures)
    {
        MemberView[] members = [new() { DeviceId = "fixture-m", Name = "Test Mac" }, new() { DeviceId = "fixture-p", Name = "Test phone" }];
        var grants = new GrantSet { Rules = { new DeviceGrant { Scope = "agents:codex-cli", DeviceIds = { "fixture-m" } }, new DeviceGrant { Scope = "agents:retired" } } };
        using var access = new ServiceGrantsDialog(L.F("sharing_access_rules", L.T("common_agents")), "agents", "agents", members, grants, Agents())
            { StartPosition = FormStartPosition.Manual, Location = new(-20000, -20000) };
        access.Show();
        Screenshots.Save(access, captures, "agent-access.png");
        var policy = new Policy { OfferAgent = true, AxAllowlist = { "com.example.other", "com.example.codex" }, OpenPorts = { "tcp/8080" } };
        using var sharing = new SharingDialog(policy, basic: true, Agents()) { StartPosition = FormStartPosition.Manual, Location = new(-20000, -20000) };
        sharing.Show();
        Screenshots.Save(sharing, captures, "sharing-permissions.png");
    }
}
