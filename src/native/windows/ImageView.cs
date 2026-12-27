using Google.Protobuf;
using System.Drawing.Drawing2D;

namespace Muster.Windows;

// One picture, fitted to its window or enlarged up to eight times, for transcript originals, image
// files and attachments. It decodes on a worker and owns the bitmap, up to about 96 MB of it.
internal sealed class ImageView : UserControl
{
    const double Step = 1.5, Most = 8;
    readonly Stage stage = new() { Name = "ImageStage", Dock = DockStyle.Fill, AccessibleName = L.T("chat_image_preview") };
    readonly Label message = new() { Name = "ImageMessage", Dock = DockStyle.Fill, TextAlign = ContentAlignment.MiddleCenter,
        ForeColor = WorkspaceStyle.Muted, UseMnemonic = false };
    readonly FlowLayoutPanel bar = new() { Dock = DockStyle.Bottom, AutoSize = true, AutoSizeMode = AutoSizeMode.GrowAndShrink,
        BackColor = WorkspaceStyle.Sidebar, Visible = false };
    readonly Label size = new() { Name = "ImageSize", AutoSize = true, Anchor = AnchorStyles.Left,
        Font = WorkspaceStyle.SecondaryFont, ForeColor = WorkspaceStyle.Muted };
    readonly Button zoomOut, fit, zoomIn;
    readonly ToolTip tips = new();
    int generation;

    public ImageView()
    {
        BackColor = WorkspaceStyle.Canvas;
        size.Margin = new Padding(LogicalToDeviceUnits(8), 0, LogicalToDeviceUnits(8), 0);
        bar.Controls.Add(size);
        zoomOut = Tool("ImageZoomOut", "−", L.T("image_zoom_out"), () => Zoom(stage.Factor / Step));
        fit = Tool("ImageZoomFit", "100%", L.T("image_zoom_fit"), () => Zoom(1));
        zoomIn = Tool("ImageZoomIn", "+", L.T("image_zoom_in"), () => Zoom(stage.Factor * Step));
        // The message lies over the stage, which therefore has the focus from the start.
        Controls.AddRange([message, stage, bar]);
        stage.Wheel += (point, notches) => Zoom(stage.Factor * Math.Pow(Step, notches), point);
        stage.MouseDoubleClick += (_, e) => { if (e.Button == MouseButtons.Left) Zoom(stage.Factor > 1 ? 1 : 2, e.Location); };
    }

    Button Tool(string name, string text, string label, Action act)
    {
        var button = new WorkspaceButton { Name = name, Text = text, AccessibleName = label, BackColor = WorkspaceStyle.Sidebar };
        button.Click += (_, _) => act();
        tips.SetToolTip(button, label);
        bar.Controls.Add(button);
        return button;
    }

    void Zoom(double factor, Point? around = null)
    {
        if (stage.Image == null) return;
        stage.Enlarge(Math.Clamp(factor, 1, Most), around);
        ShowZoom();
    }

    void ShowZoom()
    {
        fit.Text = $"{Math.Round(stage.Factor * 100)}%";
        fit.AccessibleDescription = fit.Text;
        zoomOut.Enabled = stage.Factor > 1;
        zoomIn.Enabled = stage.Factor < Most;
    }

    /// <summary>Drops the picture and whatever is still being decoded.</summary>
    public void Clear()
    {
        generation++;
        stage.Put(null);
        bar.Visible = false;
        message.Text = "";
        message.Visible = true;
    }

    /// <summary>Shows the picture, or says that it cannot be shown. False when these bytes are no picture,
    /// null when another call replaced this one while it was decoding.</summary>
    public async Task<bool?> Display(ByteString bytes)
    {
        Clear();
        int turn = generation;
        message.Text = L.T("preview_loading_file");
        Bitmap? picture = null;
        try { picture = await Task.Run(() => AttachmentPreview.DecodeFull(bytes)); }
        // Any bytes can get here, and a codec answers unknown ones with whatever error it likes.
        catch (Exception) { }
        if (turn != generation || IsDisposed)
        {
            picture?.Dispose();
            return null;
        }
        if (picture == null)
        {
            message.Text = L.T("chat_image_preview_unavailable");
            return false;
        }
        stage.Put(picture);
        size.Text = L.F("image_size", picture.Width, picture.Height);
        ShowZoom();
        message.Visible = false;
        bar.Visible = true;
        return true;
    }

