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

    [DllImport("user32.dll", EntryPoint = "SendMessageW")]
    static extern nint ScrollTo(nint window, uint message, nint unused, ref Point position);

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
        void Show(bool latest = true)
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
            reader.Display((view.DeviceId, view.Session.Id), lines, images, blocks, latest, links, speakers, styles, toggles, steps.HoldsPlace);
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
        string asked = "";
        var opened = new List<TranscriptPicture>();
        reader.Toggle += toggle => { toggled++; steps.Toggle(toggle, intent => asked += intent.AgentLoadWork.Block + ";", () => Show(), clicked: true); };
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
        Check(reader.SelectionLength == 1 && reader.NothingSelected, "the clicked picture is not a selection that stops the clock");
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
        Aim();
        Loading();
        Check(asked == "group;", "only the group without steps asked for them: " + asked);
        Trailing();
        Left();
        Characters();
        Merged();
        Translated();
        Check(asked == "group;slow;", "only the groups without steps asked for them: " + asked);
        Console.WriteLine($"Passed clicks and Enter on headings, previews and pictures, and blocks in view at {reader.DeviceDpi} DPI.");

        ChatView Fresh(string id) => new() { DeviceId = "fixture-host", Session = new() { Id = id }, MessageCount = 40 };
        static ChatBlock Unloaded(string id, string details) => new() { Id = id, Kind = "working", Title = $"Worked · {id}", Completed = true, Details = details };
        static ChatBlock Commands(string id, int count, string output = "") => new() { Id = id, Kind = "working",
            Title = $"Worked · {id}", Completed = true, Children = { new ChatBlock { Id = id + "-tools", Kind = "activity",
                Title = "Tools", DefaultExpanded = true, ActivityRows = { Enumerable.Range(0, count).Select(i =>
                    new ChatActivityRow { Id = $"{id}-{i}", Title = $"Run {id} {i}.", Status = "completed", Output = output.Length > 0 ? output : $"result {i}" }) } } } };
        static ChatBlock Reply(string id, string text) => new() { Id = id, Kind = "message", Message = new() { Id = id, Role = "assistant", Text = text } };
        int Y(string text) => reader.GetPositionFromCharIndex(At(text)).Y;

        // What is pressed is what opens, also when the view moves before the release.
        void Aim()
        {
            view = Fresh("aim");
            view.Timeline.Add(Commands("long", 60));
            view.Timeline[0].DefaultExpanded = true;
            Show();
            int pitch = Y("Run long 11.") - Y("Run long 10.");
            foreach (int visible in new[] { pitch / 4, pitch / 2, pitch * 3 / 4 })
            {
                Message(reader.Handle, 0x0115, 6, 0);
                var scroll = new Point(0, Y("Run long 40.") + visible - reader.ClientSize.Height);
                ScrollTo(reader.Handle, 0x04DE, 0, ref scroll); // EM_SETSCROLLPOS
                var at = On("Run long 40.");
                at.Y = reader.ClientSize.Height - Math.Max(2, visible / 2);
                Click(at);
                Check(At("result 40") > 0 && At("result 41") < 0, $"a press on a row of which {visible} px show opened: " + reader.Text[Math.Max(0, At("result") - 40)..]);
                // At 96 DPI a quarter row can expose fewer than the six
                // pixels On normally adds. Click inside the visible header.
                int rowTop = Y("Run long 40.");
                int bottom = Math.Min(reader.ClientSize.Height, Y("result 40"));
                Check(rowTop >= 0 && rowTop < bottom, $"opened row is off screen: {rowTop}..{bottom}");
                var close = On("Run long 40.");
                close.Y = rowTop + (bottom - rowTop) / 2;
                Click(close);
                Check(At("result") < 0, "the same row closes");
            }
            view = Fresh("live");
            for (int i = 0; i < 12; i++) view.Timeline.AddRange([Commands($"turn{i}", 1), Reply($"reply{i}", $"Reply {i}\n\nMore of it.")]);
            Show();
            TranscriptViewport.End(reader);
            var press = On("Worked · turn11");
            Mouse(0x0201, press);
            view.Timeline.AddRange([Commands("turn12", 1), Reply("reply12", "Reply 12\n\nMore of it.")]);
            Show();
            Check(On("Worked · turn12").Y > press.Y - 2 * pitch && On("Worked · turn11").Y < press.Y, "the tail was followed");
            Mouse(0x0202, press, 0);
            Check(At("Run turn11 0.") > 0 && At("Run turn12 0.") < 0, "a new turn between press and release");
        }

        // A group's heading stays under the pointer until its steps are in, and what is being read
        // stays when the steps of a group above it arrive.
        void Loading()
        {
            asked = "";
            view = Fresh("loading");
            view.Timeline.AddRange([Reply("intro", "Intro"), Unloaded("group", "unloaded"), Reply("reply", "Reply under the group")]);
            Show();
            int heading = Y("Worked · group");
            Check(!JumpToLatest.CanScrollDown(reader), "a conversation shorter than the window");
            Click(On("Worked · group"));
            view = view.Clone();
            view.Timeline[1].Details = "loading";
            Show();
            view = view.Clone();
            view.Timeline[1] = Commands("group", 80);
            Show();
            Check(Y("Worked · group") == heading && JumpToLatest.CanScrollDown(reader), $"the heading moved from {heading} to {Y("Worked · group")} once its steps came");
            view = view.Clone();
            view.Timeline.Add(Reply("more", "One more reply"));
            Show();
            Check(Y("Worked · group") == heading, "a later message moved the reader");

            // How much of the group's end shows, in quarters: a heading on screen would stay instead.
            foreach (int quarters in new[] { 1, 2, 3 })
            {
                view = Fresh("above" + quarters);
                view.Timeline.AddRange([Reply("intro", string.Join("\n\n", Enumerable.Range(0, 60).Select(i => $"Line {i}"))),
                    Unloaded("early", "loading"), Reply("reply", string.Join("\n\n", Enumerable.Range(0, 60).Select(i => $"Answer {i}.")))]);
                view.Timeline[1].DefaultExpanded = true;
                Show();
                Message(reader.Handle, 0x0115, 6, 0);
                int gap = (Y("Answer 0.") - Y("Worked · early")) * quarters / 4;
                var scroll = new Point(0, Y("Answer 0.") - gap);
                ScrollTo(reader.Handle, 0x04DE, 0, ref scroll);
                int answer = Y("Answer 0.");
                view = view.Clone();
                view.Timeline[1] = Commands("early", 40);
                view.Timeline[1].DefaultExpanded = true;
                Show();
                Check(At("Run early 39.") > 0 && Math.Abs(Y("Answer 0.") - answer) <= 1, $"the text being read moved from {answer} to {Y("Answer 0.")}");
            }
        }

        // A sent message is replaced once the provider has it, and the text above it stays where it is read.
        void Trailing()
        {
            static ChatBlock Sent(string id, string kind) => new() { Id = id, Kind = kind, Title = kind == "message" ? "" : "Sending",
                Message = new() { Id = id, Role = "user", Text = string.Join("\n\n", Enumerable.Range(0, 60).Select(i => $"Paragraph {i}.")) } };
            string answer = string.Join("\n\n", Enumerable.Range(0, 60).Select(i => $"Answer {i}."));
            void Place(string text, int y)
            {
                Message(reader.Handle, 0x0115, 6, 0);
                var scroll = new Point(0, Y(text) - y);
                ScrollTo(reader.Handle, 0x04DE, 0, ref scroll);
            }
            int half = reader.ClientSize.Height / 2;
            // The message starts in the upper half, then in the lower one, and then fills the window.
            foreach (var (seen, y) in new[] { ("Answer 59.", half / 4), ("Answer 59.", half * 3 / 2), ("Paragraph 30.", half) })
            {
                view = Fresh($"sent {seen} {y}");
                view.Timeline.AddRange([Reply("reply", answer), Sent("admitted:1", "admitted_send")]);
                Show();
                Place(seen, y);
                int before = Y(seen);
                Check(JumpToLatest.CanScrollDown(reader), "a place above the end");
                view = view.Clone();
                view.Timeline[1] = Sent("said", "message");
                Show();
                if (seen.StartsWith("Answer")) Check(Math.Abs(Y(seen) - before) <= 1, $"a delivered message moved '{seen}' from {before} to {Y(seen)}");
                else Check(Y("Paragraph 0.") is var start && start >= 0 && start < half, $"its own replacement is off screen: {Y("Paragraph 0.")}");
            }
            // A reply that still grows above such a row does not push away what is read.
            view = Fresh("grows");
            view.Timeline.AddRange([Reply("reply", answer), Sent("admitted:2", "admitted_send")]);
            Show();
            Place("Paragraph 0.", half * 3 / 2);
            int line = Y("Answer 59.");
            Check(line > 0 && JumpToLatest.CanScrollDown(reader), "the end of the reply is on screen");
            view = view.Clone();
            view.Timeline[0].Message.Text += "\n\nOne more.\n\nAnother one.";
            Show();
            Check(At("Another one.") > 0 && Math.Abs(Y("Answer 59.") - line) <= 1, $"a growing reply moved from {line} to {Y("Answer 59.")}");
        }

        // The steps of an opened group hold its heading only while the reader stays there.
        void Left()
        {
            view = Fresh("left");
            view.Timeline.AddRange([Reply("intro", string.Join("\n\n", Enumerable.Range(0, 60).Select(i => $"Line {i}"))), Unloaded("slow", "unloaded"),
                Reply("reply", string.Join("\n\n", Enumerable.Range(0, 60).Select(i => $"Answer {i}.")))]);
            Show();
            Message(reader.Handle, 0x0115, 6, 0);
            var scroll = new Point(0, Y("Worked · slow") - 40);
            ScrollTo(reader.Handle, 0x04DE, 0, ref scroll);
            Click(On("Worked · slow"));
            void Next(string text)
            {
                view = view.Clone();
                view.Timeline[1].Details = "loading";
                view.Timeline.Add(Reply(text, text));
                Show();
            }
            int heading = Y("Worked · slow");
            Next("First while loading");
            Check(Y("Worked · slow") == heading, "the heading moved while its steps load");
            TranscriptViewport.End(reader);
            Next("Second while loading");
            Check(steps.HoldsPlace && !JumpToLatest.CanScrollDown(reader), "a reader who went to the end no longer follows it");
            Next("Third while loading");
            Check(!JumpToLatest.CanScrollDown(reader), "the second reply after leaving");
        }

        // The heading of a merged group stays where it was clicked, and a closed one leaves only itself on screen.
        void Merged()
        {
            view = Fresh("merged");
            var turn = new ChatBlock { Id = "turn", Kind = "working", Title = "Worked · turn", Completed = true, DefaultExpanded = true };
            for (int i = 0; i < 200; i++)
                turn.Children.Add(new ChatBlock { Id = $"member-{i}", Kind = "activity", Title = "1 command", Presentation = WorkDisplay.Types.Presentation.Direct,
                    StepGroup = new() { Id = "merge:4:member-0", Title = i == 0 ? "Checks · 200 steps" : "" },
                    ActivityRows = { new ChatActivityRow { Id = $"row-{i}", Title = $"Step {i}.", Status = "completed", Output = $"result {i}" } } });
            turn.Children.Add(Reply("after", "After the group"));
            view.Timeline.AddRange([Reply("intro", "Intro"), turn]);
            Show();
            int y = Y("Checks · 200 steps");
            Check(At("Step 0.") < 0 && !reader.BlocksInView().Any(id => id.StartsWith("member-")) && reader.BlocksInView().Contains("merge:4:member-0"), "a closed group");
            Click(On("Checks · 200 steps"));
            Check(At("Step 199. · Completed  ▸") > 0 && Y("Checks · 200 steps") == y && JumpToLatest.CanScrollDown(reader) &&
                reader.BlocksInView().Contains("member-0") && !reader.BlocksInView().Contains("member-199"), $"an open group moved its heading from {y} to {Y("Checks · 200 steps")}");
            Click(On("Step 1."));
            Capture("transcript-merged");
            Check(At("result 1") > 0 && At("result 2") < 0, "a member's row opens");
            reader.Select(At("Checks"), 0);
            Message(reader.Handle, 0x0100, 13, 0);
            Check(At("Step 0.") < 0 && At("After the group") > 0 && Y("Checks · 200 steps") == y, "Enter closes the group in place");
        }

        // The Chinese is formatted like the text above it, without anything to open in it.
        void Translated()
        {
            view = Fresh("translated");
            var table = Text("| Name | See |\n| --- | --- |\n| Fast | [guide](docs/a.md) |\n");
            table.Comparison.AddRange([new() { Cells = { "名称", "参见" } }, new() { Cells = { "快", "[指南](docs/skip.md)" } }]);
            var reply = Reply("reply", "Whole source");
            reply.Parts.AddRange([Text("Read the [first page](docs/one.md).\n\n", "请读**第一页**，[链接](docs/skip.md)。"), table, Text("The end.", "- 结束")]);
            view.Timeline.AddRange([new ChatBlock { Id = "said", Kind = "message", Message = new() { Id = "said", Role = "user", Text = "Fix it.\n\nThen stop." },
                Parts = { Text("Fix it.\n\n", "修正**这里**。\n- 一项"), Text("Then stop.", "然后停下。") } }, reply]);
            Show();
            Check(reader.Text == "修正这里。\n\n• 一项\nFix it.\n然后停下。\nThen stop.\nRead the first page.\n请读第一页，链接。\nName   │   See\nFast   │   guide\n" +
                "名称   │   参见\n快   │   指南\nThe end.\n• 结束", "the text of a translated conversation: " + reader.Text);
            void Drawn(string text, Color color, bool bold)
            {
                // One by one: RichEdit takes another font for some of them.
                foreach (int index in Enumerable.Range(At(text), text.Length))
                {
                    reader.Select(index, 1);
                    Check(reader.SelectionColor.ToArgb() == color.ToArgb() && reader.SelectionFont?.Bold == bold, $"'{text}' is {reader.SelectionColor}, {reader.SelectionFont}");
                }
            }
            Drawn("这里", reader.ForeColor, true);
            foreach (var (text, bold) in new[] { ("请读", false), ("第一页", true), ("链接。", false), ("名称", true), ("参见", true), ("快   │   指南", false), ("• 结束", false) })
                Drawn(text, WorkspaceStyle.Muted, bold);
            Check(Indent("快   │") > Indent("Fast   │") && Indent("请读") == Indent("快   │"), "the Chinese is set in, the table's too");
            // One bubble holds the whole prompt, and its padding follows the last line.
            Check(Y("Read the first page.") - Y("Then stop.") > Y("然后停下。") - Y("Fix it."), "the prompt's end");
            List<string> followed = [];
            void Follow(string destination) => followed.Add(destination);
            reader.ActivateLink += Follow;
            foreach (string text in new[] { "链接。", "指南", "first page", "guide" })
            {
                reader.Select(At(text) + 1, 0);
                Message(reader.Handle, 0x0100, 13, 0);
            }
            reader.ActivateLink -= Follow;
            Check(followed.SequenceEqual(["docs/one.md", "docs/a.md"]), "links of the source only: " + string.Join(",", followed));
            Capture("transcript-translated");
        }

        // RichEdit has no NUL and no U+FFF9 to U+FFFF. Every offset after one still has to be right.
        void Characters()
        {
            string odd = "\0" + string.Concat(Enumerable.Range(0xFFF9, 7).Select(c => (char)c));
            view = Fresh("characters");
            view.Timeline.AddRange([
                new ChatBlock { Id = "said", Kind = "message", Message = new() { Id = "said", Role = "user", Text = "W\0i\0n " + odd } },
                Commands("odd", 4, "W\0i\0n\0 " + string.Concat(Enumerable.Repeat(odd, 8))), Reply("reply", $"{odd} See [the page](page.md).") ]);
            view.Timeline[1].DefaultExpanded = true;
            Show();
            for (int row = 0; row < 4; row++)
            {
                Click(On($"Run odd {row}.", 1));
                Check(reader.Text.Contains($"Run odd {row}. · Completed  ▾"), $"row {row} after characters RichEdit has not: " + reader.Text);
            }
            string starts = string.Join("|", reader.BlockOffsets.Select(b => reader.Text.Substring(b.Start, Math.Min(4, reader.TextLength - b.Start))));
            Check(starts.StartsWith("W␀i|Work|") || starts.StartsWith("W␀i␀|Work|"), "blocks start at their text: " + starts);
            Check(reader.Text[^"See the page.".Length..] == "See the page." && reader.TextLength == reader.Text.Length, "the end of the text: " + reader.Text);
        }
    }
}
