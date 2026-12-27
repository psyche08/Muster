using System.Diagnostics;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using Google.Protobuf;
using Muster.App;
using Muster.Windows;

// Pictures, find, wrap and copy in the file preview.
internal static class PreviewTests
{
    [DllImport("user32.dll", EntryPoint = "SendMessageW")]
    static extern nint Native(nint window, uint message, nint first, nint second);

    static void Check(bool valid, string reason)
    {
        if (!valid) throw new InvalidOperationException(reason);
    }

    public static void Wait(Func<bool> done, string reason)
    {
        for (var watch = Stopwatch.StartNew(); !done(); Thread.Sleep(5))
        {
            Application.DoEvents();
            Check(watch.ElapsedMilliseconds < 8000, reason);
        }
    }

    static ByteString Png(int width, int height, Color color)
    {
        using var image = new Bitmap(width, height);
        using (var g = Graphics.FromImage(image))
        {
            g.Clear(color);
            g.FillRectangle(Brushes.Gold, width / 4, height / 4, width / 2, height / 2);
        }
        using var buffer = new MemoryStream();
        image.Save(buffer, ImageFormat.Png);
        return ByteString.CopyFrom(buffer.ToArray());
    }

    static T Find<T>(Control root, string name) where T : Control => (T)root.Controls.Find(name, true).Single();

    public static void Run(SourcePreview preview, string? captures)
    {
        void Capture(string name)
        {
            if (captures == null) return;
            Application.DoEvents();
            using var bitmap = new Bitmap(preview.Width, preview.Height);
            preview.DrawToBitmap(bitmap, new Rectangle(Point.Empty, preview.Size));
            bitmap.Save(Path.Combine(captures, name + ".png"), ImageFormat.Png);
        }
        Pictures(preview, Capture);
        Tools(preview, Capture);
    }

