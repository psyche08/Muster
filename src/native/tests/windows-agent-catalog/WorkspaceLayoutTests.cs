using System.Diagnostics;
using System.Drawing.Imaging;
using Muster.App;
using Muster.V1;
using Muster.Windows;
using Page = Muster.App.Screen;

internal static class WorkspaceLayoutTests
{
    public static void Run(string? captures)
    {
        LongConversation();
        // A nonexistent fixture socket keeps this real form independent of the installed node.
        using var form = new Desktop(true, Path.Combine(Path.GetTempPath(), Guid.NewGuid().ToString("N"), "musterd.sock"));
        form.ShowInTaskbar = false;
        form.StartPosition = FormStartPosition.Manual;
        form.Location = new Point(-20000, -20000);
        form.Show();
        var timeout = Stopwatch.StartNew();
        while (form.Controls.Find("WorkspaceTitle", true).Single().Text != "Muster could not connect")
        {
            Application.DoEvents();
            if (timeout.Elapsed.TotalSeconds > 12) throw new Exception("Isolated form did not finish startup");
            Thread.Sleep(20);
        }
        // Project the connected workspace after the isolated startup failure.
        form.Controls.OfType<TableLayoutPanel>().Single().Enabled = true;
        var switcher = form.Controls.Find("WorkspaceSwitcher", true).Single();
        var nav = switcher.Parent!;
        var back = nav.Controls.OfType<Button>().Single();
        string[] Tabs() => switcher.Controls.OfType<Button>().Where(b => b.Visible).Select(b => b.Text).ToArray();
        var directory = new AgentsView { DeviceId = "*" };
        var group = new AgentCatalogSection { Key = "recent", Title = "Recent sessions", Count = 4, Expanded = true };
        foreach (string title in new[] { "Review the onboarding flow", "Release checklist", "Investigate a slow query", "Plan the next iteration" })
            group.Rows.Add(new AgentCatalogRow { Key = title, SourceLabel = "Codex", LaunchLabel = "CLI",
                Session = new() { Id = title, Title = title, Provider = "Codex", DeviceId = "sample", DeviceName = "Workstation" } });
        group.Rows[1].Depth = 1;
        group.Rows[0].Expandable = group.Rows[0].Expanded = true;
        group.Rows[2].Activity = "active";
        group.Rows[2].ActivityHint = "The current turn is working.";
        directory.Sections.Add(group);
        directory.NewSession = new() { DeviceId = "sample", Provider = "codex-cli", Devices = { new NewSessionDevice {
            DeviceId = "sample", Name = "Workstation", IsSelf = true,
            Providers = { new NewSessionProvider { Id = "codex-cli", Label = "Codex CLI", Kind = "cli" } } } } };
        var vm = new ViewModel { Screen = Page.Agents, Workspace = Page.Agents, Agents = directory,
            DevicePicker = new() { Online = 1, Devices = { new DeviceChoice { DeviceId = "sample", Name = "Workstation",
                Kind = "desktop", Online = true, IsSelf = true, Detail = "This device" } } } };
        var workspace = form.Controls.Find("Workspace", true).Single();
        var detail = form.Controls.Find("WorkspaceDetail", true).Single();
        var sidebar = workspace.Controls.OfType<AgentSidebar>().Single();
        var search = form.Controls.Find("AgentSearchBar", true).Single();
        var column = detail.Controls.Find("ReadingColumn", true).Single();
        var surface = column.Controls.OfType<ComposerSurface>().Single();
        var composer = surface.Controls.OfType<ChatInput>().Single();
        var submit = (Button)surface.Controls.Find("SendDraft", true).Single();
        void Capture(string name)
        {
            if (captures == null) return;
            using var bitmap = new Bitmap(form.ClientSize.Width, form.ClientSize.Height);
            // Capture the whole client, including native child controls, without the offscreen title bar.
            using var whole = new Bitmap(form.Width, form.Height);
            form.DrawToBitmap(whole, new Rectangle(Point.Empty, form.Size));
            var origin = form.PointToScreen(Point.Empty) - new Size(form.Left, form.Top);
            using (var g = Graphics.FromImage(bitmap))
                g.DrawImage(whole, new Rectangle(Point.Empty, bitmap.Size), new Rectangle(origin, bitmap.Size), GraphicsUnit.Pixel);
            bitmap.Save(Path.Combine(captures, name), ImageFormat.Png);
        }
        var reference = vm.Clone();
        reference.MulticaWorkspace = new() { Visible = true };
        reference.DevicePicker.Overflow = true;
        for (int i = 1; i <= 5; i++)
            reference.DevicePicker.Devices.Add(new DeviceChoice { DeviceId = $"device-{i}", Name = $"Sample {i}" });
        form.ClientSize = form.LogicalToDeviceUnits(new Size(1841, 1050));
        form.Render(reference);
        Application.DoEvents();
        if (Tabs().Length != 4 || sidebar.Width != workspace.Width / 4 || !search.Visible ||
            search.Width != form.LogicalToDeviceUnits(327) || search.Left < nav.Right ||
            switcher.Controls.Cast<Control>().Select(c => c.Width).Distinct().Count() != 1)
            throw new Exception($"Desktop reference layout {sidebar.Width}/{workspace.Width}, {search.Bounds}, {nav.Bounds}");
        Capture("workspace-desktop.png");
        foreach (int width in new[] { 1841, 1160, 760 })
        {
            form.ClientSize = form.LogicalToDeviceUnits(new Size(width, width == 1841 ? 1050 : 650));
            vm.Screen = Page.Agents;
            vm.CanGoBack = false;
            form.Render(vm);
            Application.DoEvents();
            if (!Tabs().SequenceEqual(["Agents", "Terminals", "Remote"]) || back.Visible ||
                switcher.Controls[0].AccessibleDescription == null || switcher.Right > nav.ClientSize.Width)
                throw new Exception("Windows workspace navigation");
            if (!sidebar.Visible || detail.Left != sidebar.Right || detail.Height != sidebar.Height ||
                !column.Controls.OfType<Panel>().SelectMany(panel => panel.Controls.OfType<WorkspaceWelcome>()).Single().Visible)
                throw new Exception("Directory and welcome did not split the workspace");
            if (width == 1160) Capture("workspace-agents.png");
            var sidebarButtons = sidebar.Controls.OfType<FlowLayoutPanel>().Single().Controls.OfType<Button>().ToList();
            if (!sidebarButtons.Any(b => b.Visible && b.Enabled && b.Text == "New session") ||
                !sidebar.Controls.OfType<DeviceTabs>().Single().Controls.OfType<Button>()
                    .Any(b => b.Visible && b.Text == "All devices"))
                throw new Exception("Agents directory lacks the device picker or the new-session entry");
            vm.Screen = Page.Chat;
            vm.CanGoBack = true;
            vm.Chat = new ChatView { DeviceId = "sample", Session = group.Rows[0].Session,
                CanBrowseFiles = true, ProviderLabel = "Codex CLI", AttachmentCountLimit = 4,
                CurrentModel = "Sample model", CurrentEffort = "Medium",
                MessageCount = 2, Draft = new() { Text = "Review the first-run screen next." }, ComposerPlaceholder = "Reply to this session",
                Timeline = {
                    new ChatBlock { Id = "q", Kind = "message", Message = new AgentMessage
                        { Id = "q", Role = "user", Kind = "text", Text = "Which part of onboarding should we review first?" } },
                    new ChatBlock { Id = "a", Kind = "message", Message = new AgentMessage
                        { Id = "a", Role = "assistant", Kind = "text", Text = "## First run\n\nStart with the **first-run window**. Check the `Continue` button.\n\n- Open the next screen\n- Return to the conversation." } }
                } };
            form.Render(vm);
            Application.DoEvents();
            var header = detail.Controls.Find("WorkspaceTitle", true).Single().Parent!;
            var context = header.Controls.Find("SessionContext", true).Single();
            if (!switcher.Visible || back.Visible || !search.Visible || !context.Visible || !context.Text.Contains("Workstation") ||
                context.Dock != (width == 760 ? DockStyle.Bottom : DockStyle.Right) ||
                !header.Controls.OfType<FlowLayoutPanel>().Single().Visible || header.Controls[0].Width <= 0)
                throw new Exception("Split conversation header or navigation missing");
            var transcript = column.Controls.OfType<Panel>().SelectMany(panel => panel.Controls.OfType<HistoryTranscript>()).Single();
            if (!transcript.Visible || !transcript.Text.Contains("Start with the first-run window."))
                throw new Exception("Conversation body missing from the reader");
            int emphasis = transcript.Text.IndexOf("first-run window", StringComparison.Ordinal);
            transcript.Select(emphasis, "first-run window".Length);
            if (transcript.SelectionFont?.Bold != true) throw new Exception("Markdown emphasis lost");
            transcript.Select(transcript.Text.IndexOf("Continue", StringComparison.Ordinal), 8);
            if (transcript.SelectionFont?.Name != "Consolas") throw new Exception("Inline code font lost");
            transcript.Select(0, 0);
            var first = transcript.GetPositionFromCharIndex(0);
            var last = transcript.GetPositionFromCharIndex(transcript.TextLength - 1);
            if (first.Y < 0 || last.Y >= transcript.ClientSize.Height)
                throw new Exception($"Short conversation outside viewport at {width}: {first}..{last}, size {transcript.ClientSize}");
            if (!composer.Visible || sidebar.RectangleToScreen(sidebar.ClientRectangle).IntersectsWith(
                    composer.RectangleToScreen(composer.ClientRectangle)) || detail.Height != sidebar.Height)
                throw new Exception("Composer displaced or overlapped the directory");
            if (!submit.Visible || !submit.Enabled || submit.Width < form.LogicalToDeviceUnits(30) ||
                submit.PointToScreen(Point.Empty).Y < composer.PointToScreen(new Point(0, composer.Height)).Y)
                throw new Exception("Send action unavailable or clipped");
            if (surface.Width > form.LogicalToDeviceUnits(760) || transcript.Width != surface.Width ||
                Math.Abs(surface.Left - (column.Width - surface.Right)) > 1 ||
                !surface.Controls.Find("ModelLabel", true).Single().Text.Contains("Sample model") ||
                !surface.Controls.Find("AddAttachment", true).Single().Visible)
                throw new Exception($"Conversation column or footer mismatch at {width}: {surface.Bounds}, {transcript.Bounds}");
            if (width == 1841 && (surface.Width != form.LogicalToDeviceUnits(760) ||
                composer.Width != form.LogicalToDeviceUnits(728)))
                throw new Exception($"Mac column mismatch: {surface.Bounds}, {composer.Bounds}");
            Capture(width switch { 1841 => "session-desktop.png", 1160 => "workspace-conversation.png", _ => "workspace-compact.png" });
            CheckBubble(transcript, 0);
            if (width == 1160)
            {
                Streaming(form, vm, transcript, composer, submit);
                var longChat = vm.Clone();
                longChat.Chat.Session.Id = "long-thread";
                longChat.Chat.Timeline.Insert(0, new ChatBlock { Id = "past", Kind = "message",
                    Message = new AgentMessage { Role = "assistant", Text = string.Concat(Enumerable.Repeat("Earlier reply.\n", 100)) } });
                longChat.Chat.Timeline.Insert(2, new ChatBlock { Id = "thought", Kind = "reasoning", Title = "Reasoning" });
                longChat.Chat.Timeline.Insert(3, new ChatBlock { Id = "tool", Kind = "activity", Title = "1 command",
                    DefaultExpanded = true, ActivityRows = { new ChatActivityRow { Id = "step", Title = "Read sample", Status = "completed" } } });
                longChat.Chat.MessageCount = (uint)longChat.Chat.Timeline.Count;
                // Text is relatively taller at 100% scaling: room for the prompt above the last reply.
                form.ClientSize = form.LogicalToDeviceUnits(new Size(1160, 760));
                form.Render(longChat);
                transcript.Focus();
                Application.DoEvents();
                if (JumpToLatest.CanScrollDown(transcript))
                    throw new Exception($"Long thread did not open at the end, y={transcript.GetPositionFromCharIndex(transcript.TextLength - 1).Y}/{transcript.ClientSize.Height}, caret={transcript.SelectionStart}/{transcript.TextLength}");
                CheckBubble(transcript, transcript.Text.IndexOf("Which part", StringComparison.Ordinal));
                Capture("opening-work-steps.png");
                int heading = transcript.Text.IndexOf("Reasoning", StringComparison.Ordinal);
                int detailIndex = transcript.Text.IndexOf("Read sample", StringComparison.Ordinal);
                transcript.Select(heading, 3);
                if (transcript.SelectionFont?.Bold != true || transcript.SelectionColor != WorkspaceStyle.Muted ||
                    transcript.GetPositionFromCharIndex(detailIndex).X <= transcript.GetPositionFromCharIndex(heading).X)
                    throw new Exception("Work headings and indented tool details lost their hierarchy");
                int indent = transcript.GetPositionFromCharIndex(detailIndex).X;
                longChat.Chat.Timeline.RemoveAt(4);
                longChat.Chat.MessageCount--;
                longChat.Chat.ContentRevision++;
                form.Render(longChat);
                Application.DoEvents();
                if (!transcript.Text.EndsWith("Read sample · Completed") ||
                    transcript.GetPositionFromCharIndex(detailIndex).X != indent)
                    throw new Exception("Tool row lost its indent or gained a newline at the end of a live turn");
                TranscriptShellTests.Run(form, vm, transcript, Capture);
            }
            if (width == 760)
            {
                var turns = vm.Clone();
                const string notice = "已加载之前的消息";
                var status = new ChatBlock { Id = "notice", Kind = "notice", Title = notice,
                    Message = new AgentMessage { Id = "notice", Role = "system", Text = notice } };
                var onlyNotice = vm.Clone();
                onlyNotice.Chat.Timeline.Clear();
                onlyNotice.Chat.Timeline.Add(status);
                onlyNotice.Chat.MessageCount = 1;
                var handle = transcript.Handle;
                form.Render(onlyNotice);
                Application.DoEvents();
                transcript.SelectAll();
                if (!transcript.Visible || !transcript.ReadOnly || transcript.SelectedText != notice ||
                    transcript.SelectionColor != WorkspaceStyle.Muted || transcript.SelectionFont?.SizeInPoints >= transcript.Font.SizeInPoints)
                    throw new Exception("System notice did not use the read-only reader's secondary style");
                transcript.Select(0, 0);
                const string prompt = "请看一下这个页面。\n\n窗口缩小后，这段比较长的提问需要自动换行，文字应该仍然在同一个气泡中。\n谢谢！";
                turns.Chat.Timeline[0].Message.Text = prompt;
                turns.Chat.Timeline[1].Message.Text = "我会检查窗口缩小后的换行和间距。";
                turns.Chat.Timeline.Insert(0, status);
                turns.Chat.Timeline.Add(new ChatBlock { Id = "followup", Kind = "message",
                    Message = new AgentMessage { Id = "followup", Role = "user", Kind = "text", Text = "继续" } });
                turns.Chat.MessageCount = (uint)turns.Chat.Timeline.Count;
                form.Render(turns);
                Application.DoEvents();
                Capture("prompt-bubbles.png");
                int promptIndex = transcript.Text.IndexOf(prompt, StringComparison.Ordinal);
                CheckBubble(transcript, promptIndex);
                CheckBubble(transcript, transcript.Text.IndexOf("继续", StringComparison.Ordinal));
                if (!transcript.Text.EndsWith("继续") || transcript.GetPositionFromCharIndex(transcript.TextLength - 2).X < transcript.Width / 2)
                    throw new Exception("Last user turn lost its trailing alignment or gained extra characters");
                transcript.SelectAll();
                if (transcript.Handle != handle || transcript.SelectedText != $"{notice}\n{prompt}\n{turns.Chat.Timeline[2].Message.Text}\n继续")
                    throw new Exception("The mixed conversation did not remain one selectable document");
                transcript.Select(promptIndex, prompt.Length);
                form.ClientSize = form.LogicalToDeviceUnits(new Size(1160, 650));
                Application.DoEvents();
                if (transcript.SelectedText != prompt || transcript.GetPositionFromCharIndex(promptIndex).X < transcript.Width / 4)
                    throw new Exception("Resize changed the prompt selection or exceeded the wide bubble limit");
                transcript.Select(0, 0);
                CheckBubble(transcript, promptIndex);
                var reply = new ChatBlock { Id = "reply", Kind = "message",
                    Message = new AgentMessage { Id = "reply", Role = "assistant", Text = "好的" } };
                turns.Chat.Timeline.Add(reply);
                turns.Chat.MessageCount++;
                form.Render(turns);
                Application.DoEvents();
                transcript.Select(promptIndex, prompt.Length);
                for (int i = 0; i < 3; i++)
                {
                    turns = turns.Clone();
                    turns.Chat.Timeline[^1].Message.Text += "。";
                    turns.Chat.ContentRevision++;
                    form.Render(turns);
                    Application.DoEvents();
                    if (transcript.SelectedText != prompt || transcript.Handle != handle)
                        throw new Exception("Reply append replaced the reader or changed the prompt selection");
                    CheckBubble(transcript, promptIndex);
                }
                form.ClientSize = form.LogicalToDeviceUnits(new Size(760, 650));
                Application.DoEvents();
            }
        }
        ComposerLayoutTests.Run(form, vm, Capture);
        vm.MulticaWorkspace = new() { Visible = true };
        vm.Screen = Page.Files;
        form.Render(vm);
        if (!sidebar.Visible || !back.Visible || !Tabs().Contains("Multica"))
            throw new Exception("File detail lost the shared directory, Back or Multica");
        vm.Screen = Page.Chat;
        vm.Chat.CanBrowseFiles = false;
        vm.Chat.Voice = new() { Setup = true };
        form.Render(vm);
        if (!surface.Controls.Find("VoiceSetup", true).Single().Visible)
            throw new Exception("Composer lacks the voice setup entry");
        vm.Chat.Voice = null;
        var confirmation = (CheckBox)detail.Controls.Find("RequireLockedUseAuth", true).Single();
        if (confirmation.Visible) throw new Exception("Device preference visible in a conversation");
        vm.Screen = Page.Settings;
        form.Render(vm);
        if (switcher.Visible || !back.Visible || sidebar.Visible || search.Visible)
            throw new Exception("Settings must have Back without the workspace switcher or directory");
        var categories = (ListBox)workspace.Controls.Find("SettingsGroups", true).Single();
        categories.SelectedItem = categories.Items.Cast<object>().Single(item => item.ToString() == L.T("settings_group_device"));
        if (!confirmation.Visible || confirmation.Checked) throw new Exception("Expected confirmation disabled by default");
        vm.RequireLockedUseAuth = true;
        form.Render(vm);
        if (!confirmation.Checked) throw new Exception("Saved Locked Use preference missing from Settings");
        SettingsPagesTests.Run(form, vm, Capture);
        TranslationSettingsTests.Page(form, vm, Capture);
        vm.Screen = vm.Workspace = Page.Terminals;
        vm.CanGoBack = false;
        vm.Terminals = new TerminalsView { DeviceId = "sample", CanCreate = true,
            Sources = { new TerminalSource { Source = "windows-terminal", Label = "Windows Terminal" },
                        new TerminalSource { Source = "wsl/test", Label = "WSL · Test Linux" } },
            Sessions = { new TerminalSession { Id = "windows-terminal:fixture", Title = "Build log", Source = "windows-terminal",
                    DeviceId = "sample", DeviceName = "Workstation", Cols = 120, Rows = 40 },
                new TerminalSession { Id = "pty:sample", Title = "WSL · Test Linux", Source = "pty",
                    DeviceId = "sample", DeviceName = "Workstation", Cols = 96, Rows = 32 } } };
        form.Render(vm);
        Application.DoEvents();
        var terminals = (TerminalDirectory)detail.Controls.Find("TerminalDirectory", true).Single();
        var sessions = (ListBox)terminals.Controls.Find("TerminalSessions", true).Single();
        if (!sessions.Visible || sessions.Items.Count != 2 || sessions.Width < detail.Width * 0.8 ||
            sessions.Height < sessions.ItemHeight * 2) throw new Exception("Terminal directory clipped");
        Capture("workspace-terminals.png");
        vm.Terminals.Sessions.Clear();
        vm.Terminals.CanCreate = false;
        vm.Terminals.DeviceId = "*";
        form.Render(vm);
        if (!terminals.Controls.Find("TerminalEmpty", true).Single().Visible ||
            terminals.Controls.Find("TerminalCreate", true).Single().Visible) throw new Exception("Aggregate terminal directory");
        Capture("workspace-terminals-empty.png");
        Console.WriteLine($"Passed desktop layout at three widths, session header, composer and Locked Use settings, {form.DeviceDpi} DPI.");
    }

