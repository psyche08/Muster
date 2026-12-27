using System.Diagnostics;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using Google.Protobuf;
using Muster.App;
using Muster.Windows;
using Page = Muster.App.Screen;

// The transcript inside the real window: a live turn, a translated conversation, its actions and an opened picture.
internal static class TranscriptShellTests
{
    [DllImport("user32.dll", EntryPoint = "SendMessageW")]
    static extern nint Message(nint window, uint message, nint first, nint second);

    static void Check(bool valid, string reason)
    {
        if (!valid) throw new Exception(reason);
    }

    static ByteString Picture(ImageFormat format)
    {
        using var image = new Bitmap(480, 270);
        using (var g = Graphics.FromImage(image))
        {
            g.Clear(Color.SteelBlue);
            g.FillEllipse(Brushes.Gold, 160, 60, 160, 150);
        }
        using var buffer = new MemoryStream();
        image.Save(buffer, format);
        return ByteString.CopyFrom(buffer.ToArray());
    }

    static MessagePart Text(string text, string chinese = "") => new() { Kind = "markdown", Text = text, Chinese = chinese };

    public static void Run(Desktop form, ViewModel initial, HistoryTranscript transcript, Action<string> capture)
    {
        var context = SynchronizationContext.Current;
        // Application.DoEvents would remove the context a decoder comes back through.
        WindowsFormsSynchronizationContext.AutoInstall = false;
        SynchronizationContext.SetSynchronizationContext(new WindowsFormsSynchronizationContext());
        var size = form.ClientSize;
        form.ClientSize = form.LogicalToDeviceUnits(new Size(1160, 950));
        try { Conversation(form, initial, transcript, capture); }
        finally
        {
            form.ClientSize = size;
            SynchronizationContext.SetSynchronizationContext(context);
            WindowsFormsSynchronizationContext.AutoInstall = true;
        }
    }

