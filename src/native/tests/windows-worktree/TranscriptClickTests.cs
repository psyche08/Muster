using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using Google.Protobuf;
using Muster.App;
using Muster.Windows;

// Clicks and Enter on headings, step previews and pictures of the native reader.
internal static class TranscriptClickTests
{
    [DllImport("user32.dll", EntryPoint = "SendMessageW")]
    static extern nint Message(nint window, uint message, nint first, nint second);

    static void Check(bool valid, string reason)
    {
        if (!valid) throw new InvalidOperationException(reason);
    }

    static ByteString Jpeg(Color color)
    {
        using var image = new Bitmap(180, 60);
        using var g = Graphics.FromImage(image);
        g.Clear(color);
        using var buffer = new MemoryStream();
        image.Save(buffer, ImageFormat.Jpeg);
        return ByteString.CopyFrom(buffer.ToArray());
    }

    static MessagePart Text(string text, string chinese = "") => new() { Kind = "markdown", Text = text, Chinese = chinese };

    static ChatView Sample()
    {
        var view = new ChatView { DeviceId = "fixture-host", Session = new() { Id = "clicks" }, MessageCount = 6 };
        view.Timeline.AddRange([
            new ChatBlock { Id = "prompt", Kind = "message", Message = new() { Id = "m1", Role = "user", Text = "Fix the sample page.\n\nKeep the links." },
                Parts = { Text("Fix the sample page.\n\n", "修正示例页面。"), Text("Keep the links.", "保留链接。") } },
            new ChatBlock { Id = "worked", Kind = "working", Title = "Worked · 7 steps", Completed = true, StepPreview = {
                    new ChatActivityRow { Id = "p1", Title = "Edit sample.txt", Status = "completed" },
                    new ChatActivityRow { Id = "p2", Title = "Run checks", Status = "failed" } },
                Children = { new ChatBlock { Id = "tools", Kind = "activity", Title = "2 tool calls", DefaultExpanded = true, ActivityRows = {
                    new ChatActivityRow { Id = "a", Title = "Edit sample.txt", Status = "completed", ToolName = "Edit", Detail = "sample.txt", Output = "1 line" },
                    new ChatActivityRow { Id = "b", Title = "Run checks", Status = "failed" } } } } },
            new ChatBlock { Id = "reply", Kind = "message", CanAdjust = true, CanSpeak = true, TranslationError = "Synthetic gateway failure",
                Message = new() { Id = "m2", Role = "assistant", Text = "Reply" }, Parts = {
                    Text("The **sample page** now keeps its [links](docs/links.md) and wraps long paragraphs in a narrow window, so its text can be read without scrolling.\n\n",
                        "示例页面现在保留了链接，并会在较窄的窗口中换行，阅读正文时不需要左右滚动。"),
                    Text("- First point\n", "第一点"), Text("- Second point\n", "第二点"),
                    new MessagePart { Kind = "code", Language = "sh", Text = "sample --check\n" },
                    Text("The last paragraph has no Chinese yet.") } },
            new ChatBlock { Id = "send", Kind = "admitted_send", Title = "Delivery not confirmed", Tone = "attention",
                Message = new() { Id = "m3", Role = "user", Text = "A pending prompt" } },
            new ChatBlock { Id = "working", Kind = "working", Title = "Working", Progress = new() { StartedUnix = 1, TokensLabel = "1.2k tokens" },
                StepPreview = { new ChatActivityRow { Id = "p3", Title = "Read sample.txt", Status = "running" } },
                Children = { new ChatBlock { Id = "live", Kind = "activity", Title = "1 tool call", ActivityRows = {
                    new ChatActivityRow { Id = "c", Title = "Read sample.txt", Status = "running" } } } } } ]);
        return view;
    }