    static void Pictures(SourcePreview preview, Action<string> capture)
    {
        var source = preview.Controls.OfType<RichTextBox>().Single();
        var heading = preview.Controls.OfType<Label>().Single();
        var gutter = preview.Controls.OfType<Panel>().Single();
        var view = Find<ImageView>(preview, "PreviewImage");
        var tools = preview.Controls.OfType<PreviewTools>().Single();
        var size = Find<Label>(view, "ImageSize");
        var fit = Find<Button>(view, "ImageZoomFit");
        var zoomIn = Find<Button>(view, "ImageZoomIn");
        var zoomOut = Find<Button>(view, "ImageZoomOut");
        var stage = (ScrollableControl)view.Controls.Find("ImageStage", true).Single();

        preview.ShowFile(new() { Path = "docs/logo.png", Content = Png(320, 80, Color.SteelBlue) });
        Check(source.Visible && source.Text.Contains("Loading"), "a picture that is still being decoded");
        Wait(() => view.Visible, "an image file shows as a picture");
        Check(!source.Visible && !gutter.Visible && !tools.Visible && heading.Text == "Current file contents" &&
            size.Text == "320 × 80 pixels" && fit.Text == "100%" && !zoomOut.Enabled && zoomIn.Enabled, "picture tools");
        Check(stage.AccessibleName == "Image preview" && zoomIn.AccessibleName == "Zoom in" && fit.AccessibleName == "Fit to window",
            "names of the picture and its tools");
        capture("image-file");
        Check(!stage.HorizontalScroll.Visible && !stage.VerticalScroll.Visible, "a fitted picture does not scroll");
        zoomIn.PerformClick();
        zoomIn.PerformClick();
        Check(fit.Text == "225%" && zoomOut.Enabled && stage.HorizontalScroll.Visible, "zoom in: " + fit.Text);
        var middle = new Point(-stage.AutoScrollPosition.X + stage.ClientSize.Width / 2, 0);
        Check(Math.Abs(middle.X - stage.AutoScrollMinSize.Width / 2) <= 2, "zooming keeps the middle in place");
        capture("image-zoomed");
        for (int i = 0; i < 8; i++) zoomIn.PerformClick();
        Check(fit.Text == "800%" && !zoomIn.Enabled, "largest zoom: " + fit.Text);
        fit.PerformClick();
        Check(fit.Text == "100%" && !zoomOut.Enabled && !stage.HorizontalScroll.Visible, "fit to the window");
        nint corner = 20 | 60 << 16;
        Native(stage.Handle, 0x0203, 1, corner); // WM_LBUTTONDBLCLK
        Native(stage.Handle, 0x0202, 0, corner);
        Check(fit.Text == "200%" && -stage.AutoScrollPosition.X <= 21, $"a double click enlarges the place it hit: {fit.Text}, {stage.AutoScrollPosition}");
        int left = stage.AutoScrollPosition.X;
        Native(stage.Handle, 0x0100, (nint)Keys.Right, 0);
        Check(stage.AutoScrollPosition.X < left, "arrow keys scroll an enlarged picture");
        zoomOut.PerformClick();
        zoomOut.PerformClick();
        Check(fit.Text == "100%", "zooming out ends at the whole picture");

        // A transcript image has no file behind it, and its thumbnail stands in for a lost original.
        preview.ShowFile(new() { TranscriptImage = true, Loading = true });
        Check(source.Visible && !view.Visible && !heading.Visible, "loading replaces the earlier picture");
        preview.ShowFile(new() { TranscriptImage = true, Truncated = true, Content = Png(60, 40, Color.Teal) });
        Wait(() => view.Visible, "a transcript image opens");
        Check(heading.Visible && heading.Text == "Preview truncated" && size.Text == "60 × 40 pixels", "a thumbnail says it is one");
        preview.ShowFile(new() { TranscriptImage = true, Content = ByteString.CopyFrom(0xff, 0xd8, 0xff, 0xd9) });
        Wait(() => source.Visible && source.Text == "Image preview unavailable", "a damaged transcript image");
        Check(!view.Visible && !heading.Visible, "no picture after a failure");

        // Only the last of several files may appear, whatever the order in which they decode.
        preview.ShowFile(new() { Path = "large.png", Content = Png(3000, 2000, Color.Red) });
        preview.ShowFile(new() { Path = "small.png", Content = Png(30, 20, Color.Blue) });
        Wait(() => view.Visible, "the later file");
        for (var watch = Stopwatch.StartNew(); watch.ElapsedMilliseconds < 400; Thread.Sleep(5)) Application.DoEvents();
        Check(size.Text == "30 × 20 pixels", "an earlier file replaced the later one: " + size.Text);
        preview.ShowFile(new() { Path = "large.png", Content = Png(3000, 2000, Color.Red) });
        preview.ShowFile(new() { Path = "notes.txt", Content = ByteString.CopyFromUtf8("Plain notes") });
        for (var watch = Stopwatch.StartNew(); watch.ElapsedMilliseconds < 400; Thread.Sleep(5)) Application.DoEvents();
        Check(source.Visible && source.Text == "Plain notes" && !view.Visible, "a late picture covered the text");

        var logo = new FileView { Path = "logo.png", Content = Png(50, 50, Color.Green) };
        preview.ShowFile(logo);
        Wait(() => view.Visible, "picture before leaving");
        preview.Release();
        Check(!view.Visible && size.Parent!.Visible == false, "leaving lets go of the picture");
        preview.ShowFile(logo);
        Wait(() => view.Visible, "the same picture opens again");
        preview.ShowFile(new() { Path = "logo.png", Truncated = true, Content = logo.Content });
        Check(source.Visible && source.Text.Contains("Binary file"), "part of an image file is no picture");
        Console.WriteLine("Passed picture files, transcript originals, zoom, damaged data and decoding order.");
    }