    static void Conversation(Desktop form, ViewModel initial, HistoryTranscript transcript, Action<string> capture)
    {
        void Wait(Func<bool> done, string reason)
        {
            for (var watch = Stopwatch.StartNew(); !done(); Thread.Sleep(5))
            {
                Application.DoEvents();
                Check(watch.ElapsedMilliseconds < 8000, reason);
            }
        }
        int At(string text) => transcript.Text.IndexOf(text, StringComparison.Ordinal);
        static IEnumerable<Button> Buttons(Control root) => root.Controls.OfType<Button>().Concat(root.Controls.Cast<Control>().SelectMany(Buttons));
        bool Offers(string text) => Buttons(form).Any(b => b.Text == text && b.Visible);

        var vm = initial.Clone();
        vm.Chat.Session.Id = "fixture-translated";
        vm.Chat.Timeline.Clear();
        vm.Chat.Timeline.AddRange([
            new ChatBlock { Id = "prompt", Kind = "message", Message = new() { Id = "m1", Role = "user", Text = "Fix the page.\n\nKeep the links.",
                PreviewJpegs = { Picture(ImageFormat.Jpeg) } }, Parts = { Text("Fix the page.\n\n", "修正页面。"), Text("Keep the links.", "保留链接。") } },
            new ChatBlock { Id = "worked", Kind = "working", Title = "Worked · 2 steps", Completed = true,
                StepPreview = { new ChatActivityRow { Id = "p", Title = "Run checks", Status = "failed" } },
                Children = { new ChatBlock { Id = "tools", Kind = "activity", Title = "2 commands", DefaultExpanded = true, ActivityRows = {
                    new ChatActivityRow { Id = "a", Title = "Edit page.txt", Status = "completed", Detail = "page.txt" },
                    new ChatActivityRow { Id = "b", Title = "Run checks", Status = "failed" } } } } },
            new ChatBlock { Id = "reply", Kind = "message", CanAdjust = true, Message = new() { Id = "m2", Role = "assistant", Text = "Done" },
                Parts = { Text("The page keeps its [links](docs/links.md).", "页面保留了链接。") } },
            new ChatBlock { Id = "live", Kind = "working", Title = "Working", Progress = new() {
                    StartedUnix = (ulong)DateTimeOffset.UtcNow.ToUnixTimeSeconds() - 700, TokensLabel = "1.2k tokens" },
                StepPreview = { new ChatActivityRow { Id = "l", Title = "Read page.txt", Status = "running" } },
                Children = { new ChatBlock { Id = "now", Kind = "activity", Title = "1 command", ActivityRows = {
                    new ChatActivityRow { Id = "c", Title = "Read page.txt", Status = "running" } } } } } ]);
        vm.Chat.MessageCount = 4;
        form.Render(vm);
        Application.DoEvents();
        Check(transcript.Text.EndsWith("Read page.txt · Working") && !JumpToLatest.CanScrollDown(transcript),
            "the live step under its heading: " + transcript.Text);
        // Windows keeps a window within the screen, and a small one does not show the picture and the tail at once.
        Message(transcript.Handle, 0x0115, 6, 0); // WM_VSCROLL, SB_TOP
        Wait(() =>
        {
            using var frame = new Bitmap(transcript.Width, transcript.Height);
            transcript.DrawToBitmap(frame, transcript.ClientRectangle);
            var at = transcript.GetPositionFromCharIndex(0);
            var pixel = frame.GetPixel(at.X + 20, Math.Max(0, at.Y) + 20);
            return at.Y >= 0 && pixel.B > 150 && pixel.R < 100;
        }, "the thumbnail");
        WorkspaceLayoutTests.CheckBubble(transcript, At("修正页面。"));
        capture("transcript-live.png");
        Check(Offers("Open image") && Offers("Reply actions") && Offers("Work steps"), "transcript actions");

        // The clock moves each second and rewrites neither the document nor what is selected.
        transcript.Select(At("Fix the page"), 7);
        var updates = new WorkspaceLayoutTests.DocumentUpdates();
        updates.AssignHandle(transcript.Handle);
        string before = transcript.Text;
        Wait(() => { form.Render(vm); return transcript.Text != before; }, "a running clock");
        updates.ReleaseHandle();
        Check(updates.Replacements == 0 && transcript.SelectedText == "Fix the" && transcript.Text.EndsWith("Read page.txt · Working"),
            $"the clock of a turn with a step under it rewrote the document {updates.Replacements} times");

        transcript.Select(0, 0);
        var heading = transcript.GetPositionFromCharIndex(At("Worked · 2 steps"));
        nint point = heading.X + 6 | heading.Y + 8 << 16;
        Message(transcript.Handle, 0x0201, 1, point);
        Message(transcript.Handle, 0x0202, 0, point);
        Check(At("2 commands  ▾") > 0 && At("Edit page.txt · Completed  ▸") > 0 &&
            transcript.GetPositionFromCharIndex(At("Worked · 2 steps")).Y == heading.Y, "a click on a heading in the window: " + transcript.Text);

        // An opened picture takes the place of the conversation, and its bitmap goes when the reader returns.
        form.ClientSize = form.LogicalToDeviceUnits(new Size(1160, 650));
        Application.DoEvents();
        transcript.Select(At("Fix the page"), 7);
        Message(transcript.Handle, 0x0115, 6, 0); // WM_VSCROLL, SB_TOP
        Application.DoEvents();
        int place = transcript.GetPositionFromCharIndex(transcript.SelectionStart).Y;
        Check(JumpToLatest.CanScrollDown(transcript), "a place above the tail");
        var image = vm.Clone();
        image.Screen = Page.File;
        image.File = new() { TranscriptImage = true, Loading = true };
        form.Render(image);
        image = image.Clone();
        image.File = new() { TranscriptImage = true, Content = Picture(ImageFormat.Png) };
        form.Render(image);
        var view = (ImageView)form.Controls.Find("PreviewImage", true).Single();
        Wait(() => view.Visible, "the original of a picture");
        Check(form.Controls.Find("ImageSize", true).Single().Text == "480 × 270 pixels" && !transcript.Visible, "original and its size");
        capture("transcript-image.png");
        form.Render(vm);
        Application.DoEvents();
        Check(transcript.Visible && !view.Visible && form.Controls.Find("ImageSize", true).Single().Parent!.Visible == false && At("2 commands  ▾") > 0 &&
            transcript.SelectedText == "Fix the" && transcript.GetPositionFromCharIndex(transcript.SelectionStart).Y == place,
            $"back from the picture: {transcript.SelectedText}, {transcript.GetPositionFromCharIndex(transcript.SelectionStart).Y}/{place}");
        // Any other page lets go of the conversation, and opening it again starts at its end.
        var list = initial.Clone();
        list.Screen = Page.Agents;
        form.Render(list);
        Application.DoEvents();
        Check(transcript.TextLength == 0 && !transcript.Visible, "a conversation kept behind the directory");
        form.Render(vm);
        Application.DoEvents();
        Check(At("2 commands") < 0 && !JumpToLatest.CanScrollDown(transcript), "a conversation opened again");

        // The reader's own message comes on screen once, wherever they had scrolled to.
        void ToTop() => Message(transcript.Handle, 0x0115, 6, 0);
        ToTop();
        var sending = vm.Clone();
        sending.Chat.Timeline.Add(new ChatBlock { Id = "admitted", Kind = "admitted_send", Title = "Sending",
            Message = new() { Id = "m3", Role = "user", Text = string.Join("\n\n", Enumerable.Range(1, 30).Select(i => $"Paragraph {i} of a long message.")) } });
        form.Render(sending);
        Application.DoEvents();
        Check(!JumpToLatest.CanScrollDown(transcript), "an admitted message stayed below the view");
        ToTop();
        sending = sending.Clone();
        sending.Chat.Timeline[^1].Title = "Delivery not confirmed";
        form.Render(sending);
        Application.DoEvents();
        Check(At("Delivery not confirmed") > 0 && JumpToLatest.CanScrollDown(transcript), "its next state moved the reader");
        // A later message goes on screen too. Once it is delivered, the older one is the last again and nothing is new.
        sending = sending.Clone();
        sending.Chat.Timeline.Add(new ChatBlock { Id = "later", Kind = "admitted_send", Title = "Sending", Message = new() { Id = "m4", Role = "user", Text = "Later" } });
        form.Render(sending);
        Application.DoEvents();
        Check(!JumpToLatest.CanScrollDown(transcript), "a second message stayed below the view");
        ToTop();
        sending = sending.Clone();
        sending.Chat.Timeline.RemoveAt(sending.Chat.Timeline.Count - 1);
        form.Render(sending);
        Application.DoEvents();
        Check(JumpToLatest.CanScrollDown(transcript), "a delivered message brought the reader to an older one");
        Paging(form, transcript);
        Approval(form, sending, transcript, capture);
        Growing(form, vm, transcript);
        Console.WriteLine("Passed the live step, a translated conversation, clicks and an opened picture in the window.");
    }

