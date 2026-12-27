using Muster.App;

namespace Muster.Windows;

internal enum SettingsGroup { Members, Sharing, Network, Device, Appearance, LlmApi, Updates }

// The Settings pages. Every entry carries its page, so its place in the list
// means nothing.
internal sealed class SettingsGroups : ListBox
{
    sealed record Entry(SettingsGroup Group, string Label)
    {
        public override string ToString() => Label;
    }

    bool displaying;
    ulong followed;

    // The person chose another page; never raised for what Display changes.
    public event Action? Chosen;

    public SettingsGroups()
    {
        Name = "SettingsGroups";
        AccessibleName = L.T("settings_categories");
        Dock = DockStyle.Left;
        Width = LogicalToDeviceUnits(160);
        IntegralHeight = false;
        Items.AddRange([
            new Entry(SettingsGroup.Members, L.T("settings_group_members")), new Entry(SettingsGroup.Sharing, L.T("settings_group_sharing")),
            new Entry(SettingsGroup.Network, L.T("common_network")), new Entry(SettingsGroup.Device, L.T("settings_group_device")),
            new Entry(SettingsGroup.Appearance, L.T("settings_group_appearance")),
            // Its translation languages need no gateway.
            new Entry(SettingsGroup.LlmApi, "Agent"), // i18n: the same in both languages
            new Entry(SettingsGroup.Updates, L.T("settings_group_updates"))]);
        SelectedIndex = 0;
    }

    public SettingsGroup Current => ((Entry)SelectedItem!).Group;

    public void Choose(SettingsGroup group) => SelectedItem = Items.Cast<Entry>().Single(entry => entry.Group == group);

    // Shows the page Rust asks for, once per request: a later view repeats
    // the request and must not undo a choice.
    public void Display(ViewModel view)
    {
        if (view.SettingsSection is not {} target || target.Id == followed) return;
        followed = target.Id;
        displaying = true;
        try
        {
            if (Page(target.Section) is {} page) Choose(page);
        }
        finally { displaying = false; }
    }

    // There is no General page here: its old links meant the display choices,
    // now under Appearance. The other sections without a page are macOS features.
    static SettingsGroup? Page(SettingsSection section) => section switch
    {
        SettingsSection.General => SettingsGroup.Appearance,
        SettingsSection.Members => SettingsGroup.Members,
        SettingsSection.Access => SettingsGroup.Sharing,
        SettingsSection.Network => SettingsGroup.Network,
        SettingsSection.ThisDevice => SettingsGroup.Device,
        SettingsSection.Appearance => SettingsGroup.Appearance,
        SettingsSection.LlmApi or SettingsSection.AxAgent => SettingsGroup.LlmApi,
        _ => null
    };

    protected override void OnSelectedIndexChanged(EventArgs e)
    {
        base.OnSelectedIndexChanged(e);
        if (!displaying && SelectedItem != null) Chosen?.Invoke();
    }
}
