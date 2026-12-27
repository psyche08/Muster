using Muster.App;
using Muster.Windows;
using HandoffAction = Muster.App.AgentHandoff.Types.Action;

internal static class HandoffMenuTests
{
    public static void Run()
    {
        static void Check(bool ok, string name)
        {
            if (!ok) throw new InvalidOperationException(name);
        }
        using var form = new Form { ShowInTaskbar = false, StartPosition = FormStartPosition.Manual, Location = new Point(-20000, -20000) };
        using var handoff = new HandoffMenu();
        form.Controls.Add(handoff.Button);
        form.Show();
        var sent = new List<AgentHandoff>();
        handoff.Intent += intent => sent.Add(intent.AgentHandoff);
        var chat = new ChatView { DeviceId = "fixture-w", Session = new() { Id = "fixture-session" } };
        handoff.Display(chat);
        Check(!handoff.Button.Visible && handoff.Menu() == null, "no other device");
        chat.HandoffPeer = "fixture-phone";
        chat.HandoffSave = "Share with Sample & Co";
        chat.HandoffReceive = "Receive from Sample & Co";
        handoff.Display(chat);
        Check(handoff.Button.Visible && handoff.Button.Enabled && handoff.Button.AccessibleName!.Length > 0, "one other device");
        using (var menu = handoff.Menu()!)
        {
            Check(menu.Items.Cast<ToolStripItem>().Select(i => i.Text!.Replace("&&", "&")).SequenceEqual([chat.HandoffSave, chat.HandoffReceive]),
                "Rust words both actions");
            menu.Items[0].PerformClick();
            menu.Items[1].PerformClick();
            Check(sent.Count == 2 && sent[0] is { Action: HandoffAction.Save, Peer: "fixture-phone" }
                && sent[1] is { Action: HandoffAction.Receive, Peer: "fixture-phone" }, "exact intents");
            var other = chat.Clone();
            other.Session.Id = "fixture-other";
            handoff.Display(other);
            menu.Items[0].PerformClick();
            other = chat.Clone();
            other.HandoffPeer = "fixture-tablet";
            handoff.Display(other);
            menu.Items[0].PerformClick();
            Check(sent.Count == 2, "a choice from an earlier conversation or device does nothing");
        }
        chat.HandoffBusy = true;
        handoff.Display(chat);
        Check(handoff.Button.Visible && !handoff.Button.Enabled && handoff.Menu() == null, "one handoff at a time");
        Console.WriteLine("Passed the handoff menu's labels, intents and stale choices.");
    }
}