    internal static void CheckBubble(HistoryTranscript reader, int index)
    {
        if (SystemInformation.HighContrast) return;
        int Px(int value) => reader.LogicalToDeviceUnits(value);
        var point = reader.GetPositionFromCharIndex(index);
        if (point.Y < 0 || point.Y + Px(28) >= reader.Height)
            throw new Exception($"The prompt is off screen: {point} in {reader.ClientSize}");
        using var bitmap = new Bitmap(reader.Width, reader.Height);
        reader.DrawToBitmap(bitmap, reader.ClientRectangle);
        bool Tinted(int x, int y) => bitmap.GetPixel(x, y).R is >= 240 and <= 248;
        if (point.X < Px(16) || !Tinted(point.X - Px(8), point.Y + Px(28)) ||
            !Tinted(point.X + Px(6), point.Y + Px(12)) || Tinted(point.X - Px(15), point.Y + Px(9)))
            throw new Exception($"Missing prompt padding or rounded corner at {point}");
    }

    static void Streaming(Desktop form, ViewModel initial, HistoryTranscript transcript, ChatInput editor, Button send)
    {
        var title = form.Controls.Find("WorkspaceTitle", true).Single();
        var vm = initial.Clone();
        int resets = 0, rewrites = 0;
        void Reset(object? sender, EventArgs e) => resets++;
        void Rewrite(object? sender, EventArgs e) => rewrites++;
        title.TextChanged += Reset;
        editor.SizeChanged += Reset;
        send.VisibleChanged += Reset;
        transcript.VisibleChanged += Reset;
        transcript.TextChanged += Rewrite;
        editor.Select(1, 4);
        var draft = editor.Text;
        form.Render(vm);
        if (rewrites != 0) throw new Exception("Unchanged conversation was rewritten");
        if (JumpToLatest.CanScrollDown(transcript)) throw new Exception("Short reply appears scrollable");
        vm.Chat.Timeline[1].Message.Text += string.Concat(Enumerable.Repeat("\n\nAnother paragraph.", 80));
        form.Render(vm);
        Application.DoEvents();
        if (JumpToLatest.CanScrollDown(transcript) || transcript.GetPositionFromCharIndex(transcript.TextLength - 1).Y >= transcript.ClientSize.Height)
            throw new Exception($"Streaming lost the tail, last y={transcript.GetPositionFromCharIndex(transcript.TextLength - 1).Y}, height={transcript.ClientSize.Height}");
        vm.Chat.Timeline[1].Message.Text += string.Concat(Enumerable.Repeat(" More words", 50));
        form.Render(vm);
        Application.DoEvents();
        if (JumpToLatest.CanScrollDown(transcript)) throw new Exception("Wrapped reply lost the tail");
        int start = transcript.Text.IndexOf("first-run window", StringComparison.Ordinal);
        transcript.Select(start, 16);
        transcript.ScrollToCaret();
        Application.DoEvents();
        int y = transcript.GetPositionFromCharIndex(start).Y;
        if (!JumpToLatest.CanScrollDown(transcript) || y < 0 || y > transcript.ClientSize.Height)
            throw new Exception("Earlier selection is not in view");
        var updates = new DocumentUpdates();
        updates.AssignHandle(transcript.Handle);
        for (int i = 0; i < 12; i++)
        {
            var next = vm.Clone();
            next.Chat.Timeline[1].Message.Text += $" More {i}";
            next.Chat.ContentRevision++;
            form.Render(next);
            Application.DoEvents();
            if (transcript.SelectedText != "first-run window" || transcript.GetPositionFromCharIndex(start).Y != y ||
                !transcript.Text.EndsWith($"More {i}") || resets != 0 || !transcript.Visible ||
                editor.Text != draft || editor.SelectionStart != 1 || editor.SelectionLength != 4)
                throw new Exception($"Streaming disturbed the reader or draft at {i}, resets={resets}, y={y}/{transcript.GetPositionFromCharIndex(start).Y}");
            vm = next;
        }
        if (updates.Replacements != 0 || updates.Holds < 12 || updates.Holds != updates.Resumes)
            throw new Exception($"Unstable streaming updates: replacements={updates.Replacements}, redraw={updates.Holds}/{updates.Resumes}");
        vm.Chat.Timeline[1].Message.Text += "\n\n**Updated** [details](guide.md)";
        form.Render(vm);
        Application.DoEvents();
        updates.ReleaseHandle();
        if (updates.Replacements == 0 || updates.Holds != updates.Resumes ||
            !transcript.Text.EndsWith("Updated details") || transcript.SelectedText != "first-run window" ||
            transcript.GetPositionFromCharIndex(start).Y != y || resets != 0)
            throw new Exception("Formatted update lost the selection, viewport or redraw state");
        vm.Chat.Sending = true;
        form.Render(vm);
        if (send.Enabled || !send.Visible || editor.Text != draft || resets != 0)
            throw new Exception("Sending changed the editor or left Send enabled");
        title.TextChanged -= Reset;
        editor.SizeChanged -= Reset;
        send.VisibleChanged -= Reset;
        transcript.VisibleChanged -= Reset;
        transcript.TextChanged -= Rewrite;
        Console.WriteLine("Passed unchanged frame, live tail and twelve growing replies with a selection and draft.");
    }

