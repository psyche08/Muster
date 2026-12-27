namespace Muster.Windows;

internal static class WorkspaceStyle
{
    internal const float CodePoints = 9f;
    internal static readonly Font BodyFont = new("Segoe UI", 10.5f); // i18n: font name
    internal static readonly Font SecondaryFont = new("Segoe UI", 9.75f); // i18n: font name
    internal static readonly Font CodeFont = new("Consolas", CodePoints); // i18n: font name
    internal static readonly Font MetadataFont = new("Segoe UI", 9f); // i18n: font name

    public static Color Canvas => SystemColors.Window;
    public static Color Sidebar => SystemInformation.HighContrast ? SystemColors.Window : Color.FromArgb(249, 250, 251);
    public static Color Ink => SystemColors.WindowText;
    public static Color Muted => SystemInformation.HighContrast ? Ink : Color.FromArgb(97, 102, 107);
    // A failed step or an unconfirmed send, in the colour the session list gives a row that needs its reader.
    public static Color Attention => SystemInformation.HighContrast ? Ink : Color.FromArgb(162, 82, 8);
    public static Color Selected => SystemInformation.HighContrast ? SystemColors.Highlight : Color.FromArgb(44, 96, 201);
    public static Color Tint => SystemInformation.HighContrast ? SystemColors.Highlight : Color.FromArgb(228, 237, 253);
    public static Color Track => SystemInformation.HighContrast ? Canvas : Color.FromArgb(232, 235, 240);
    public static Color SelectedText => SystemInformation.HighContrast ? SystemColors.HighlightText : Color.White;
    public static Color Edge => SystemInformation.HighContrast ? SystemColors.WindowText : Color.FromArgb(222, 225, 230);

    public static void FillRounded(Graphics graphics, Rectangle bounds, Color color, int radius)
    {
        if (bounds.Width <= 0 || bounds.Height <= 0) return;
        radius = Math.Min(radius, Math.Min(bounds.Width, bounds.Height) / 2);
        using var path = new System.Drawing.Drawing2D.GraphicsPath();
        path.AddRoundedRectangle(bounds, new Size(radius * 2, radius * 2));
        using var brush = new SolidBrush(color);
        var smoothing = graphics.SmoothingMode;
        graphics.SmoothingMode = System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
        graphics.FillPath(brush, path);
        graphics.SmoothingMode = smoothing;
    }

    public static Label DirectoryHeading(string text)
    {
        var label = new Label { Text = text, AutoSize = true, Dock = DockStyle.Top,
            ForeColor = Ink, Font = new Font("Segoe UI", 14, FontStyle.Bold), Padding = new Padding(0, 0, 0, 8) }; // i18n: font name
        label.Disposed += (_, _) => label.Font.Dispose();
        return label;
    }

    public static void StyleButton(Button button)
    {
        button.AutoSizeMode = AutoSizeMode.GrowAndShrink;
        button.FlatStyle = FlatStyle.Flat;
        button.FlatAppearance.BorderSize = 1;
        button.FlatAppearance.BorderColor = Edge;
        button.BackColor = Canvas;
        button.ForeColor = Ink;
        button.Padding = new Padding(6, 2, 6, 2);
        button.Margin = new Padding(2);
    }
}

// Keep native activation, focus and accessibility for segments and device choices.
internal sealed class WorkspaceButton : Button
{
    [System.ComponentModel.DefaultValue(false)]
    internal bool Capsule { get; init; }
    [System.ComponentModel.DefaultValue(null)]
    internal bool? Online { get; init; }
    bool hover;

    public WorkspaceButton()
    {
        WorkspaceStyle.StyleButton(this);
        FlatAppearance.BorderSize = 0;
        Font = WorkspaceStyle.SecondaryFont;
        AutoSize = true;
        UseMnemonic = false;
        Padding = new Padding(10, 3, 10, 3);
        Margin = new Padding(1);
    }

    protected override void OnMouseEnter(EventArgs e) { base.OnMouseEnter(e); hover = true; Invalidate(); }
    protected override void OnMouseLeave(EventArgs e) { base.OnMouseLeave(e); hover = false; Invalidate(); }

    protected override void OnPaint(PaintEventArgs e)
    {
        if (SystemInformation.HighContrast) { base.OnPaint(e); return; }
        var g = e.Graphics;
        g.Clear(Parent?.BackColor ?? WorkspaceStyle.Canvas);
        var fill = hover && Enabled ? Color.FromArgb(BackColor.R * 94 / 100, BackColor.G * 94 / 100, BackColor.B * 94 / 100) : BackColor;
        WorkspaceStyle.FillRounded(g, ClientRectangle, fill, Capsule ? Height / 2 : LogicalToDeviceUnits(6));
        var text = ClientRectangle;
        if (Online is bool online)
        {
            int size = LogicalToDeviceUnits(7);
            var dot = new Rectangle(Width - LogicalToDeviceUnits(14), (Height - size) / 2, size, size);
            WorkspaceStyle.FillRounded(g, Rectangle.Inflate(dot, 1, 1), Color.White, size);
            WorkspaceStyle.FillRounded(g, dot, DeviceMenu.Presence(online), size);
            text.Width -= LogicalToDeviceUnits(10);
        }
        TextRenderer.DrawText(g, Text, Font, text, Enabled ? ForeColor : SystemColors.GrayText,
            TextFormatFlags.SingleLine | TextFormatFlags.NoPrefix | TextFormatFlags.HorizontalCenter |
            TextFormatFlags.VerticalCenter | TextFormatFlags.EndEllipsis);
        if (Focused && ShowFocusCues)
            ControlPaint.DrawFocusRectangle(g, Rectangle.Inflate(ClientRectangle, -3, -3), ForeColor, fill);
    }
}

internal sealed class ComposerSurface : Panel
{
    public ComposerSurface()
    {
        Dock = DockStyle.Bottom;
        Height = LogicalToDeviceUnits(136);
        Padding = new Padding(LogicalToDeviceUnits(16));
        DoubleBuffered = true;
        ResizeRedraw = true;
        BackColor = WorkspaceStyle.Canvas;
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        base.OnPaint(e);
        int inset = LogicalToDeviceUnits(2);
        var bounds = Rectangle.Inflate(ClientRectangle, -inset, -inset);
        if (bounds.Width < 2 || bounds.Height < 2) return;
        using var path = new System.Drawing.Drawing2D.GraphicsPath();
        int radius = Math.Min(LogicalToDeviceUnits(24), Math.Min(bounds.Width, bounds.Height) / 2);
        path.AddRoundedRectangle(bounds, new Size(radius * 2, radius * 2));
        using var pen = new Pen(WorkspaceStyle.Edge, Math.Max(1, inset / 2f));
        e.Graphics.SmoothingMode = System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
        e.Graphics.DrawPath(pen, path);
    }
}
