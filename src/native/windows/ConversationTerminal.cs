using Muster.App;
using SessionAction = Muster.App.SessionTerminalAction.Types.Action;

namespace Muster.Windows;

internal sealed class ConversationTerminal : UserControl
{
    readonly FlowLayoutPanel toolbar = new() { Dock = DockStyle.Top, AutoSize = true, WrapContents = true };
    readonly Label directory = new() { Dock = DockStyle.Top, AutoEllipsis = true, Height = 30 };
    readonly Label status = new() { Dock = DockStyle.Bottom, AutoEllipsis = true, Height = 30 };
    readonly TerminalGrid grid = new() { Dock = DockStyle.Fill };
    readonly Button connect, disconnect, paste, options;
    ChatView? chat;
    TerminalView? terminal;

    public event Action<Intent>? Intent;
    public event Action? ReturnToChat;

    public ConversationTerminal()
    {
        Name = "ConversationTerminal";
        Controls.Add(grid);
        Controls.Add(status);
        Controls.Add(directory);
        Controls.Add(toolbar);
        grid.Intent += intent => Intent?.Invoke(intent);
        grid.ClipboardError += error => status.Text = error;
        AddButton(L.T("session_tab_conversation"), () => ReturnToChat?.Invoke());
        connect = AddButton(L.T("common_connect"), () => Act(SessionAction.Start));
        disconnect = AddButton(L.T("common_disconnect"), () => Act(SessionAction.Detach));
        paste = AddButton(L.T("common_paste"), () => { grid.PasteClipboard(); grid.Focus(); });
        options = AddButton(L.T("terminal_actions_menu"), ShowOptions);
    }

    Button AddButton(string label, Action clicked)
    {
        var button = new Button { Text = label, AutoSize = true };
        button.Click += (_, _) => clicked();
        toolbar.Controls.Add(button);
        return button;
    }
    void Act(SessionAction action) => Intent?.Invoke(new() { SessionTerminalAction = new() { Action = action } });

    public void Display(ChatView? conversation, TerminalView? next)
    {
        chat = conversation;
        terminal = next;
        if (chat?.Terminal is not {} workspace) { grid.Display(null); return; }
        directory.Text = workspace.Cwd;
        status.Text = workspace.Error.Length > 0 ? workspace.Error
                    : workspace.Busy ? L.T("terminal_updating")
                    : next?.Status is { Length: > 0 } state ? state
                    : (workspace.Attached ? L.T("common_connected") : L.T("common_not_connected"));
        connect.Visible = !workspace.Attached;
        connect.Enabled = workspace.Available && !workspace.Busy;
        disconnect.Visible = workspace.Attached;
        disconnect.Enabled = !workspace.Busy;
        paste.Visible = next is { CanPaste: true, Ended: false } && workspace.Attached;
        paste.Enabled = !workspace.Busy;
        options.Enabled = !workspace.Busy && (workspace.CanRestart || workspace.CanEnd ||
            workspace.Attached && next != null && (next.NativeSources.Count > 0 ||
            next.DesktopAttachCommand.Length > 0 || next.Iterm2AttachCommand.Length > 0));
        grid.Visible = next != null && (workspace.Attached || next.Ended);
        grid.Enabled = !workspace.Busy;
        grid.Display(grid.Visible ? next : null);
    }

    internal ContextMenuStrip CreateOptions()
    {
        var menu = new ContextMenuStrip();
        if (chat?.Terminal is not {} workspace) return menu;
        var device = chat.DeviceId;
        var agent = chat.Session.Id;
        var handle = terminal?.Session;
        bool Current() => chat?.DeviceId == device && chat.Session.Id == agent &&
            chat.Terminal is { Busy: false } && terminal?.Session == handle;
        void Choice(string label, Func<bool> allowed, Action action)
        {
            var item = menu.Items.Add(label);
            item.Enabled = Current() && allowed();
            item.Click += (_, _) => { if (Current() && allowed()) action(); };
        }

        if (workspace.Attached && terminal is { Ended: false } opened)
        {
            foreach (var source in opened.NativeSources)
                Choice(L.F("terminal_open_in", source.Label),
                    () => terminal is { Ended: false } t && t.NativeSources.Any(s => s.Source == source.Source),
                    () => Intent?.Invoke(new() { TerminalCreate = new() { Source = source.Source, AttachManaged = true } }));
            void Copy(string label, Func<TerminalView, string> command)
            {
                if (command(opened).Length == 0) return;
                Choice(label, () => terminal is { Ended: false } t && command(t).Length > 0, () =>
                {
                    try { Clipboard.SetText(command(terminal!)); }
                    catch (System.Runtime.InteropServices.ExternalException ex) { status.Text = ex.Message; }
                });
            }
            Copy(L.T("terminal_copy_desktop_command"), t => t.DesktopAttachCommand);
            Copy(L.T("terminal_copy_iterm2_command"), t => t.Iterm2AttachCommand);
        }
        if (menu.Items.Count > 0) menu.Items.Add(new ToolStripSeparator());
        Choice(L.T("terminal_restart"), () => chat!.Terminal.CanRestart, () => Act(SessionAction.Restart));
        Choice(L.T("terminal_end"), () => chat!.Terminal.CanEnd, () => Act(SessionAction.End));
        return menu;
    }

    void ShowOptions()
    {
        var menu = CreateOptions();
        menu.ShowBelow(options);
    }
}