    static void LongConversation()
    {
        using var form = new Form { ClientSize = new(640, 380), ShowInTaskbar = false,
            StartPosition = FormStartPosition.Manual, Location = new(-20000, -20000) };
        using var reader = new HistoryTranscript { Dock = DockStyle.Fill };
        form.Controls.Add(reader);
        form.Show();
        var lines = Enumerable.Range(0, 4200).Select(i => $"Row {i} with repeated text").ToList();
        var blocks = lines.Select((_, i) => new TranscriptBlock(i.ToString(), i, 0)).ToList();
        int clock = lines.Count;
        lines.Add("Working · 1:00");
        void Show(int tick)
        {
            lines[clock] = $"Working · 1:{tick:00}";
            reader.Display(("fixture", "long"), [.. lines], [], [.. blocks], true,
                projectedStyles: [new(clock, 0, lines[clock].Length, TextStyle.WorkHeading)]);
            Application.DoEvents();
        }
        Show(0);
        int selected = reader.Text.IndexOf("Row 3800", StringComparison.Ordinal);
        reader.Select(selected, 8);
        reader.ScrollToCaret();
        Application.DoEvents();
        int y = reader.GetPositionFromCharIndex(selected).Y;
        var writes = new DocumentUpdates();
        writes.AssignHandle(reader.Handle);
        for (int tick = 1; tick <= 16; tick++)
        {
            if (tick == 13 && writes.Replacements != 0) throw new Exception("Clock rewrote the entire document");
            if (tick >= 13) lines.Add("New paragraph " + tick);
            Show(tick);
            int actual = reader.GetPositionFromCharIndex(selected).Y;
            if (actual != y || reader.SelectedText != "Row 3800" || !reader.Text.Contains(lines[clock]))
                throw new Exception($"Long history jumped at tick {tick}: y={y}/{actual}");
        }
        writes.ReleaseHandle();
        TranscriptViewport.End(reader);
        Show(17);
        if (JumpToLatest.CanScrollDown(reader)) throw new Exception("Clock lost live tail");
        Console.WriteLine("Passed long history, ticking progress and growing tail.");
    }

    internal sealed class DocumentUpdates : NativeWindow
    {
        public int Replacements, Holds, Resumes;
        protected override void WndProc(ref Message message)
        {
            // EM_STREAMIN without SFF_SELECTION replaces the complete document.
            if (message.Msg == 0x449 && (message.WParam & 0x8000) == 0) Replacements++;
            if (message.Msg == 0x0B)
            {
                if (message.WParam == 0) Holds++;
                else Resumes++;
            }
            base.WndProc(ref message);
        }
    }
}