    static void Tools(SourcePreview preview, Action<string> capture)
    {
        var source = preview.Controls.OfType<RichTextBox>().Single();
        var gutter = preview.Controls.OfType<Panel>().Single();
        var tools = preview.Controls.OfType<PreviewTools>().Single();
        var find = Find<TextBox>(tools, "PreviewFind");
        var count = Find<Label>(tools, "PreviewMatches");
        var next = Find<Button>(tools, "PreviewNext");
        var previous = Find<Button>(tools, "PreviewPrevious");
        var wrap = Find<CheckBox>(tools, "PreviewWrap");
        string raw = "Alpha beta\r\nbeta 中文\r\n" + string.Concat(Enumerable.Range(3, 200).Select(i => $"Row {i} {new string('x', 300)}\r\n")) + "last BETA";
        var file = new FileView { Path = "docs/find.txt", Content = ByteString.CopyFromUtf8(raw) };
        preview.ShowFile(file);
        Check(tools.Visible && count.Text == "" && !next.Enabled && !previous.Enabled && !wrap.Checked, "tools of a text file");
        find.Text = "beta";
        Check(count.Text == "1/3" && source.SelectionStart == 6 && source.SelectedText == "beta", "first match: " + count.Text);
        next.PerformClick();
        Check(count.Text == "2/3" && source.SelectionStart == 11 && source.SelectedText == "beta", "next match");
        Native(find.Handle, 0x0100, (nint)Keys.Enter, 0);
        Check(count.Text == "3/3", "Enter goes to the next match");
        var key = Message.Create(source.Handle, 0x0100, (nint)Keys.F3, 0);
        Check(source.PreProcessMessage(ref key) && count.Text == "1/3", "F3 in the text starts over");
        previous.PerformClick();
        Check(count.Text == "3/3" && source.SelectedText == "BETA" && source.GetPositionFromCharIndex(source.SelectionStart).Y < source.ClientSize.Height,
            "the match before the first is the last, and it is in view");
        capture("preview-find");
        preview.ShowFile(file.Clone());
        Check(find.Text == "beta" && count.Text == "3/3" && source.SelectedText == "BETA", "a repeated view keeps the search");
        find.Text = "missing";
        Check(count.Text == "0/0" && !next.Enabled, "no match");
        find.Text = "";
        Check(count.Text == "", "an empty search counts nothing");

        // Numbers name lines of the file, however many rows a wrapped line takes.
        source.Select(source.Text.IndexOf("Row 50 ", StringComparison.Ordinal), 6);
        source.ScrollToCaret();
        int top = source.GetCharIndexFromPosition(Point.Empty);
        wrap.Checked = true;
        Check(source.WordWrap && source.SelectedText == "Row 50" && Math.Abs(source.GetCharIndexFromPosition(Point.Empty) - top) <= 300,
            "wrapping keeps the selection and the place");
        Check(gutter.Visible, "numbers of a wrapped file");
        capture("preview-wrapped");
        string? copied = null;
        bool diff = true;
        void Copied(string text, bool patch) => (copied, diff) = (text, patch);
        preview.Copy += Copied;
        Find<Button>(tools, "PreviewCopy").PerformClick();
        Check(copied == raw && !diff, "copy the text as the file has it");
        preview.ShowFile(new() { Path = "docs/other.txt", Content = ByteString.CopyFromUtf8("Other") });
        Check(source.WordWrap && find.Text == "", "another file keeps the wrap choice and drops the search");
        wrap.Checked = false;
        preview.ShowCommit(new() { DiffCommit = "abcd", Diff = "-old\n+new" });
        Check(tools.Visible && !gutter.Visible, "tools of a commit");
        Find<Button>(tools, "PreviewCopy").PerformClick();
        Check(copied == "-old\n+new" && diff, "copy a commit's diff");
        preview.Copy -= Copied;
        Check(preview.Find() && find.Focused, "the shortcut reaches the find box");
        // The shell fills the preview before it shows it.
        preview.Visible = false;
        preview.ShowFile(new() { Path = "docs/hidden.txt", Content = ByteString.CopyFromUtf8("Hidden text") });
        Check(!preview.Find(), "find in a hidden preview");
        preview.Visible = true;
        find.Text = "text";
        Check(tools.Visible && count.Text == "1/1" && source.SelectedText == "text", "a preview filled while hidden is searched");
        foreach (var state in new FileView[] { new() { Loading = true }, new() { Error = "Synthetic failure" }, new(),
                     new() { Truncated = true, Content = ByteString.CopyFrom(0xff, 0x80) } })
        {
            preview.ShowFile(state);
            Check(!tools.Visible && !preview.Find(), "tools without text to search");
        }
        Console.WriteLine("Passed find, wrap and copy in the file preview.");
    }
}
