using Muster.App;
using HandoffAction = Muster.App.AgentHandoff.Types.Action;

namespace Muster.Windows;

// Hands the draft and reading position to the owner's other device, or receives them here (ADR 0005). Rust
// offers it only while exactly one such device exists, and words both actions and what became of them.
internal sealed class HandoffMenu : IDisposable
{
    readonly Font glyph = new("Segoe MDL2 Assets", 12); // i18n: font name
    readonly ToolTip tips = new();
    ChatView? chat;
    public Button Button { get; }
    public event Action<Intent>? Intent;

    public HandoffMenu()
    {
        Button = new WorkspaceButton { Name = "HandoffMenu", Text = "\uE8AB", // i18n: two-way arrows glyph
            AccessibleName = L.T("chat_handoff"), AccessibleRole = AccessibleRole.ButtonMenu, Dock = DockStyle.Left,
            AutoSize = false, Visible = false, Font = glyph, Padding = Padding.Empty,
            BackColor = WorkspaceStyle.Canvas, ForeColor = WorkspaceStyle.Ink };
        tips.SetToolTip(Button, Button.AccessibleName);
        Button.Click += (_, _) => Menu()?.ShowBelow(Button);
    }

    static bool Offered(ChatView? chat) => chat is { HandoffPeer.Length: > 0, HandoffBusy: false, Sending: false, Completing: false };

    /// The menu for the conversation as it is now. A choice made after the conversation or the other device
    /// changed does nothing.
    internal ContextMenuStrip? Menu()
    {
        if (!Offered(chat)) return null;
        var opened = chat!;
        var menu = new ContextMenuStrip();
        void Add(string label, HandoffAction action)
        {
            var item = new ToolStripMenuItem(label.Replace("&", "&&"));
            item.Click += (_, _) =>
            {
                if (Offered(chat) && chat!.HandoffPeer == opened.HandoffPeer && chat.DeviceId == opened.DeviceId &&
                    chat.Session?.Id == opened.Session?.Id)
                    Intent?.Invoke(new() { AgentHandoff = new() { Action = action, Peer = opened.HandoffPeer } });
            };
            menu.Items.Add(item);
        }
        Add(opened.HandoffSave, HandoffAction.Save);
        Add(opened.HandoffReceive, HandoffAction.Receive);
        return menu;
    }

    public void Display(ChatView? open)
    {
        chat = open;
        Button.Visible = open is { HandoffPeer.Length: > 0 };
        Button.Enabled = Offered(open);
    }

    public void Dispose()
    {
        tips.Dispose();
        glyph.Dispose();
    }
}
