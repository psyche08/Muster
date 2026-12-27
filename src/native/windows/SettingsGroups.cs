using Muster.App;

namespace Muster.Windows;

internal enum SettingsGroup { Members, Sharing, Network, Device, Appearance, LlmApi, Updates }

// The Settings pages. Every entry carries its page, so one that is offered
// only sometimes cannot shift the meaning of the others.
internal sealed class SettingsGroups : ListBox
{
    sealed record Entry(SettingsGroup Group, string Label)
    {
        public override string ToString() => Label;
    }

    readonly Entry[] pages = [
        new(SettingsGroup.Members, L.T("settings_group_members")), new(SettingsGroup.Sharing, L.T("settings_group_sharing")),
        new(SettingsGroup.Network, L.T("common_network")), new(SettingsGroup.Device, L.T("settings_group_device")),
        new(SettingsGroup.Appearance, L.T("settings_group_appearance")),
        new(SettingsGroup.LlmApi, "LLM API"), // i18n: the same in both languages
        new(SettingsGroup.Updates, L.T("settings_group_updates"))];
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
        Offer(llmApi: false);
    }

    public SettingsGroup Current => ((Entry)SelectedItem!).Group;

    // A page that is not offered leaves the selection alone.
    public void Choose(SettingsGroup group)
    {
        if (Items.Cast<Entry>().FirstOrDefault(entry => entry.Group == group) is {} entry) SelectedItem = entry;
    }

    // Shows the pages this view offers, then the one Rust asks for, once per
    // request: a later view repeats the request and must not undo a choice.
    public void Display(ViewModel view)
    {
        displaying = true;
        try
        {
            Offer(view.Gateway?.Supported == true);
            if (view.SettingsSection is not {} target || target.Id == followed) return;
            followed = target.Id;
            if (Page(target.Section) is {} page) Choose(page);
        }
        finally { displaying = false; }
    }

    // The Mac's General holds the appearance choices; the other sections
    // without a page here are macOS features.
    static SettingsGroup? Page(SettingsSection section) => section switch
    {
        SettingsSection.General => SettingsGroup.Appearance,
        SettingsSection.Members => SettingsGroup.Members,
        SettingsSection.Access => SettingsGroup.Sharing,
        SettingsSection.Network => SettingsGroup.Network,
        SettingsSection.ThisDevice => SettingsGroup.Device,
        SettingsSection.LlmApi => SettingsGroup.LlmApi,
        _ => null
    };

    void Offer(bool llmApi)
    {
        var offered = pages.Where(entry => llmApi || entry.Group != SettingsGroup.LlmApi).ToArray();
        if (Items.Cast<Entry>().SequenceEqual(offered)) return;
        var selected = SelectedItem as Entry;
        BeginUpdate();
        Items.Clear();
        Items.AddRange(offered);
        SelectedItem = selected != null && offered.Contains(selected) ? selected : pages[0];
        EndUpdate();
    }

    protected override void OnSelectedIndexChanged(EventArgs e)
    {
        base.OnSelectedIndexChanged(e);
        if (!displaying && SelectedItem != null) Chosen?.Invoke();
    }
}
