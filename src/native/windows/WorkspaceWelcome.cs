using Muster.App;

namespace Muster.Windows;

internal sealed class WorkspaceWelcome : UserControl
{
    readonly PictureBox mark = new() { SizeMode = PictureBoxSizeMode.Zoom, TabStop = false };
    readonly Label heading = new() { AutoSize = true, TextAlign = ContentAlignment.MiddleCenter };
    readonly Label description = new() { AutoSize = true, TextAlign = ContentAlignment.MiddleCenter };
    readonly Button create = new() { Text = L.T("desktop_chat_new"), AutoSize = true };
    readonly TableLayoutPanel card = new() { AutoSize = true, AutoSizeMode = AutoSizeMode.GrowAndShrink,
        ColumnCount = 1, BackColor = Color.Transparent };
    public event Action? NewChat;

    public WorkspaceWelcome()
    {
        Dock = DockStyle.Fill;
        BackColor = WorkspaceStyle.Canvas;
        using var resource = typeof(WorkspaceWelcome).Assembly.GetManifestResourceStream("Muster.WorkspaceMark")!;
        using var image = Image.FromStream(resource);
        mark.Image = new Bitmap(image);
        void SizeMark() => mark.Size = LogicalToDeviceUnits(new Size(72, 72));
        HandleCreated += (_, _) => SizeMark();
        DpiChangedAfterParent += (_, _) => SizeMark();
        heading.Font = new Font("Segoe UI", 13, FontStyle.Bold); // i18n: font name
        heading.ForeColor = WorkspaceStyle.Ink;
        description.ForeColor = WorkspaceStyle.Muted;
        description.Font = WorkspaceStyle.SecondaryFont;
        description.MaximumSize = new Size(340, 0);
        WorkspaceStyle.StyleButton(create);
        create.BackColor = WorkspaceStyle.Selected;
        create.ForeColor = WorkspaceStyle.SelectedText;
        create.Click += (_, _) => NewChat?.Invoke();
        foreach (Control control in new Control[] { mark, heading, description, create })
        {
            control.Anchor = AnchorStyles.None;
            control.Margin = new Padding(4, LogicalToDeviceUnits(7), 4, LogicalToDeviceUnits(7));
            card.Controls.Add(control, 0, card.RowCount++);
        }
        Controls.Add(card);
        card.SizeChanged += (_, _) => CenterCard();
        SizeChanged += (_, _) =>
        {
            description.MaximumSize = new Size(Math.Max(1, Math.Min(LogicalToDeviceUnits(420), ClientSize.Width - LogicalToDeviceUnits(64))), 0);
            CenterCard();
        };
        Disposed += (_, _) => { mark.Image.Dispose(); heading.Font.Dispose(); };
    }

    void CenterCard() => card.Location = new Point(Math.Max(0, (ClientSize.Width - card.Width) / 2),
                                                    Math.Max(0, (ClientSize.Height - card.Height) / 2));

    public void Display(bool chats, DesktopChatsView? directory)
    {
        string? provider = directory?.Choices.FirstOrDefault(p => p.Id == directory.Provider)?.Label;
        heading.Text = chats ? string.IsNullOrEmpty(provider) ? L.T("welcome_your_chats") : L.F("welcome_chat_with", provider)
            : L.T("welcome_your_agents");
        description.Text = chats ? L.T("welcome_chats_description") : L.T("welcome_agents_description");
        create.Visible = chats;
        create.Enabled = directory is { DeviceId.Length: > 0, Opening.Length: 0 };
    }
}
