using Muster.App;
using Organize = Muster.V1.AgentOrganizeRequest.Types.Action;

namespace Muster.Windows;

internal static class AgentRowMenu
{
    // `confirmEnd` asks before End process (ADR 0008), since this menu has no owner window. It gets the row key
    // captured here and answers true only when the user confirmed and Rust still offers End for that key (ADR 0019).
    public static void Populate(ContextMenuStrip menu, AgentCatalogRow row, Action<Intent> send, Func<string, bool> confirmEnd)
    {
        void Item(string label, Intent intent, bool enabled)
        {
            var item = new ToolStripMenuItem(label) { Enabled = enabled };
            item.Click += (_, _) => send(intent);
            menu.Items.Add(item);
        }
        void OrganizeItem(string label, Organize action) =>
            Item(label, new() { AgentOrganize = new() { RowKey = row.Key, Action = action } }, !row.Organizing);

        if (row.CanOrganize)
        {
            if (row.Session.Pinned) OrganizeItem(L.T("agent_unpin"), Organize.Unpin);
            else OrganizeItem(L.T("agent_pin"), Organize.Pin);
        }
        if (row.CanArchive) OrganizeItem(L.T("agent_archive"), Organize.Archive);
        if (row.Session.ParentSessionId.Length > 0)
            Item(L.T("chat_open_parent"), new() { OpenAgent = new()
                { Session = row.Session.ParentSessionId, DeviceId = row.Session.DeviceId } }, true);
        if (row.CanEndProcess)
        {
            string key = row.Key;
            var end = new ToolStripMenuItem(L.T("agent_end_process"));
            end.Click += (_, _) =>
            {
                if (confirmEnd(key)) send(new() { AgentEndProcess = new() { RowKey = key } });
            };
            menu.Items.Add(end);
        }
    }
}