    // Page Up and Page Down in the composer page the conversation while the draft is on screen as a whole.
    static void Paging(Desktop form, HistoryTranscript transcript)
    {
        var editor = form.Controls.Find("ReadingColumn", true).Single().Controls.OfType<ComposerSurface>().Single().Controls.OfType<ChatInput>().Single();
        string kept = editor.Text;
        void Press(Keys key) => Message(editor.Handle, 0x0100, (nint)key, 0); // WM_KEYDOWN
        int Top() => TranscriptViewport.TopEdge(transcript).Char;
        editor.Text = "A draft of\r\ntwo lines";
        editor.Select(14, 2);
        TranscriptViewport.End(transcript);
        int tail = Top();
        Press(Keys.PageUp);
        int above = Top();
        Check(above < tail && JumpToLatest.CanScrollDown(transcript) && editor.SelectionStart == 14 && editor.SelectionLength == 2 && editor.Text.EndsWith("two lines"),
            $"Page Up in the composer: {above}/{tail}, caret {editor.SelectionStart}");
        Press(Keys.PageDown);
        Check(Top() > above, "Page Down in the composer");
        // The candidates of an input method have pages of their own.
        TranscriptViewport.End(transcript);
        Message(editor.Handle, 0x010D, 0, 0); // WM_IME_STARTCOMPOSITION
        Press(Keys.PageUp);
        Message(editor.Handle, 0x010E, 0, 0); // WM_IME_ENDCOMPOSITION
        Check(Top() == tail, "a page of candidates scrolled the conversation");
        // So has a draft longer than the editor.
        editor.Text = string.Join("\r\n", Enumerable.Range(1, 60).Select(i => $"Line {i}"));
        editor.Select(editor.TextLength, 0);
        Press(Keys.PageUp);
        Check(Top() == tail && editor.SelectionStart < editor.TextLength, "a long draft pages itself");
        editor.Text = kept;
        Console.WriteLine("Passed paging the conversation from the composer.");
    }