    public static void Run(string? captures)
    {
        using var form = new Form { ClientSize = new Size(1100, 1500), ShowInTaskbar = false, StartPosition = FormStartPosition.Manual,
            Location = new Point(-20000, -20000) };
        using var reader = new HistoryTranscript { Dock = DockStyle.Fill };
        form.Controls.Add(reader);
        form.Show();
        var steps = new TranscriptSteps();
        var view = Sample();
        void Show()
        {
            steps.Display(view);
            List<string> lines = [];
            List<TranscriptPicture> images = [];
            List<TranscriptBlock> blocks = [];
            List<TranscriptLink> links = [];
            List<TranscriptStyle> styles = [];
            List<TranscriptToggle> toggles = [];
            HashSet<int> speakers = [];
            steps.AppendTo(lines, images, blocks, links, speakers, styles, compactMessages: true, toggles: toggles);
            reader.Display((view.DeviceId, view.Session.Id), lines, images, blocks, true, links, speakers, styles, toggles);
        }
        void Capture(string name)
        {
            if (captures == null) return;
            Application.DoEvents();
            using var bitmap = new Bitmap(reader.Width, reader.Height);
            reader.DrawToBitmap(bitmap, new Rectangle(Point.Empty, reader.Size));
            bitmap.Save(Path.Combine(captures, name + ".png"), ImageFormat.Png);
        }
        int At(string text) => reader.Text.IndexOf(text, StringComparison.Ordinal);
        Point On(string text, int dx = 3)
        {
            var point = reader.GetPositionFromCharIndex(At(text));
            return new(point.X + dx, point.Y + 6);
        }
        nint Packed(Point p) => (p.X & 0xffff) | p.Y << 16;
        void Mouse(uint message, Point at, int keys = 1) => Message(reader.Handle, message, keys, Packed(at));
        void Click(Point at, int keys = 1)
        {
            Mouse(0x0201, at, keys);
            Mouse(0x0202, at, keys & ~1);
        }
        int toggled = 0;
        var opened = new List<TranscriptPicture>();
        reader.Toggle += toggle => { toggled++; steps.Toggle(toggle, _ => throw new InvalidOperationException("Unexpected request"), Show); };
        reader.ActivateImage += opened.Add;

        Show();
        reader.Focus();
        Capture("transcript-preview");
        foreach (var (text, style) in new[] { ("示例页面现在", WorkspaceStyle.Muted), ("Run checks · Failed", WorkspaceStyle.Attention),
                     ("Synthetic gateway", WorkspaceStyle.Attention), ("Delivery not", WorkspaceStyle.Attention) })
        {
            reader.Select(At(text), 2);
            Check(reader.SelectionColor.ToArgb() == style.ToArgb(), $"colour of '{text}': {reader.SelectionColor}");
        }
        int Indent(string text) { reader.Select(At(text), 0); return reader.SelectionIndent; }
        Check(Indent("示例页面现在") > Indent("The sample page") && Indent("Run checks · Failed") > Indent("Worked"), "indent of the Chinese and of a step");
        reader.Select(At("Delivery not"), 0);
        Check(reader.SelectionAlignment == HorizontalAlignment.Right, "the state of a pending prompt is on the prompt's side");
        reader.Select(0, 0);

        int top = reader.GetPositionFromCharIndex(At("Worked")).Y;
        Click(On("Run checks · Failed"));
        Check(toggled == 1 && At("2 tool calls  ▾") > 0 && reader.GetPositionFromCharIndex(At("Worked")).Y == top, "a preview line opens its group in place");
        Capture("transcript-open");
        Click(On("Edit sample.txt · Completed  ▸"));
        Check(toggled == 2 && At("1 line") > 0, "a tool row opens");
        Click(On("Run checks · Failed"));
        Click(On("The last paragraph"));
        Click(new Point(On("Worked").X, reader.ClientSize.Height - 4));
        Check(toggled == 2, "text without anything to open, or the empty space below it");
        Click(On("Worked · 7 steps", 40), 1 | 0x0004);
        Mouse(0x0201, On("Worked · 7 steps"));
        Mouse(0x0200, On("Worked · 7 steps", 160));
        Mouse(0x0202, On("Worked · 7 steps", 160), 0);
        Check(toggled == 2, "Shift-click or a drag opened a group");
        reader.Select(At("The last"), 8);
        Click(On("Worked · 7 steps"));
        Check(toggled == 2, "a click that only clears a selection");
        reader.Select(0, 0);
        Click(On("Worked · 7 steps"));
        Check(toggled == 3 && At("2 tool calls") < 0, "a heading closes its group");
        reader.Select(At("Working"), 0);
        Message(reader.Handle, 0x0100, 13, 0);
        Check(toggled == 4 && At("1 tool call  ▸") > 0, "Enter on a heading");

        // Each picture opens its own original. The one that cannot be decoded shows only a caption.
        view = new ChatView { DeviceId = "fixture-host", Session = new() { Id = "pictures" }, MessageCount = 40 };
        var red = Jpeg(Color.Red);
        var hash = ByteString.CopyFrom(7, 7);
        view.Timeline.Add(new ChatBlock { Id = "pictures", Kind = "message", Message = new() { Id = "p", Role = "user", Text = "Three pictures",
            PreviewJpegs = { red, red, ByteString.CopyFrom(0xff, 0xd8, 0xff, 0xd9) }, ImageSha256 = { ByteString.Empty, hash } } });
        for (int i = 0; i < 60; i++)
            view.Timeline.Add(new ChatBlock { Id = $"row-{i}", Kind = "message", Message = new() { Role = "assistant", Text = $"Row {i}" } });
        Show();
        reader.Select(0, 0);
        reader.ScrollToCaret();
        PreviewTests.Wait(() => At("Image preview unavailable") == 4, "pictures decoded");
        Point Corner(int index)
        {
            var point = reader.GetPositionFromCharIndex(index);
            return new(point.X + 8, point.Y + 8);
        }
        Click(Corner(2));
        Check(opened.Single().Source is { MessageId: "p", Index: 1 } second && second.Sha256 == hash && opened[0].Bytes == red, "the second of two equal pictures");
        reader.Select(0, 0);
        Message(reader.Handle, 0x0100, 13, 0);
        Check(opened.Count == 2 && opened[1].Source is { Index: 0, Sha256.IsEmpty: true }, "Enter on the first picture");
        Click(On("Image preview unavailable"));
        Click(On("Three pictures"));
        var side = Corner(2);
        Click(new(side.X + 500, side.Y));
        Check(opened.Count == 2 && toggled == 4, "beside a picture, or on its caption or text");

        var inView = reader.BlocksInView().ToArray();
        Check(inView[0] == "pictures" && inView[1] == "row-0" && !inView.Contains("row-59"), "blocks at the top: " + string.Join(",", inView));
        reader.Select(reader.TextLength, 0);
        reader.ScrollToCaret();
        inView = reader.BlocksInView().ToArray();
        Check(inView[^1] == "row-59" && !inView.Contains("pictures"), "blocks at the end: " + string.Join(",", inView));

        // Chinese arriving above moves neither the selection nor the place.
        reader.Select(At("Row 30"), 6);
        Message(reader.Handle, 0x00B6, 0, -10000);
        Message(reader.Handle, 0x00B6, 0, 25);
        int place = reader.GetPositionFromCharIndex(At("Row 30")).Y;
        view.Timeline[5].Parts.Add(Text("Row 4", "第四行"));
        Show();
        Check(reader.SelectedText == "Row 30" && At("第四行") > 0 &&
            Math.Abs(reader.GetPositionFromCharIndex(At("Row 30")).Y - place) <= reader.Font.Height, "a translation moved the reader");
        Console.WriteLine($"Passed clicks and Enter on headings, previews and pictures, and blocks in view at {reader.DeviceDpi} DPI.");
    }
}
