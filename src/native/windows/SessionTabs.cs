using Muster.App;

namespace Muster.Windows;

internal enum SessionTab { Conversation, Trace, Subagents, Sessions, Terminal }

internal sealed class SessionTabs : FlowLayoutPanel
{
    public event Action<SessionTab>? Chosen;

    public SessionTabs()
    {
        AccessibleName = L.T("session_views");
        Dock = DockStyle.Top;
        AutoScroll = true;
        WrapContents = false;
        foreach (var tab in Enum.GetValues<SessionTab>())
        {
            var button = new RadioButton { Name = tab + "Tab", Text = Label(tab), Tag = tab,
                Appearance = Appearance.Button, AutoCheck = false, AutoSize = true, TabStop = true,
                Font = WorkspaceStyle.SecondaryFont, FlatStyle = FlatStyle.Flat, BackColor = WorkspaceStyle.Canvas,
                Margin = new Padding(0, 0, 10, 0), Padding = new Padding(1, 4, 1, 7) };
            button.FlatAppearance.BorderSize = 0;
            button.FlatAppearance.CheckedBackColor = WorkspaceStyle.Canvas;
            button.Paint += (_, e) =>
            {
                if (!button.Checked) return;
                int line = button.LogicalToDeviceUnits(2);
                using var brush = new SolidBrush(WorkspaceStyle.Selected);
                e.Graphics.FillRectangle(brush, 0, button.Height - line, button.Width, line);
            };
            button.Click += (_, _) => Chosen?.Invoke(tab);
            Controls.Add(button);
        }
    }

    static string Label(SessionTab tab) => tab switch
    {
        SessionTab.Conversation => L.T("session_tab_conversation"),
        SessionTab.Trace => L.T("session_tab_trace"),
        SessionTab.Subagents => L.T("session_tab_subagents"),
        SessionTab.Sessions => L.T("session_tab_sessions"),
        _ => L.T("common_terminal")
    };

    protected override void OnLayout(LayoutEventArgs e)
    {
        base.OnLayout(e);
        if (Controls.Count == 0) return;
        int width = Controls.Cast<Control>().Sum(b => b.Width + b.Margin.Horizontal);
        int row = Controls.Cast<Control>().Max(b => b.Height + b.Margin.Vertical);
        int height = row + (width > ClientSize.Width ? SystemInformation.HorizontalScrollBarHeight : 0);
        if (height != Height) Height = height;
    }

    public void Display(ChatView chat, SessionTab selected)
    {
        foreach (RadioButton button in Controls)
        {
            var tab = (SessionTab)button.Tag!;
            string label = tab switch
            {
                SessionTab.Subagents when chat.Session.Subagents.Count > 0 =>
                    L.F("session_tab_subagents_count", chat.Session.Subagents.Count),
                SessionTab.Sessions when chat.Session.Subsessions.Count > 0 =>
                    L.F("session_tab_sessions_count", chat.Session.Subsessions.Count),
                _ => Label(tab)
            };
            if (button.Text != label) button.Text = label;
            button.ForeColor = tab == selected ? WorkspaceStyle.Ink : WorkspaceStyle.Muted;
            button.Enabled = tab != SessionTab.Terminal || chat.Terminal?.Available == true;
            if (button.Checked == (tab == selected)) continue;
            button.Checked = tab == selected;
            if (button.Checked) ScrollControlIntoView(button);
        }
    }
}