    // The exact command to approve stands out from the conversation above it.
    static void Approval(Desktop form, ViewModel vm, HistoryTranscript transcript, Action<string> capture)
    {
        const string prompt = "Run this command?\r\n\r\n  sample --check *all* `now`";
        vm = vm.Clone();
        var ask = new Muster.V1.PendingInteraction { Id = "fixture-approval", Kind = "approval", Prompt = prompt,
            Actions = { new Muster.V1.InteractionAction { Id = "allow", Label = "Allow once" } } };
        vm.Chat.Interactions.Add(ask);
        string Font(int index)
        {
            transcript.Select(index, 1);
            return transcript.SelectionFont!.Name;
        }
        foreach (var (kind, font) in new[] { ("approval", "Consolas"), ("question", "Segoe UI") })
        {
            ask.Kind = kind;
            form.Render(vm);
            Application.DoEvents();
            if (kind == "approval") capture("transcript-approval.png");
            string shown = prompt.ReplaceLineEndings("\n");
            int start = transcript.Text.IndexOf(shown, StringComparison.Ordinal);
            Check(start > 0 && Font(start) == font && Font(start + shown.Length - 1) == font && Font(start - 2) == "Segoe UI", $"the prompt of an {kind}: {transcript.Text[^80..]}");
            transcript.Select(start, 0);
            int indent = transcript.SelectionIndent;
            transcript.Select(start + shown.Length, 0);
            Check(kind != "approval" || indent > 0 && transcript.SelectionIndent == indent, $"the last line of a command is at {transcript.SelectionIndent}, not {indent}");
            vm = vm.Clone();
            ask = vm.Chat.Interactions.Single();
        }
        Console.WriteLine("Passed the command of an approval.");
    }