    protected override bool ProcessCmdKey(ref Message message, Keys keyData)
    {
        if (stage.Image != null)
            switch (keyData)
            {
                case (Keys.Control | Keys.Oemplus) or (Keys.Control | Keys.Add): Zoom(stage.Factor * Step); return true;
                case (Keys.Control | Keys.OemMinus) or (Keys.Control | Keys.Subtract): Zoom(stage.Factor / Step); return true;
                case (Keys.Control | Keys.D0) or (Keys.Control | Keys.NumPad0): Zoom(1); return true;
            }
        return base.ProcessCmdKey(ref message, keyData);
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing)
        {
            generation++;
            stage.Put(null);
            tips.Dispose();
        }
        base.Dispose(disposing);
    }

    // Paints only the part of the picture in view. A child control as large as the enlarged picture
    // would pass the 32767-pixel limit of a window.
    sealed class Stage : ScrollableControl
    {
        public Bitmap? Image { get; private set; }
        public double Factor { get; private set; } = 1;
        public event Action<Point, double>? Wheel;

        public Stage()
        {
            SetStyle(ControlStyles.Selectable | ControlStyles.OptimizedDoubleBuffer | ControlStyles.AllPaintingInWmPaint | ControlStyles.UserPaint
                | ControlStyles.ResizeRedraw, true);
            TabStop = true;
            AutoScroll = true;
            AccessibleRole = AccessibleRole.Graphic;
            BackColor = WorkspaceStyle.Canvas;
        }

        public void Put(Bitmap? next)
        {
            var old = Image;
            Image = next;
            Factor = 1;
            AutoScrollPosition = Point.Empty;
            AutoScrollMinSize = Size.Empty;
            Invalidate();
            if (old != next) old?.Dispose();
        }

        // Without the scroll bars an enlarged picture brings, so the fitted size does not depend on them.
        double Fit => Image == null ? 1 : Math.Min((double)Width / Image.Width, (double)Height / Image.Height);

        // Where the whole picture lies, in client coordinates.
        RectangleF Placed(double scale)
        {
            var extent = new SizeF((float)(Image!.Width * scale), (float)(Image.Height * scale));
            return new(new PointF(AutoScrollPosition.X + Math.Max(0, (ClientSize.Width - extent.Width) / 2),
                AutoScrollPosition.Y + Math.Max(0, (ClientSize.Height - extent.Height) / 2)), extent);
        }

        /// <summary>Changes the size and keeps the point the reader aims at, or the middle, where it is.</summary>
        public void Enlarge(double factor, Point? around)
        {
            if (Image == null || factor == Factor || Width <= 0 || Height <= 0) return;
            Point Anchor() => around ?? new Point(ClientSize.Width / 2, ClientSize.Height / 2);
            var anchor = Anchor();
            var before = Placed(Fit * Factor);
            double x = (anchor.X - before.X) / before.Width, y = (anchor.Y - before.Y) / before.Height;
            Factor = factor;
            Measure();
            // New scroll bars moved the middle.
            anchor = Anchor();
            var after = Placed(Fit * Factor);
            // The getter answers with negative offsets, the setter takes positive ones.
            AutoScrollPosition = new Point((int)Math.Round(x * after.Width) - anchor.X, (int)Math.Round(y * after.Height) - anchor.Y);
            Invalidate();
        }

        void Measure()
        {
            // The fitted picture never scrolls, whatever rounding makes of it.
            AutoScrollMinSize = Image == null || Factor <= 1 ? Size.Empty
                : new Size((int)Math.Ceiling(Image.Width * Fit * Factor), (int)Math.Ceiling(Image.Height * Fit * Factor));
        }

        protected override void OnSizeChanged(EventArgs e)
        {
            Measure();
            base.OnSizeChanged(e);
        }

        protected override void OnScroll(ScrollEventArgs e)
        {
            base.OnScroll(e);
            Invalidate();
        }

        protected override void OnMouseDown(MouseEventArgs e)
        {
            Focus();
            base.OnMouseDown(e);
        }

        protected override void OnMouseWheel(MouseEventArgs e)
        {
            if ((ModifierKeys & Keys.Control) != 0) Wheel?.Invoke(e.Location, e.Delta / 120d);
            else
            {
                base.OnMouseWheel(e);
                Invalidate();
            }
        }

        protected override bool IsInputKey(Keys keyData) =>
            keyData is Keys.Left or Keys.Right or Keys.Up or Keys.Down || base.IsInputKey(keyData);

        protected override void OnKeyDown(KeyEventArgs e)
        {
            int step = LogicalToDeviceUnits(48);
            var move = e.KeyData switch
            {
                Keys.Left => new Size(-step, 0), Keys.Right => new Size(step, 0),
                Keys.Up => new Size(0, -step), Keys.Down => new Size(0, step),
                Keys.PageUp => new Size(0, -ClientSize.Height), Keys.PageDown => new Size(0, ClientSize.Height),
                _ => Size.Empty
            };
            if (move.IsEmpty) { base.OnKeyDown(e); return; }
            AutoScrollPosition = new Point(move.Width - AutoScrollPosition.X, move.Height - AutoScrollPosition.Y);
            Invalidate();
            e.Handled = true;
        }

        protected override void OnGotFocus(EventArgs e) { base.OnGotFocus(e); Invalidate(); }
        protected override void OnLostFocus(EventArgs e) { base.OnLostFocus(e); Invalidate(); }

        protected override void OnPaint(PaintEventArgs e)
        {
            base.OnPaint(e);
            if (Image == null || Width <= 0 || Height <= 0) return;
            double scale = Fit * Factor;
            var whole = Placed(scale);
            var part = RectangleF.Intersect(whole, ClientRectangle);
            if (part.Width <= 0 || part.Height <= 0) return;
            var source = new RectangleF((float)((part.X - whole.X) / scale), (float)((part.Y - whole.Y) / scale),
                (float)(part.Width / scale), (float)(part.Height / scale));
            // A reduced photo needs the filter; an enlarged one has few source pixels in view.
            e.Graphics.InterpolationMode = InterpolationMode.HighQualityBicubic;
            e.Graphics.PixelOffsetMode = PixelOffsetMode.Half;
            e.Graphics.DrawImage(Image, part, source, GraphicsUnit.Pixel);
            if (Focused && ShowFocusCues) ControlPaint.DrawFocusRectangle(e.Graphics, ClientRectangle);
        }
    }
}