    // A reply that waits for its translation has a line for each paragraph, and still grows in place.
    static void Growing(Desktop form, ViewModel vm, HistoryTranscript transcript)
    {
        vm = vm.Clone();
        vm.Chat.Session.Id = "fixture-growing";
        vm.Chat.Timeline.Clear();
        vm.Chat.Timeline.Add(new ChatBlock { Id = "reply", Kind = "message", TranslationPending = true, Message = new() { Id = "m", Role = "assistant", Text = "Whole" },
            Parts = { Text("First **paragraph**.\n\n"), Text("Second") } });
        vm.Chat.MessageCount = 1;
        form.Render(vm);
        Application.DoEvents();
        // The last paragraph stands where it does once another follows.
        Size Gap() => new(transcript.GetPositionFromCharIndex(transcript.Text.IndexOf("Second")) - new Size(transcript.GetPositionFromCharIndex(0)));
        var gap = Gap();
        Check(gap.Width == 0 && gap.Height > 0, $"the last paragraph is {gap} from the first");
        var updates = new WorkspaceLayoutTests.DocumentUpdates();
        updates.AssignHandle(transcript.Handle);
        for (int i = 0; i < 3; i++)
        {
            vm = vm.Clone();
            vm.Chat.Timeline[0].Parts[1].Text += " grows";
            form.Render(vm);
            Application.DoEvents();
        }
        Check(updates.Replacements == 0 && transcript.Text == "First paragraph.\nSecond grows grows grows", $"{updates.Replacements} documents: {transcript.Text}");
        vm = vm.Clone();
        vm.Chat.Timeline[0].Parts.Add(Text("Third"));
        form.Render(vm);
        Application.DoEvents();
        updates.ReleaseHandle();
        Check(updates.Replacements == 1 && transcript.Text.EndsWith("grows\nThird"), "a new paragraph: " + transcript.Text);
        Check(Gap() == gap, $"the last paragraph was {gap} from the first, and {Gap()} once another followed");
        // One that ends in formatted text is no different.
        foreach (string ending in new[] { "Second **bold**", "Second `code`", "Second [link](docs/a.md)" })
        {
            vm = vm.Clone();
            vm.Chat.Timeline[0].Parts.Clear();
            vm.Chat.Timeline[0].Parts.AddRange([Text("First"), Text(ending)]);
            form.Render(vm);
            Application.DoEvents();
            Check(Gap().Width == 0, $"'{ending}' at the end is {Gap()} from the first");
        }
        // Also one that Rust did not split, under a message with a plain end.
        int Left(string ending)
        {
            vm = vm.Clone();
            vm.Chat.Timeline[0].Parts.Clear();
            vm.Chat.Timeline[0].Parts.Add(Text(ending));
            form.Render(vm);
            Application.DoEvents();
            return transcript.GetPositionFromCharIndex(transcript.Text.IndexOf("Alone")).X;
        }
        Check(Left("Alone and **bold**") == Left("Alone and plain"), "a single part that ends in bold text");

        // What the window asks for, once, while the message waits on screen.
        var asked = new List<Intent>();
        vm = vm.Clone();
        vm.Chat.Session.Id = "fixture-asking";
        form.Render(vm);
        Application.DoEvents();
        form.AskForView(asked.Add);
        Check(asked.Single().TranslationAction is { Action: TranslationAction.Types.Action.Visible, Session: "fixture-asking", MessageId: "m" },
            "the translation of what is on screen: " + string.Join("|", asked));
        form.AskForView(asked.Add);
        Check(asked.Count == 1, "asked again");

        // A heading in the Chinese of a prompt gets a bubble as wide as it needs.
        vm = vm.Clone();
        vm.Chat.Session.Id = "fixture-heading";
        vm.Chat.Timeline.Clear();
        vm.Chat.Timeline.Add(new ChatBlock { Id = "prompt", Kind = "message", Message = new() { Id = "h", Role = "user", Text = "Short" },
            Parts = { Text("Short", "# 修正示例页面的标题和链接\n\n短") } });
        form.Render(vm);
        Application.DoEvents();
        int start = transcript.Text.IndexOf("修正示例"), end = transcript.Text.IndexOf("链接") + 1;
        Check(start >= 0 && transcript.GetPositionFromCharIndex(start).Y == transcript.GetPositionFromCharIndex(end).Y, "a heading wrapped in its bubble");
        // So does code, whose letters are wider than the prose they stand in.
        vm = vm.Clone();
        vm.Chat.Session.Id = "fixture-code";
        vm.Chat.Timeline[0].Parts[0] = Text("Short", "运行 `git diff --stat --ignore-all-space --find-renames`\n\n短");
        form.Render(vm);
        Application.DoEvents();
        (start, end) = (transcript.Text.IndexOf("运行"), transcript.Text.IndexOf("renames") + 6);
        Check(start >= 0 && transcript.GetPositionFromCharIndex(start).Y == transcript.GetPositionFromCharIndex(end).Y, "code wrapped in its bubble");
        Console.WriteLine("Passed a growing reply that waits for its translation.");
    }
}
