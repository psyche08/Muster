using Muster.App;
using Muster.Windows;
using Presentation = Muster.App.WorkDisplay.Types.Presentation;

internal static class TranscriptStepsTests
{
    static List<string> Lines(this TranscriptSteps steps)
    {
        var lines = new List<string>();
        steps.AppendTo(lines, []);
        return lines;
    }

    public static void Run()
    {
        static void Check(bool yes, string name)
        {
            if (!yes) throw new InvalidOperationException(name);
        }
        var view = new ChatView { DeviceId = "one", Session = new() { Id = "sample" }, Loading = true };
        var steps = new TranscriptSteps();
        steps.Display(view);
        Check(steps.Lines().Single() == "Loading conversation…", "loading a conversation");
        view.Loading = false;
        Check(steps.Lines().Single() == "No messages yet", "observed empty");
        view.Session.TranscriptNotice = "History is unavailable on this source.";
        Check(steps.Lines().Single() == view.Session.TranscriptNotice, "transcript notice");
        view.LoadError = "Cannot read history";
        Check(!steps.Lines().Any(), "history error must not have empty placeholder");
        view.MessageCount = 8;
        view.Timeline.Add(new ChatBlock { Id = "prompt", Kind = "message", Message = new() { Role = "user", Text = "Review A & B" } });
        var first = new ChatBlock { Id = "first", Kind = "working", Title = "Worked", Details = "unloaded" };
        view.Timeline.Add(first);
        var sent = new List<Intent>();
        int updates = 0;
        ContextMenuStrip Menu() => steps.Menu(sent.Add, () => updates++);
        static ToolStripMenuItem Group(ContextMenuStrip menu, int i = 0) => (ToolStripMenuItem)menu.Items[i];
        using (var menu = Menu())
        {
            Check(Group(menu).Text!.Contains("Review A && B"), "prompt context");
            Group(menu).DropDownItems[0].PerformClick();
        }
        Check(updates == 1 && sent.Single().AgentLoadWork.Block == "first", "expand with exact Rust block identity");
        first.Details = "loading";
        using (var menu = Menu())
            Check(Group(menu).DropDownItems.Count == 1 && steps.Lines().Contains("Loading steps…"), "pending turn");
        first.Details = "failed";
        first.DetailsError = "Source unavailable";
        using (var menu = Menu())
        {
            Check(steps.Lines().Contains("Source unavailable"), "host error");
            Group(menu).DropDownItems[1].PerformClick();
        }
        Check(sent.Count == 2 && sent[1].AgentLoadWork.Block == "first", "retry exact turn");
        first.Details = "";
        var activity = new ChatBlock { Id = "activity", Kind = "activity", Title = "Tools", DefaultExpanded = true,
            ActivityRows = { new ChatActivityRow { Id = "tool", Title = "Read sample", Detail = "sample.txt",
                Status = "completed", Output = "first result", ToolName = "Read" } } };
        first.Children.Add(activity);
        var second = first.Clone();
        second.Id = "second";
        second.DefaultExpanded = true;
        second.Children[0].ActivityRows[0].Output = "second result";
        view.Timeline.Add(second);
        using (var menu = Menu()) Group(menu).DropDownItems[2].PerformClick();
        string rendered = string.Join("\n", steps.Lines());
        Check(rendered.Contains("Read sample · Completed") && rendered.Contains("sample.txt") &&
              rendered.Contains("first result") && !rendered.Contains("second result"), "native detail disclosure by turn");
        steps.Display(view.Clone());
        Check(steps.Lines().Any(line => line.Contains("first result")), "disclosure survives refresh");
        using var stale = Menu();
        var next = view.Clone();
        next.DeviceId = "another";
        steps.Display(next);
        steps.Display(view);
        int prior = updates;
        Group(stale).DropDownItems[0].PerformClick();
        Group(stale).DropDownItems[2].PerformClick();
        Check(sent.Count == 2 && prior == updates && !steps.Lines().Any(line => line.Contains("first result")),
              "stale action after navigating away and back");
        using (var menu = Menu()) Group(menu, 1).DropDownItems[0].PerformClick();
        Check(!steps.Lines().Any(line => line.Contains("Read sample")), "collapse Rust-default-expanded steps");
        ReasoningDisclosure();
        TurnSummaries();
        WorkingProgress();
        CopyCodeBlocks();
        FileDiffs();
        BlockKinds();
        WorkPreview();
        NestedGroups();
        LoadSteps();
        ClickedLines();
        Presentations();
        DirectSteps();
        FoldedMessages();
        MergedGroups();
        TranslatedMessages();
        TranslatedTables();
        TranslationRequests();
        ReplyActions();
        ImageActions();
        Console.WriteLine("Passed native work disclosure, lazy loading, retry, context isolation and transcript notices.");
    }

    // Every block kind the core emits: muster-app-core render/block_kinds.rs
    // (CHAT_BLOCK_KINDS and WORKING_CHILD_KINDS, ADR 0009).
    static readonly string[] Kinds = ["message", "working", "activity", "reasoning", "diff", "notice", "summary",
        "compact_context", "provider_card", "admitted_send"];
    static readonly string[] ChildKinds = ["message", "reasoning", "activity", "notice"];

    static void BlockKinds()
    {
        static void Check(bool yes, string name)
        {
            if (!yes) throw new InvalidOperationException(name);
        }
        string compacted = string.Join("\n", Enumerable.Repeat("Synthetic compacted context.", 600));
        // Synthetic blocks shaped as the core emits each kind.
        ChatBlock Block(string kind, string id) => kind switch
        {
            "message" => new() { Id = id, Kind = kind, Message = new() { Id = id, Role = "assistant", Text = $"Synthetic {id}" } },
            "working" => new() { Id = id, Kind = kind, Title = "Worked", DefaultExpanded = true },
            "activity" => new() { Id = id, Kind = kind, Title = "1 tool call", DefaultExpanded = true,
                ActivityRows = { new ChatActivityRow { Id = $"{id}-row", Title = "Read sample", Status = "completed" } } },
            "reasoning" => new() { Id = id, Kind = kind, Title = "Reasoning",
                Message = new() { Id = id, Role = "assistant", Text = "Synthetic reasoning" } },
            "diff" => new() { Id = id, Kind = kind, Title = "File changes", Message = new() { Id = id, Role = "tool", Text = "raw patch" },
                Diffs = { new ChatDiffFile { Id = $"{id}:0", Path = "sample.txt", Added = 1 } } },
            "notice" when id.StartsWith("child") => new() { Id = id, Kind = kind, Title = "1 earlier step not shown" },
            "notice" => new() { Id = id, Kind = kind, Title = "Turn: failed", Message = new() { Id = id, Role = "system", Text = "Turn: failed" } },
            "summary" => new() { Id = id, Kind = kind, Message = new() { Id = id, Role = "system" } },
            "compact_context" => new() { Id = id, Kind = kind, Message = new() { Id = id, Role = "user", Text = compacted } },
            "provider_card" => new() { Id = id, Kind = kind, Title = "Plan", Message = new() { Id = id, Role = "assistant", Text = "Synthetic plan" } },
            "admitted_send" => new() { Id = id, Kind = kind, Title = "Sending", Message = new() { Id = id, Role = "user", Text = "Synthetic prompt" } },
            _ => throw new InvalidOperationException($"No synthetic block for {kind}"),
        };
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "kinds" }, MessageCount = 12 };
        foreach (var kind in Kinds) view.Timeline.Add(Block(kind, kind));
        foreach (var kind in ChildKinds) view.Timeline[1].Children.Add(Block(kind, $"child-{kind}"));
        var steps = new TranscriptSteps();
        steps.Display(view);
        string[] expected = ["Assistant", "Synthetic message",
            "Worked  ▾", "Assistant", "Synthetic child-message", "Reasoning  ▸", "1 tool call  ▾", "Read sample · Completed", "1 earlier step not shown",
            "1 tool call  ▾", "Read sample · Completed",
            "Reasoning  ▸",
            "File changes", "sample.txt    +1 −0",
            "Turn: failed",
            "End time unavailable", "Token usage unavailable", "Cost unavailable",
            "Context compacted  ▸",
            "Plan", "Assistant", "Synthetic plan",
            "Sending", "You", "Synthetic prompt"];
        var lines = steps.Lines();
        Check(lines.SequenceEqual(expected), "Every kind drawn on purpose: " + string.Join("|", lines));
        using (var menu = steps.Menu(_ => throw new InvalidOperationException("Unexpected request"), () => {}))
            menu.Items.Cast<ToolStripItem>().Single(item => item.Text!.Contains("Show compacted context")).PerformClick();
        steps.Display(view.Clone());
        lines = steps.Lines();
        int label = lines.IndexOf("Context compacted  ▾");
        Check(lines[label + 1] == compacted && !lines.Contains("system"), "Opened compacted context shows its text without a speaker");
        using (var menu = steps.Menu(_ => throw new InvalidOperationException("Unexpected request"), () => {}))
            Check(menu.Items.Cast<ToolStripItem>().Any(item => item.Text!.Contains("Hide compacted context")), "Compacted context folds again");
        Console.WriteLine("Passed every core block kind, a folded compacted context and a notice without a repeated body.");
    }

    static void ReasoningDisclosure()
    {
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "session" }, MessageCount = 2 };
        var root = new ChatBlock { Id = "one", Kind = "reasoning", Title = "Reasoning",
            Message = new() { Id = "m1", Role = "assistant", Text = "First body" } };
        var child = root.Clone();
        child.Id = "two";
        child.Message.Id = "m2";
        child.Message.Text = "Second body";
        view.Timeline.Add(root);
        view.Timeline.Add(new ChatBlock { Id = "work", Kind = "working", Title = "Working",
            DefaultExpanded = true, Children = { child } });
        var steps = new TranscriptSteps();
        steps.Display(view);
        bool Shown(string body) => steps.Lines().Contains(body);
        if (Shown("First body") || Shown("Second body")) throw new InvalidOperationException("Initial reasoning disclosure");
        using var menu = steps.Menu(_ => throw new InvalidOperationException("Unexpected request"), () => {});
        menu.Items[2].PerformClick();
        steps.Display(view.Clone());
        if (Shown("First body") || !Shown("Second body")) throw new InvalidOperationException("Refreshed nested reasoning");
        menu.Items[0].PerformClick();
        if (!Shown("First body")) throw new InvalidOperationException("Top-level reasoning action");
        view.Session.Id = "another";
        steps.Display(view);
        menu.Items[0].PerformClick();
        if (Shown("First body") || Shown("Second body")) throw new InvalidOperationException("Session-scoped reasoning");
        Console.WriteLine("Passed collapsed top-level and nested reasoning, menu expansion, refresh and session switch.");
    }

    // Rust's token label and a running turn's clock beside its Working title (ADR 0010).
    static void WorkingProgress()
    {
        static void Check(bool yes, string name)
        {
            if (!yes) throw new InvalidOperationException(name);
        }
        Check(string.Join(",", new long[] { -3, 0, 45, 72, 3599, 3600, 7510, 36000 }.Select(TranscriptSteps.Elapsed))
            == "0:00,0:00,0:45,1:12,59:59,1:00:00,2:05:10,10:00:00", "elapsed time");
        var work = new ChatBlock { Id = "work", Kind = "working", Title = "Working" };
        const long now = 1700000072;
        Check(TranscriptSteps.WorkingTitle(work, now) == "Working", "no progress");
        work.Progress = new() { StartedUnix = 1700000000 };
        Check(TranscriptSteps.WorkingTitle(work, now) == "Working · 1:12", "clock only");
        work.Progress.TokensLabel = "3.4k tokens";
        Check(TranscriptSteps.WorkingTitle(work, now) == "Working · 3.4k tokens · 1:12", "clock and tokens");
        work.Progress.StartedUnix = 0;
        Check(TranscriptSteps.WorkingTitle(work, now) == "Working · 3.4k tokens", "tokens only");
        // The shown transcript carries the clock, and a tick re-renders only when it moved on.
        work.Progress.StartedUnix = (ulong)DateTimeOffset.UtcNow.ToUnixTimeSeconds() - 72;
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "session" }, MessageCount = 1, Timeline = { work } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        Check(steps.Lines().Single().StartsWith("Working · 3.4k tokens · 1:1"), "rendered clock");
        Check(!steps.ClockTicked() || DateTimeOffset.UtcNow.ToUnixTimeSeconds() > (long)work.Progress.StartedUnix + 72,
            "a tick in the rendered second changes nothing");
        Thread.Sleep(1100);
        Check(steps.ClockTicked(), "the next second ticks");
        Check(!steps.ClockTicked(), "one render per second");
        Console.WriteLine("Passed the running turn's clock and token label.");
    }

    static void TurnSummaries()
    {
        var message = new Muster.V1.AgentMessage { TsUnix = 1800000000, Usage = new() {
            Model = "example-model", TokensKnown = true, InputTokens = 2345, OutputTokens = 18,
            CacheHitKnown = true, CacheHitPercent = 56.78, CostKnown = true, CostSource = "estimated",
            CostUsd = 0.00123, PricingDate = "2026-01-01" } };
        var view = new ChatView { MessageCount = 2 };
        view.Timeline.Add(new ChatBlock { Kind = "summary", Message = message });
        view.Timeline.Add(new ChatBlock { Kind = "message", Message = new() { Role = "user", Text = "Next prompt" } });
        var steps = new TranscriptSteps();
        steps.Display(view);
        void Expect(string ended, string usage, string cost)
        {
            if (!steps.Lines().SequenceEqual(new[] { ended, usage, cost, "You", "Next prompt" }))
                throw new InvalidOperationException("Unexpected turn footer or transcript order");
        }
        Expect($"Ended {WorktreeNavigation.Time(message.TsUnix)} · example-model",
            $"Turn input {2345:N0} · Output 18 · Cache hit {56.78:F1}%",
            $"Estimated API-equivalent cost USD {0.00123:F5} · Pricing snapshot 2026-01-01");
        message.TsUnix = 0;
        message.Usage = new() { CostKnown = true, CostSource = "recorded", TokensKnown = true };
        Expect("End time unavailable", "Turn input 0 · Output 0 · Cache hit unavailable",
            $"Recorded API-equivalent cost USD {0:F5}");
        message.Usage = new() { RequestCount = 2, OutputTokens = 13, CostUsd = 12 };
        Expect("End time unavailable", "Partial turn input 0 · Output 13 · Cache hit unavailable", "Cost unavailable");
        message.Usage = null;
        message.TsUnix = ulong.MaxValue;
        Expect("End time unavailable", "Token usage unavailable", "Cost unavailable");
        // Changes come first, and Rust can ask for them alone.
        void Shows(params string[] expected)
        {
            var lines = steps.Lines();
            if (!lines.SequenceEqual([.. expected, "You", "Next prompt"]))
                throw new InvalidOperationException("Recorded changes in the summary: " + string.Join("|", lines));
        }
        message.Usage = new() { Changes = { new Muster.V1.TurnFileChange { Path = "sample.txt" } } };
        Shows("1 changed files", "End time unavailable", "Token usage unavailable", "Cost unavailable");
        view.Timeline[0].ChangesOnly = true;
        Shows("1 changed files");
        message.Usage.ChangesIncomplete = true;
        Shows("1 changed files", "Some recorded changes are unavailable");
        message.Usage.Changes.Clear();
        Shows("Some recorded changes are unavailable");
        Console.WriteLine("Passed completed turn usage, cost, availability, changes and ordering checks.");
    }

    static void Check(bool yes, string name)
    {
        if (!yes) throw new InvalidOperationException(name);
    }

    sealed record Drawn(List<string> Lines, List<TranscriptStyle> Styles, List<TranscriptToggle> Toggles, List<TranscriptLink> Links,
        List<TranscriptPicture> Pictures)
    {
        public TextStyle Style(string line) => Styles.Where(s => s.Line == Lines.IndexOf(line)).Select(s => s.Style).SingleOrDefault();
        public TranscriptToggle Toggle(string line) => Toggles.Single(t => t.Line == Lines.IndexOf(line));

        // What every character of `text` is drawn with. Without a text: the spans that hold for the whole line.
        public TextStyle Of(int line, string text = "")
        {
            int start = Lines[line].IndexOf(text, StringComparison.Ordinal);
            var spans = Styles.Where(s => s.Line == line).ToArray();
            if (text.Length == 0) return spans.Where(s => s.Length == 0).Aggregate(TextStyle.Normal, (all, s) => all | s.Style);
            var found = Enumerable.Range(start, text.Length).Select(i => spans.SingleOrDefault(s => s.Start <= i && i < s.Start + s.Length)?.Style
                ?? TextStyle.Normal).Distinct().ToArray();
            Check(start >= 0 && found.Length == 1, $"'{text}' in '{Lines[line]}' has one style: {string.Join("; ", found)}");
            return found[0];
        }
    }

    static Drawn Draw(this TranscriptSteps steps)
    {
        var drawn = new Drawn([], [], [], [], []);
        steps.AppendTo(drawn.Lines, drawn.Pictures, links: drawn.Links, styles: drawn.Styles, toggles: drawn.Toggles);
        // The reader cuts a line at its spans, in their order: they neither overlap nor leave the line.
        foreach (var line in drawn.Styles.GroupBy(s => s.Line))
        {
            int end = 0;
            foreach (var span in line)
            {
                Check(span.Start >= end && span.Length >= 0, $"overlapping spans in '{drawn.Lines[line.Key]}': {string.Join("; ", line)}");
                end = span.Start + span.Length;
            }
            Check(end <= drawn.Lines[line.Key].ReplaceLineEndings("\n").Length, $"a span beyond '{drawn.Lines[line.Key]}'");
        }
        return drawn;
    }

    // Rust chooses the rows under a closed group; the shell shows each with its state (ADR 0010).
    static void WorkPreview()
    {
        var work = new ChatBlock { Id = "work", Kind = "working", Title = "Steps · 5", StepPreview = {
            new ChatActivityRow { Id = "a", Title = "Edit sample", Status = "failed" },
            new ChatActivityRow { Id = "b", Title = "Run checks", Status = "completed" },
            new ChatActivityRow { Id = "c", Title = "Read notes", Status = "unknown" },
            new ChatActivityRow { Id = "d", Title = "Looking at the sample · 查看示例" },
            new ChatActivityRow { Id = "e", Title = "Search sample", Status = "running" } },
            Children = { new ChatBlock { Id = "reply", Kind = "message", Message = new() { Role = "assistant", Text = "All steps" } } } };
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "preview" }, MessageCount = 1, Timeline = { work } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        var drawn = steps.Draw();
        Check(drawn.Lines.SequenceEqual(["Steps · 5  ▸", "Edit sample · Failed", "Run checks · Completed", "Read notes",
            "Looking at the sample · 查看示例", "Search sample · Working"]), "Preview rows: " + string.Join("|", drawn.Lines));
        Check(drawn.Style("Edit sample · Failed") == (TextStyle.WorkDetail | TextStyle.Attention) &&
            drawn.Style("Run checks · Completed") == TextStyle.WorkDetail && drawn.Style("Steps · 5  ▸") == TextStyle.WorkHeading, "preview styles");
        Check(drawn.Toggles.Count == 6 && drawn.Toggles.All(t => t.Key == drawn.Toggles[0].Key && !t.Open), "every preview line opens its group");
        steps.Toggle(drawn.Toggle("Run checks · Completed"), _ => throw new InvalidOperationException("Unexpected request"), () => {});
        Check(steps.Lines().SequenceEqual(["Steps · 5  ▾", "Assistant", "All steps"]), "an open group shows its steps, not the preview");
        // A live marker without steps has nothing to open.
        view.Timeline[0] = new ChatBlock { Id = "marker", Kind = "working", Title = "Working" };
        steps.Display(view);
        Check(steps.Lines().SequenceEqual(["Working"]) && steps.Draw().Toggles.Count == 0, "bare marker");
        // The state of a pending send is styled by Rust's tone, never by its words.
        var send = new ChatBlock { Id = "send", Kind = "admitted_send", Title = "Sending", Message = new() { Role = "user", Text = "Synthetic prompt" } };
        view.Timeline[0] = send;
        const TextStyle Sent = TextStyle.Notice | TextStyle.Trailing;
        foreach (var (tone, style) in new[] { ("", Sent), ("attention", Sent | TextStyle.Attention), ("failed", Sent | TextStyle.Attention) })
        {
            send.Tone = tone;
            drawn = steps.Draw();
            Check(drawn.Lines.SequenceEqual(["Sending", "You", "Synthetic prompt"]) && drawn.Style("Sending") == style, "tone " + tone);
        }
        Console.WriteLine("Passed step previews, their states, bare markers and pending-send tones.");
    }

    static ChatBlock Commands(string id, bool open) => new() { Id = id, Kind = "activity", Title = "2 commands", DefaultExpanded = open, ActivityRows = {
        new ChatActivityRow { Id = id + "-1", Title = "Run checks", Status = "completed", ToolName = "Shell", Detail = "check --all", Output = "ok" },
        new ChatActivityRow { Id = id + "-2", Title = "List files", Status = "interrupted" } } };

    // A nested group follows its own default, and a choice belongs to one phase of one turn.
    static void NestedGroups()
    {
        ChatBlock Work(string id) => new() { Id = id, Kind = "working", Title = "Worked", Completed = true, DefaultExpanded = true,
            Children = { Commands("tools", false) } };
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "nested" }, MessageCount = 2, Timeline = { Work("one"), Work("two") } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        int redraws = 0;
        ContextMenuStrip Menu() => steps.Menu(_ => throw new InvalidOperationException("Unexpected request"), () => redraws++);
        static ToolStripItemCollection Items(ContextMenuStrip menu, int group) => ((ToolStripMenuItem)menu.Items[group]).DropDownItems;
        Check(steps.Lines().SequenceEqual(["Worked  ▾", "2 commands  ▸", "Worked  ▾", "2 commands  ▸"]), "folded commands: " + string.Join("|", steps.Lines()));
        using (var menu = Menu())
        {
            Check(Items(menu, 1).Count == 2 && !((ToolStripMenuItem)Items(menu, 1)[1]).Checked, "a folded activity hides its tools in the menu");
            Items(menu, 1)[1].PerformClick();
            Items(menu, 1)[1].PerformClick();
        }
        steps.Display(view.Clone());
        Check(redraws == 1 && steps.Lines().SequenceEqual(["Worked  ▾", "2 commands  ▸", "Worked  ▾", "2 commands  ▾",
            "Run checks · Completed  ▸", "List files · Interrupted"]), "one activity of the second turn: " + string.Join("|", steps.Lines()));
        Check(steps.Draw().Style("List files · Interrupted").HasFlag(TextStyle.Attention), "an interrupted tool");
        using (var menu = Menu())
        {
            Check(Items(menu, 1).Count == 3 && ((ToolStripMenuItem)Items(menu, 1)[1]).Checked, "only tools with something to show are listed");
            Items(menu, 1)[2].PerformClick();
        }
        Check(steps.Lines().SkipWhile(l => !l.StartsWith("Run checks")).SequenceEqual(["Run checks · Completed  ▾", "Shell", "check --all",
            "Output\r\nok", "List files · Interrupted"]), "tool detail");
        view.Timeline[1].Children[0].DefaultExpanded = true;
        view.Session.Id = "another";
        steps.Display(view);
        Check(steps.Lines().Count == 6, "a default-open activity shows its rows at once");

        // The same group is Working first and Worked later; opening it while it runs is not kept.
        var running = new ChatView { DeviceId = "host", Session = new() { Id = "phases" }, MessageCount = 1, Timeline = { Work("turn") } };
        running.Timeline[0].Completed = running.Timeline[0].DefaultExpanded = false;
        steps.Display(running);
        using (var menu = Menu()) Items(menu, 0)[0].PerformClick();
        steps.Display(running.Clone());
        Check(steps.Lines().Count == 2, "opened while running");
        using (var stale = Menu())
        {
            running.Timeline[0].Completed = true;
            steps.Display(running);
            Check(steps.Lines().SequenceEqual(["Worked  ▸"]), "a finished turn follows its own default");
            Items(stale, 0)[0].PerformClick();
        }
        Check(steps.Lines().SequenceEqual(["Worked  ▸"]), "a menu opened before the turn ended");
        Console.WriteLine("Passed nested activity defaults, choices per turn and phase, and tool rows.");
    }

    static void LoadSteps()
    {
        ChatBlock Turn(string id, string details, bool open = true) => new() { Id = id, Kind = "working", Title = "Worked", Completed = true,
            DefaultExpanded = open, Details = details, DetailsError = details == "failed" ? "Source unavailable" : "" };
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "load" }, MessageCount = 5, Timeline = { Turn("open", "unloaded"),
            Turn("below", "unloaded"), Turn("closed", "unloaded", false), Turn("failed", "failed"), Turn("loading", "loading"), Turn("loaded", "") } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        Check(steps.Lines().SequenceEqual(["Worked  ▾", "Loading steps…", "Worked  ▾", "Loading steps…", "Worked  ▸", "Worked  ▾",
            "Source unavailable", "Worked  ▾", "Loading steps…", "Worked"]), "waiting steps: " + string.Join("|", steps.Lines()));
        string[] all = view.Timeline.Select(b => b.Id).ToArray();
        Check(steps.StepsToLoad(["open", "closed", "failed", "loading", "loaded"]).SequenceEqual(["open"]), "only an open, unloaded group in view");
        Check(steps.StepsToLoad(["open"]).Count == 0, "one request a group");
        steps.Display(view.Clone());
        Check(steps.StepsToLoad(all).SequenceEqual(["below"]), "a group that came into view");
        view.Timeline[0].Details = "loading";
        steps.Display(view);
        view.Timeline[0].Details = "";
        steps.Display(view);
        view.Timeline[0].Details = "unloaded";
        steps.Display(view);
        Check(steps.StepsToLoad(all).SequenceEqual(["open"]), "steps Rust dropped again");
        // Opening asks at once, so the timer does not ask again.
        var sent = new List<Intent>();
        steps.Toggle(steps.Draw().Toggles.Single(t => t.Key.Id == "closed"), sent.Add, () => {});
        Check(sent.Single().AgentLoadWork.Block == "closed" && steps.StepsToLoad(all).Count == 0, "opened by the reader");
        var other = view.Clone();
        other.Session.Id = "another";
        steps.Display(other);
        Check(steps.StepsToLoad(all).SequenceEqual(["open", "below"]), "requests are kept per conversation");
        steps.Display(null);
        Check(steps.StepsToLoad(all).Count == 0, "no conversation");
        Console.WriteLine("Passed loading the steps of open groups in view.");
    }

    static void ClickedLines()
    {
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "clicks" }, MessageCount = 2, Timeline = {
            new ChatBlock { Id = "thought", Kind = "reasoning", Title = "Reasoning", Message = new() { Role = "assistant", Text = "Synthetic reasoning" } },
            new ChatBlock { Id = "work", Kind = "working", Title = "Worked", DefaultExpanded = true, Children = { Commands("tools", true) } } } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        int redraws = 0;
        void Click(TranscriptToggle toggle) => steps.Toggle(toggle, _ => throw new InvalidOperationException("Unexpected request"), () => redraws++);
        var first = steps.Draw();
        Check(first.Toggles.Select(t => first.Lines[t.Line]).SequenceEqual(["Reasoning  ▸", "Worked  ▾", "2 commands  ▾", "Run checks · Completed  ▸"]),
            "lines that open or close something");
        Click(first.Toggle("Reasoning  ▸"));
        Check(redraws == 1 && steps.Lines().Contains("Synthetic reasoning"), "open reasoning");
        Click(first.Toggle("Reasoning  ▸"));
        Check(redraws == 1, "a click on a line drawn before the last change");
        Click(steps.Draw().Toggle("Run checks · Completed  ▸"));
        Check(redraws == 2 && steps.Lines().Contains("check --all"), "open a tool row");
        Click(steps.Draw().Toggle("Worked  ▾"));
        Check(redraws == 3 && !steps.Lines().Any(l => l.StartsWith("2 commands")), "close the group");
        Click(first.Toggle("2 commands  ▾"));
        Check(redraws == 3, "a line inside a closed group");
        var last = steps.Draw();
        view = view.Clone();
        view.DeviceId = "another";
        steps.Display(view);
        Check(!steps.Draw().Toggles.SequenceEqual(last.Toggles), "lines of another conversation");
        Click(last.Toggle("Worked  ▸"));
        Check(redraws == 3 && steps.Lines().Contains("2 commands  ▾"), "a click from another conversation");
        Console.WriteLine("Passed opening and closing by line, stale lines and session isolation.");
    }

    // Rust pairs the paragraphs. The prompt's Chinese is the reader's own text and comes first (ADR 0010).
    static void TranslatedMessages()
    {
        static MessagePart Text(string text, string chinese = "") => new() { Kind = "markdown", Text = text, Chinese = chinese };
        var reply = new ChatBlock { Id = "reply", Kind = "message", Message = new() { Id = "m2", Role = "assistant", Text = "Whole source" }, Parts = {
            Text("See the **first** [guide](docs/a.md).\n\n", "请看第一份[指南](docs/skip.md)，或 https://example.com。\n第二行 **加粗**，`git` 不变。"),
            new MessagePart { Kind = "code", Language = "sh", Text = "echo one\n" },
            Text("- Second point\n", "- 第二点"), Text("Not translated yet.") } };
        var prompt = new ChatBlock { Id = "prompt", Kind = "message", Message = new() { Id = "m1", Role = "user", Text = "First line.\n\nSecond line." },
            Parts = { Text("First line.\n\n", "第一行。"), Text("Second line.", "第二**行**。"), Text("git status") } };
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "chinese" }, MessageCount = 2, Timeline = { prompt, reply } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        var drawn = steps.Draw();
        Check(drawn.Lines.SequenceEqual(["You", "第一行。", "First line.", "第二行。", "Second line.", "git status",
            "Assistant", "See the first guide.", "请看第一份指南，或 https://example.com。\n第二行 加粗，git 不变。",
            "Code · sh", "echo one", "• Second point", "• 第二点", "Not translated yet."]), "paired paragraphs: " + string.Join("|", drawn.Lines));
        Check(drawn.Links.Single().Destination == "docs/a.md", "a link inside the Chinese");
        Check(drawn.Of(1, "第一行。") == TextStyle.Prompt && drawn.Of(1) == TextStyle.Normal && drawn.Of(2, "First line.") == TextStyle.Prompt &&
            drawn.Of(3) == TextStyle.Paragraph && drawn.Of(3, "第二") == TextStyle.Prompt && drawn.Of(3, "行") == (TextStyle.Prompt | TextStyle.Bold) &&
            drawn.Of(5, "git status") == (TextStyle.Prompt | TextStyle.Paragraph), "one prompt with its paragraphs");
        const TextStyle Chinese = TextStyle.Translation;
        Check(drawn.Of(7, "first") == TextStyle.Bold && drawn.Of(7) == TextStyle.Normal && drawn.Of(8, "请看第一份") == Chinese && drawn.Of(8, "指南") == Chinese &&
            drawn.Of(8, "加粗") == (Chinese | TextStyle.Bold) && drawn.Of(8, "git") == (Chinese | TextStyle.Code) && drawn.Of(9, "Code") == TextStyle.Paragraph &&
            drawn.Of(10, "echo one") == TextStyle.Code && drawn.Of(11) == TextStyle.Paragraph && drawn.Of(11, "Second") == TextStyle.Normal &&
            drawn.Of(12, "• 第二点") == Chinese && drawn.Of(13) == TextStyle.Paragraph, "a reply's paragraphs and their Chinese");
        var copied = new List<string>();
        Check(steps.CopyCode(copied.Add) == null && copied.Single() == "echo one\n", "code between translated paragraphs");
        reply.TranslationError = "Synthetic gateway failure";
        drawn = steps.Draw();
        Check(drawn.Lines[^1] == reply.TranslationError && drawn.Style(reply.TranslationError) == (TextStyle.Notice | TextStyle.Attention), "translation error");
        // While the Chinese is on its way, or once it failed, the paragraphs stand apart as they will with it.
        foreach (var part in prompt.Parts.Concat(reply.Parts)) part.Chinese = "";
        reply.TranslationError = "";
        reply.TranslationPending = true;
        drawn = steps.Draw();
        Check(drawn.Lines.SequenceEqual(["You", "First line.\n\nSecond line.", "Assistant", "See the first guide.", "Code · sh", "echo one",
            "• Second point", "Not translated yet."]) && drawn.Of(3) == TextStyle.Normal && drawn.Of(4, "Code") == TextStyle.Paragraph &&
            drawn.Of(6) == TextStyle.Paragraph && drawn.Of(7) == TextStyle.Paragraph && !drawn.Styles.Any(s => s.Style.HasFlag(TextStyle.Translation)),
            "untranslated parts: " + string.Join("|", drawn.Lines));
        // The same holds for a reply without code, which has more than one part only because Rust split it.
        reply.Parts.RemoveAt(1);
        drawn = steps.Draw();
        Check(drawn.Lines.Skip(3).SequenceEqual(["See the first guide.", "• Second point", "Not translated yet."]) && drawn.Of(3) == TextStyle.Normal &&
            drawn.Of(4) == TextStyle.Paragraph && drawn.Of(5) == TextStyle.Paragraph && drawn.Links.Single().Destination == "docs/a.md",
            "a pending reply without code: " + string.Join("|", drawn.Lines));
        // One the core did not split is drawn whole.
        reply.Parts.Clear();
        reply.Parts.Add(Text("Whole source"));
        drawn = steps.Draw();
        Check(drawn.Lines[^1] == "Whole source" && drawn.Styles.All(s => s.Style == TextStyle.Prompt), "an untranslated reply");
        Console.WriteLine("Passed paired paragraphs, their styles, links, code and translation errors.");
    }

    static MessagePart Part(string text, string chinese = "", params string[][] table)
    {
        var part = new MessagePart { Kind = "markdown", Text = text, Chinese = chinese };
        part.Comparison.AddRange(table.Select(cells => new MessagePart.Types.ComparisonRow { Cells = { cells } }));
        return part;
    }

    // A translated table comes as cells. They are drawn like the table above them, and nothing in them opens (ADR 0010).
    static void TranslatedTables()
    {
        const string table = "| Name | See |\n| --- | --- |\n| **Fast** | [guide](docs/a.md) |\n";
        string[][] chinese = [["名称", "参见 `git`"], ["**快**", "[指南](docs/skip.md) <https://example.com>"], ["# 1. 不是标题", "- a \\| b"], ["[a]: b", ""]];
        const string source = "Name   │   See\nFast   │   guide";
        const string translated = "名称   │   参见 git\n快   │   指南 https://example.com\n# 1. 不是标题   │   - a | b\n[a]: b   │   ";
        var reply = new ChatBlock { Id = "reply", Kind = "message", Message = new() { Id = "m", Role = "assistant", Text = table },
            Parts = { Part("Two ways:\n\n", "两种方式："), Part(table, "", chinese), Part("The end.", "完。") } };
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "tables" }, MessageCount = 1, Timeline = { reply } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        var drawn = steps.Draw();
        Check(drawn.Lines.SequenceEqual(["Assistant", "Two ways:", "两种方式：", source, translated, "The end.", "完。"]), "a table and its Chinese: " + string.Join("|", drawn.Lines));
        const TextStyle Chinese = TextStyle.Translation, Heading = Chinese | TextStyle.Bold;
        Check(drawn.Of(3) == TextStyle.Paragraph && drawn.Of(3, "Name") == TextStyle.Bold && drawn.Of(4) == TextStyle.Normal && drawn.Of(4, "名称") == Heading &&
            drawn.Of(4, "参见 ") == Heading && drawn.Of(4, "git") == (Heading | TextStyle.Code) && drawn.Of(4, "快") == Heading &&
            drawn.Of(4, "指南 https://example.com") == Chinese && drawn.Of(4, "# 1. 不是标题") == Chinese && drawn.Of(4, "   │   - a | b") == Chinese &&
            drawn.Of(5) == TextStyle.Paragraph, "the heading row and the cells");
        Check(drawn.Links.Single() is { Line: 3, Destination: "docs/a.md" } link && drawn.Lines[3].Substring(link.Start, link.Length) == "guide", "the only link is the source's");
        // A reply that is only a table shows its Chinese as well.
        reply.Parts.RemoveAt(2);
        reply.Parts.RemoveAt(0);
        Check(steps.Draw().Lines.SequenceEqual(["Assistant", source, translated]), "only a table: " + string.Join("|", steps.Lines()));
        // Tags and type names are the cell's text, and a bracket that opens no link stays one.
        reply.Parts[0] = Part(table, "", [["构建<br>测试", "返回 Option<String>"], ["grid[i][j]", "[net][warn] ![x"]]);
        Check(steps.Draw().Lines[^1] == "构建<br>测试   │   返回 Option<String>\ngrid[i][j]   │   [net][warn] ![x", "tags and brackets in cells: " + steps.Lines()[^1]);
        reply.Parts[0] = Part("Values in [0, 1) and [text][1].", "区间 [0, 1) 内的值，参见[文档][1]。");
        Check(steps.Draw().Lines.TakeLast(2).SequenceEqual(["Values in [0, 1) and [text][1].", "区间 [0, 1) 内的值，参见[文档][1]。"]), "brackets in prose: " + string.Join("|", steps.Lines()));
        reply.Parts[0] = Part(table, "", chinese);
        // A prompt never has one.
        reply.Message.Role = "user";
        Check(steps.Draw().Lines.SequenceEqual(["You", table]), "a prompt with a table");
        reply.Message.Role = "assistant";

        // With only the translation the source gives way where there is one, and code always stays.
        reply.Parts.Insert(0, Part("Two **ways** [here](docs/b.md):\n\n", "两种**方式**："));
        reply.Parts.Add(new MessagePart { Kind = "code", Language = "sh", Text = "echo one\n" });
        reply.Parts.Add(Part("Kept, because nothing replaces it."));
        reply.Parts.Add(Part("Last", "最后"));
        reply.Parts[0].TranslationOnly = true;
        drawn = steps.Draw();
        Check(drawn.Lines.SequenceEqual(["Assistant", "两种方式：", translated, "Code · sh", "echo one", "Kept, because nothing replaces it.", "最后"]) &&
            drawn.Links.Count == 0, "only the translation: " + string.Join("|", drawn.Lines));
        Check(drawn.Of(1) == TextStyle.Normal && drawn.Of(1, "方式") == Heading && drawn.Of(2) == TextStyle.Paragraph && drawn.Of(5) == TextStyle.Paragraph &&
            drawn.Of(6) == TextStyle.Paragraph && drawn.Of(6, "最后") == Chinese, "what stands in for the source opens the paragraph");
        var copied = new List<string>();
        Check(steps.CopyCode(copied.Add) == null && copied.Single() == "echo one\n", "code beside a hidden source");
        Console.WriteLine("Passed translated tables, their cells and links, and replies shown only in translation.");
    }

    static void TranslationRequests()
    {
        ChatBlock Block(string id, string kind = "message", Presentation presentation = Presentation.Unspecified) => new() { Id = id, Kind = kind, Title = "Reasoning",
            Presentation = presentation, TranslationPending = true, Message = new() { Id = "m-" + id, Role = "assistant", Text = id } };
        var member = Block("member", "reasoning", Presentation.Direct);
        member.StepGroup = new() { Id = "merge:2:member", Title = "Group A · 2 steps" };
        var work = new ChatBlock { Id = "work", Kind = "working", Title = "Worked", DefaultExpanded = true, Children = { Block("thought", "reasoning"),
            Block("direct", "reasoning", Presentation.Direct), member } };
        var done = Block("done");
        done.TranslationPending = false;
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "requests" }, MessageCount = 6, Timeline = { Block("first"), done, work,
            Block("closed", presentation: Presentation.Collapsed), Block("below") } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        string[] all = ["first", "done", "work", "thought", "direct", "merge:2:member", "member", "closed", "below"];
        string Asked(params string[] inView) => string.Join(",", steps.TranslationsToAsk(inView).Select(i => i.TranslationAction.MessageId));
        var first = steps.TranslationsToAsk(["first", "done"]).Single().TranslationAction;
        Check(first.Equals(new TranslationAction { Action = TranslationAction.Types.Action.Visible, Device = "host", Session = "requests", MessageId = "m-first" }),
            "only a waiting message in view: " + first);
        Check(Asked("first", "done") == "" && Asked("first", "work", "thought", "direct", "member", "closed") == "m-direct",
            "folded reasoning, a closed message and a closed group show no text to translate");
        steps.Display(view.Clone());
        Check(Asked(all[..^1]) == "", "asked once, also after an update");
        foreach (var toggle in steps.Draw().Toggles.Where(t => !t.Open)) steps.Toggle(toggle, _ => throw new InvalidOperationException("Unexpected request"), () => {});
        Check(Asked(all) == "m-thought,m-member,m-closed,m-below", "opened by the reader, or come into view");
        // The flag goes once Rust has a result, and comes back when it dropped it.
        view.Timeline[0].TranslationPending = member.TranslationPending = false;
        steps.Display(view);
        Check(Asked(all) == "", "nothing waits");
        view.Timeline[0].TranslationPending = member.TranslationPending = true;
        steps.Display(view);
        Check(Asked(all) == "m-first,m-member", "waiting again");
        // Rust can drop a request while the message goes on waiting: it is asked for once more when it comes back.
        Check(Asked([.. all.Where(id => id != "first")]) == "" && Asked(all) == "m-first" && Asked(all) == "", "scrolled away and back");
        var other = view.Clone();
        other.Session.Id = "another";
        steps.Display(other);
        Check(steps.TranslationsToAsk(all).Select(i => i.TranslationAction).All(a => a.Session == "another") && Asked(all) == "", "another conversation");
        steps.Display(view);
        Check(Asked("first") == "m-first", "requests are kept per conversation");
        steps.Display(null);
        Check(Asked(all) == "", "no conversation");
        Console.WriteLine("Passed asking for the translation of what is on screen.");
    }

    static readonly Func<Intent, Exception> Unexpected = _ => new InvalidOperationException("Unexpected request");

    static void Press(this TranscriptSteps steps, string line) => steps.Toggle(steps.Draw().Toggle(line), i => throw Unexpected(i), () => {});

    // Reasoning the reader wants to see directly is its text and nothing else (ADR 0010).
    static void Presentations()
    {
        ChatBlock Thought(string id, Presentation presentation, bool open = false) => new() { Id = id, Kind = "reasoning", Title = "Reasoning", Presentation = presentation,
            DefaultExpanded = open, Message = new() { Id = "m-" + id, Role = "assistant", Text = "Text of " + id, PreviewJpegs = { Google.Protobuf.ByteString.CopyFrom(1) } },
            Parts = { Part("Text of " + id), new MessagePart { Kind = "code", Text = "code of " + id } } };
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "presentation" }, MessageCount = 2, Timeline = { Thought("top", Presentation.Direct),
            new ChatBlock { Id = "work", Kind = "working", Title = "Worked", DefaultExpanded = true, Children = { Thought("child", Presentation.Direct) } } } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        var drawn = steps.Draw();
        Check(drawn.Lines.SequenceEqual(["", "Text of top", "Code", "code of top", "Worked  ▾", "", "Text of child", "Code", "code of child"]) &&
            drawn.Toggles.Single().Key.Id == "work" && drawn.Pictures.Select(p => p.Line).SequenceEqual([1, 6]), "direct reasoning: " + string.Join("|", drawn.Lines));
        using (var menu = steps.Menu(i => throw Unexpected(i), () => {}))
            Check(menu.Items.Count == 1 && ((ToolStripMenuItem)menu.Items[0]).DropDownItems.Count == 1, "direct reasoning has nothing to open");
        using (var code = steps.CopyCode(_ => {}))
            Check(code!.Items.Count == 2, "its code is offered");
        using (var images = steps.ImageMenu(_ => {}))
            Check(images!.Items.Count == 2, "its pictures are offered");

        // The other choices and a block without one keep the heading, and start as Rust says.
        foreach (var (choice, open) in new[] { (Presentation.Expanded, true), (Presentation.Collapsed, false), (Presentation.Unspecified, false) })
        {
            view = view.Clone();
            view.Timeline.Clear();
            view.Timeline.Add(Thought("top", choice, open));
            view.Session.Id = "presentation " + choice;
            steps.Display(view);
            Check(steps.Lines()[0] == (open ? "Reasoning  ▾" : "Reasoning  ▸") && steps.Lines().Contains("Text of top") == open && steps.HasCode == open &&
                steps.Draw().Pictures.Count == (open ? 1 : 0) && steps.HasStepsMenu, $"{choice} reasoning: " + string.Join("|", steps.Lines()));
        }
        // In the conversation its heading already names what it is, so the author's line is blank.
        steps.Press("Reasoning  ▸");
        var lines = new List<string>();
        var speakers = new HashSet<int>();
        steps.AppendTo(lines, [], speakers: speakers, compactMessages: true);
        Check(lines.SequenceEqual(["Reasoning  ▾", "", "Text of top", "Code", "code of top"]) && speakers.SetEquals([1]), "opened reasoning: " + string.Join("|", lines));
        Console.WriteLine("Passed reasoning shown directly, open and closed.");
    }

    // A direct step shows all it has. In a merged group its rows open one by one.
    static void DirectSteps()
    {
        var tools = Commands("tools", false);
        tools.Presentation = Presentation.Direct;
        tools.ActivityRows[1].Detail = "List files";
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "direct" }, MessageCount = 1, Timeline = {
            new ChatBlock { Id = "work", Kind = "working", Title = "Worked", DefaultExpanded = true, Children = { tools } }, tools.Clone() } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        string[] rows = ["Run checks · Completed", "check --all", "ok", "List files · Interrupted"];
        var drawn = steps.Draw();
        Check(drawn.Lines.SequenceEqual(["Worked  ▾", .. rows, .. rows]) && drawn.Toggles.Single().Key.Id == "work" &&
            drawn.Of(1, "Run checks") == TextStyle.WorkDetail && drawn.Of(3, "ok") == TextStyle.WorkDetail && drawn.Of(4, "List").HasFlag(TextStyle.Attention),
            "direct steps: " + string.Join("|", drawn.Lines));
        using (var menu = steps.Menu(i => throw Unexpected(i), () => {}))
            Check(menu.Items.Count == 1 && ((ToolStripMenuItem)menu.Items[0]).DropDownItems.Count == 1, "direct steps have nothing to open");
        // A CLI group is an ordinary block. Its members carry a group without an id or a title.
        tools.StepGroup = new();
        view.Timeline.RemoveAt(1);
        steps.Display(view);
        drawn = steps.Draw();
        Check(drawn.Lines.SequenceEqual(["Worked  ▾", "Run checks · Completed  ▸", "List files · Interrupted  ▸"]) && drawn.Toggles.Count == 3,
            "rows of a member: " + string.Join("|", drawn.Lines));
        using (var menu = steps.Menu(i => throw Unexpected(i), () => {}))
        {
            var items = ((ToolStripMenuItem)menu.Items.Cast<ToolStripItem>().Single()).DropDownItems;
            Check(items.Cast<ToolStripItem>().Select(i => i.Text).SequenceEqual(["Hide steps", "Run checks", "List files"]), "the rows of a member in the menu");
            items[1].PerformClick();
        }
        Check(steps.Lines().SequenceEqual(["Worked  ▾", "Run checks · Completed  ▾", "Shell", "check --all", "Output\r\nok", "List files · Interrupted  ▸"]),
            "an opened row of a member: " + string.Join("|", steps.Lines()));
        Console.WriteLine("Passed direct steps and the rows of merged ones.");
    }

    static void FoldedMessages()
    {
        ChatBlock Said(string id, string role, string text, Presentation presentation) => new() { Id = id, Kind = "message", Presentation = presentation,
            DefaultExpanded = presentation == Presentation.Expanded, Message = new() { Id = "m-" + id, Role = role, Text = text } };
        const string question = "\n  Review A & B, and then every other page of this small sample project, please.\nSecond line";
        var prompt = Said("prompt", "user", question, Presentation.Collapsed);
        prompt.Message.PreviewJpegs.Add(Google.Protobuf.ByteString.CopyFrom(1));
        var reply = Said("reply", "assistant", "# Done\n\nAll of it.", Presentation.Collapsed);
        reply.Parts.AddRange([Part("# Done\n\nSee [it](docs/a.md).\n"), new MessagePart { Kind = "code", Text = "echo one" }]);
        reply.TranslationError = "Synthetic gateway failure";
        reply.CanSpeak = reply.CanAdjust = reply.CanEditTerms = true;
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "folded" }, MessageCount = 3, Timeline = { prompt, reply,
            Said("picture", "user", "", Presentation.Collapsed), new ChatBlock { Id = "work", Kind = "working", Title = "Worked", Children = { Commands("tools", false) } } } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        const string asked = "Review A & B, and then every other page of this small sample…", closed = asked + "  ▸";
        var drawn = steps.Draw();
        Check(drawn.Lines.SequenceEqual([closed, "# Done  ▸", "Synthetic gateway failure", "You  ▸", "Worked  ▸"]) && drawn.Style(closed) == TextStyle.WorkHeading &&
            drawn.Style("Synthetic gateway failure") == (TextStyle.Notice | TextStyle.Attention) && drawn.Links.Count == 0 && drawn.Pictures.Count == 0 && !steps.HasCode,
            "closed messages: " + string.Join("|", drawn.Lines));
        // As on the Mac, a closed reply can still be read aloud, translated again and corrected.
        var sent = new List<TranslationAction>();
        using (var actions = steps.ReplyMenu(i => sent.Add(i.TranslationAction), (id, _) => sent.Add(new() { MessageId = id })))
        {
            Check(actions.Items.Cast<ToolStripItem>().Select(i => i.Text).SequenceEqual(["Read aloud", "Translate", "Adjust term"]), "a closed reply's actions");
            foreach (ToolStripItem item in actions.Items) item.PerformClick();
        }
        Check(sent.Count == 3 && sent.All(a => a.MessageId == "m-reply"), "actions of the closed reply");
        using (var menu = steps.Menu(i => throw Unexpected(i), () => {}))
        {
            string first = asked.Replace("&", "&&");
            Check(menu.Items.Cast<ToolStripMenuItem>().Select(i => i.Text).SequenceEqual([$"1. {first}", "2. # Done", "3. You", "4. Worked"]), "messages in the menu: " + string.Join("|", menu.Items.Cast<ToolStripItem>().Select(i => i.Text)));
            Check(menu.Items.Cast<ToolStripMenuItem>().Take(3).All(i => !i.Checked), "closed messages are not checked");
            menu.Items[0].PerformClick();
        }
        steps.Press("# Done  ▸");
        drawn = steps.Draw();
        Check(drawn.Lines.SequenceEqual([asked + "  ▾", "You", question, "# Done  ▾", "Assistant", "Done\n\nSee it.", "Code", "echo one",
            "Synthetic gateway failure", "You  ▸", "Worked  ▸"]) && drawn.Pictures.Single().Line == 2 && drawn.Links.Single().Destination == "docs/a.md" && steps.HasCode,
            "opened messages: " + string.Join("|", drawn.Lines));
        // Later turns are named by the folded prompt before them.
        view.Timeline.RemoveAt(2);
        steps.Display(view);
        using (var menu = steps.Menu(i => throw Unexpected(i), () => {}))
            Check(((ToolStripMenuItem)menu.Items[0]).Checked && menu.Items[2].Text!.StartsWith("3. Worked — Review A && B"), "the prompt of a turn: " + menu.Items[2].Text);

        foreach (var (choice, lines) in new (Presentation, string[])[] { (Presentation.Expanded, ["Hello  ▾", "Assistant", "Hello"]),
                     (Presentation.Direct, ["Assistant", "Hello"]), (Presentation.Unspecified, ["Assistant", "Hello"]) })
        {
            view = new() { DeviceId = "host", Session = new() { Id = "folded " + choice }, MessageCount = 1, Timeline = { Said("one", "assistant", "Hello", choice) } };
            steps.Display(view);
            Check(steps.Lines().SequenceEqual(lines) && steps.HasStepsMenu == (choice == Presentation.Expanded), $"{choice} message: " + string.Join("|", steps.Lines()));
        }
        // A question keeps its choices on screen, as on the Mac.
        var ask = Said("ask", "assistant", "Which one?", Presentation.Collapsed);
        ask.Message.Questions.Add(new Muster.V1.InteractionQuestion { Prompt = "Which one?" });
        view = new() { DeviceId = "host", Session = new() { Id = "question" }, MessageCount = 1, Timeline = { ask } };
        steps.Display(view);
        Check(!steps.HasStepsMenu && steps.Lines()[0] == "Assistant", "a question does not fold: " + string.Join("|", steps.Lines()));
        Console.WriteLine("Passed messages the reader folds, with their error, actions and menu.");
    }

    // Rust names a merged group on its first member and leaves the members where they are (ADR 0010).
    static void MergedGroups()
    {
        ChatBlock Member(ChatBlock block, string title = "", bool open = false)
        {
            block.Presentation = Presentation.Direct;
            block.DefaultExpanded = false;
            block.StepGroup = new() { Id = "merge:2:tools", Title = title, Expanded = open };
            return block;
        }
        var thought = new ChatBlock { Id = "thought", Kind = "reasoning", Title = "Reasoning", CanSpeak = true, Message = new() { Id = "m", Role = "assistant", Text = "Think",
            PreviewJpegs = { Google.Protobuf.ByteString.CopyFrom(1) } }, Parts = { Part("Think"), new MessagePart { Kind = "code", Text = "echo one" } } };
        ChatBlock Turn(bool completed, string title, bool open = false) => new() { Id = "turn", Kind = "working", Title = completed ? "Worked" : "Working", Completed = completed,
            DefaultExpanded = true, Children = { Member(thought.Clone(), title, open), Member(Commands("tools", false), open: open), Commands("later", false) } };
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "merged" }, MessageCount = 1, Timeline = { Turn(false, "Group A · 2 steps") } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        List<TranscriptBlock> blocks = [];
        List<TranscriptPicture> pictures = [];
        steps.AppendTo([], pictures, blocks);
        var drawn = steps.Draw();
        const string closed = "Group A · 2 steps  ▸", open = "Group A · 2 steps  ▾";
        Check(drawn.Lines.SequenceEqual(["Working  ▾", closed, "2 commands  ▸"]) && drawn.Style(closed) == TextStyle.WorkHeading && drawn.Toggles.Count == 3 &&
            drawn.Toggle(closed).Key == new StepKey("turn", "merge", "merge:2:tools"), "a closed group: " + string.Join("|", drawn.Lines));
        Check(blocks.Select(b => b.Id).SequenceEqual(["turn", "merge:2:tools", "later"]) && pictures.Count == 0 && !steps.HasCode && !steps.HasReplyActions,
            "a closed group gives nothing of its members");
        var first = drawn.Toggle(closed);
        using (var menu = steps.Menu(i => throw Unexpected(i), () => {}))
        {
            var items = ((ToolStripMenuItem)menu.Items.Cast<ToolStripItem>().Single()).DropDownItems;
            Check(items.Cast<ToolStripMenuItem>().Select(i => i.Text).SequenceEqual(["Hide steps", "Group A · 2 steps", "2 commands"]) && !((ToolStripMenuItem)items[1]).Checked,
                "a closed group in the menu");
            items[1].PerformClick();
        }
        drawn = steps.Draw();
        Check(drawn.Lines.SequenceEqual(["Working  ▾", open, "", "Think", "Code", "echo one", "Run checks · Completed  ▸", "List files · Interrupted", "2 commands  ▸"]) &&
            drawn.Pictures.Single().Line == 3 && steps.HasCode, "an open group: " + string.Join("|", drawn.Lines));
        blocks.Clear();
        steps.AppendTo([], [], blocks);
        Check(blocks.Select(b => (b.Id, b.Line)).SequenceEqual([("turn", 0), ("merge:2:tools", 1), ("thought", 2), ("tools", 6), ("later", 8)]), "where its members start");
        using (var menu = steps.Menu(i => throw Unexpected(i), () => {}))
        {
            var items = ((ToolStripMenuItem)menu.Items.Cast<ToolStripItem>().Single()).DropDownItems;
            Check(items.Cast<ToolStripMenuItem>().Select(i => i.Text).SequenceEqual(["Hide steps", "Group A · 2 steps", "Run checks", "2 commands"]) &&
                ((ToolStripMenuItem)items[1]).Checked, "an open group in the menu");
            items[2].PerformClick();
        }
        Check(steps.Lines().Contains("check --all"), "a member's row opens by itself");
        steps.Toggle(first, i => throw Unexpected(i), () => throw new InvalidOperationException("a stale heading acted"));
        // The choice is of the group, not of the phase: it stays when the turn ends and the title counts on.
        view.Timeline[0] = Turn(true, "Group A · 3 steps");
        steps.Display(view);
        Check(steps.Lines().Take(3).SequenceEqual(["Worked  ▾", "Group A · 3 steps  ▾", ""]) && steps.Lines().Contains("check --all"), "kept: " + string.Join("|", steps.Lines()));
        steps.Press("Group A · 3 steps  ▾");
        Check(steps.Lines().SequenceEqual(["Worked  ▾", "Group A · 3 steps  ▸", "2 commands  ▸"]), "closed again");
        steps.Press("Worked  ▾");
        Check(steps.Lines().SequenceEqual(["Worked  ▸"]), "a closed turn hides its groups");
        // Rust's default, in another conversation.
        view = view.Clone();
        view.Session.Id = "merged open";
        view.Timeline[0] = Turn(true, "Group A · 2 steps", open: true);
        steps.Display(view);
        Check(steps.Lines()[1] == open && steps.Lines().Contains("Think"), "open by default");

        // Outside a turn the group is an ordinary block, and its members name none.
        var alone = Turn(true, "");
        alone.Title = "Group A · 2 steps";
        alone.Children.RemoveAt(2);
        foreach (var child in alone.Children) child.StepGroup = new();
        view = view.Clone();
        view.Session.Id = "merged alone";
        view.Timeline[0] = alone;
        steps.Display(view);
        Check(steps.Lines().SequenceEqual([open, "", "Think", "Code", "echo one", "Run checks · Completed  ▸", "List files · Interrupted"]), "one heading outside a turn: "
            + string.Join("|", steps.Lines()));
        Console.WriteLine("Passed merged groups: one heading, closed and open members, the menu and a choice that outlives the turn's phase.");
    }

    static void ReplyActions()
    {
        ChatBlock Reply(string id, string text) => new() { Id = id, Kind = "message", Message = new() { Id = "m-" + id, Role = "assistant", Text = text } };
        var first = Reply("first", "First & reply");
        var nested = Reply("nested", "Nested reply");
        nested.CanSpeak = true;
        var work = new ChatBlock { Id = "work", Kind = "working", Title = "Worked", Children = { nested } };
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "replies" }, MessageCount = 3, Timeline = { first, work } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        var sent = new List<TranslationAction>();
        var adjusted = new List<(string, string)>();
        ContextMenuStrip Menu() => steps.ReplyMenu(intent => sent.Add(intent.TranslationAction), (id, text) => adjusted.Add((id, text)));
        static string[] Names(ToolStripItemCollection items) => items.Cast<ToolStripItem>().Select(i => i.Text!).ToArray();
        Check(!steps.HasReplyActions, "nothing offered, or only inside a closed group");
        first.CanAdjust = true;
        using (var kept = Menu())
            Check(Names(kept.Items).SequenceEqual(["Translate"]), "terms are Rust's own offer: " + string.Join("|", Names(kept.Items)));
        first.CanEditTerms = true;
        using var single = Menu();
        Check(steps.HasReplyActions && Names(single.Items).SequenceEqual(["Translate", "Adjust term"]), "one reply: " + string.Join("|", Names(single.Items)));
        single.Items[0].PerformClick();
        Check(sent.Single().Equals(new TranslationAction { Action = TranslationAction.Types.Action.Retry, Device = "host", Session = "replies",
            MessageId = "m-first" }), "translate again");
        first.Message.Text += ", longer";
        steps.Display(view.Clone());
        single.Items[1].PerformClick();
        Check(adjusted.SequenceEqual([("m-first", "First & reply, longer")]), "adjust a term in the current text");
        first.CanSpeak = true;
        work.DefaultExpanded = true;
        steps.Display(view);
        using var both = Menu();
        Check(Names(both.Items).SequenceEqual(["1. Nested reply", "2. First && reply, longer"]), "newest first: " + string.Join("|", Names(both.Items)));
        var older = ((ToolStripMenuItem)both.Items[1]).DropDownItems;
        var newer = ((ToolStripMenuItem)both.Items[0]).DropDownItems;
        Check(Names(newer).SequenceEqual(["Read aloud"]) && Names(older).SequenceEqual(["Read aloud", "Translate", "Adjust term"]), "what each reply offers");
        newer[0].PerformClick();
        Check(sent.Count == 2 && sent[1].Equals(new TranslationAction { Action = TranslationAction.Types.Action.Speak, Device = "host", Session = "replies",
            MessageId = "m-nested" }), "read aloud");
        // The offer can end, or the conversation change, while the menu is open.
        first.CanSpeak = first.CanAdjust = first.CanEditTerms = false;
        steps.Display(view);
        foreach (ToolStripItem item in older) item.PerformClick();
        var other = view.Clone();
        other.Session.Id = "another";
        steps.Display(other);
        steps.Display(view);
        newer[0].PerformClick();
        Check(sent.Count == 2 && adjusted.Count == 1, "a stale reply menu acted");
        Console.WriteLine("Passed reply actions, their intents, nested replies and stale menus.");
    }

    static void ImageActions()
    {
        static Google.Protobuf.ByteString Bytes(params byte[] value) => Google.Protobuf.ByteString.CopyFrom(value);
        var one = new ChatBlock { Id = "one", Kind = "message", Message = new() { Id = "m1", Role = "user", Text = "Two pictures",
            PreviewJpegs = { Bytes(1), Bytes(2) }, ImageSha256 = { Bytes(9) } } };
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "images" }, MessageCount = 1, Timeline = { one } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        var pictures = steps.Draw().Pictures;
        Check(pictures.Select(p => p.Source!).SequenceEqual([new() { MessageId = "m1", Index = 0, Sha256 = Bytes(9) }, new() { MessageId = "m1", Index = 1 }]),
            "references of the originals, without a made-up hash");
        var opened = new List<TranscriptPicture>();
        using var menu = steps.ImageMenu(opened.Add)!;
        Check(menu.Items.Count == 2 && menu.Items[0].Text == "1. Two pictures", "a list of pictures");
        menu.Items[0].PerformClick();
        Check(opened.Single().Source!.Index == 1 && opened[0].Bytes == Bytes(2), "newest first");
        one.Message.PreviewJpegs.RemoveAt(1);
        steps.Display(view);
        menu.Items[0].PerformClick();
        Check(opened.Count == 1, "a picture that has gone");
        Check(steps.ImageMenu(opened.Add) == null && opened.Count == 2 && opened[1].Source!.Index == 0, "a single picture opens at once");
        Console.WriteLine("Passed image references and the picture menu.");
    }

    static void CopyCodeBlocks()
    {
        static void Check(bool yes, string name)
        {
            if (!yes) throw new InvalidOperationException(name);
        }
        var steps = new TranscriptSteps();
        var copied = new List<string>();
        var view = new ChatView { DeviceId = "sample", Session = new() { Id = "one" }, MessageCount = 2 };
        const string source = "  echo 'sample & 🙂'\r\n\r\n  echo done\n";
        var block = new ChatBlock { Id = "block", Kind = "message",
            Message = new() { Id = "message", Role = "assistant", Text = "legacy transcript" },
            Parts = { new MessagePart { Kind = "markdown", Text = "Example" },
                      new MessagePart { Kind = "code", Language = "sh", Text = source } } };
        view.Timeline.Add(block);
        steps.Display(view);
        Check(steps.Lines().SequenceEqual(new[] { "Assistant", "Example", "Code · sh", source.TrimEnd().ReplaceLineEndings(Environment.NewLine) }), "ordered shared parts");
        Check(steps.HasCode && steps.CopyCode(copied.Add) == null && copied.Single() == source, "exact single-block copy");
        var child = new ChatBlock { Id = "child", Kind = "message", Message = new() { Id = "nested", Role = "user" },
            Parts = { new MessagePart { Kind = "code", Language = "python", Text = "    value = 2\n" } } };
        view.Timeline.Add(new ChatBlock { Id = "work", Kind = "working", Children = { child } });
        steps.Display(view);
        Check(steps.CopyCode(copied.Add) == null && copied.Count == 2, "collapsed work exposed hidden code");
        view.Timeline[1].DefaultExpanded = true;
        steps.Display(view);
        using var menu = steps.CopyCode(copied.Add)!;
        Check(menu.Items.Count == 2 && menu.Items[0].Text!.Contains("&&") && copied.Count == 2, "menu selection or label");
        steps.Display(view.Clone());
        menu.Items[1].PerformClick();
        Check(copied.Last() == child.Parts[0].Text, "nested source after refresh");
        var edited = view.Clone();
        edited.Timeline[0].Parts[1].Text += "change";
        steps.Display(edited);
        menu.Items[0].PerformClick();
        Check(copied.Count == 3, "stale code was copied");
        var other = view.Clone();
        other.DeviceId = "other";
        steps.Display(other);
        steps.Display(view);
        menu.Items[1].PerformClick();
        Check(copied.Count == 3, "stale menu survived navigation");
        view.Timeline.RemoveAt(1);
        block.Parts.Clear();
        steps.Display(view);
        Check(!steps.HasCode && steps.CopyCode(copied.Add) == null &&
            steps.Lines().SequenceEqual(new[] { "Assistant", "legacy transcript" }), "older history fallback");
        Console.WriteLine("Passed desktop code presentation, exact copy, disclosure and stale clipboard action checks.");
    }

    static void FileDiffs()
    {
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "chat" }, MessageCount = 1 };
        const string patch = "--- a/a&b\r\n+++ b/a&b\r\n@@ -8 +9 @@\r\n-before\r\n+after\r\n+outside preview\n";
        var file = new ChatDiffFile { Id = "diff:0", Path = "a&b", Added = 2, Removed = 1,
            Patch = patch, Truncated = true,
            Lines = { new ChatDiffLine { OldLine = 8, Kind = "delete", Text = "before" },
                      new ChatDiffLine { NewLine = 9, Kind = "add", Text = "after" } } };
        var block = new ChatBlock { Kind = "diff", Message = new() { Text = "raw transcript" },
            Diffs = { file, new ChatDiffFile { Id = "diff:1", Path = "other" } } };
        view.Timeline.Add(block);
        var steps = new TranscriptSteps();
        steps.Display(view);
        var copied = new List<string>();
        int redraws = 0;
        ContextMenuStrip Menu() => steps.DiffMenu(copied.Add, () => redraws++);
        static ToolStripItemCollection Choices(ContextMenuStrip menu) => ((ToolStripMenuItem)menu.Items[0]).DropDownItems;
        if (!steps.HasDiffs || !steps.Lines().SequenceEqual(new[] { "a&b    +2 −1", "other    +0 −0" }))
            throw new InvalidOperationException("Expected ordered collapsed file summaries");
        using var open = Menu();
        if (!open.Items[0].Text!.Contains("a&&b") || ((ToolStripMenuItem)open.Items[1]).DropDownItems[1].Enabled)
            throw new InvalidOperationException("File labels or empty patch action");
        Choices(open)[0].PerformClick();
        var lines = steps.Lines();
        if (redraws != 1 || !lines.Any(s => s.TrimStart() == "8        − before") ||
            !lines.Any(s => s.TrimStart() == "9  + after") || !lines.Any(s => s.StartsWith("Preview shortened")) ||
            lines.Any(s => s.Contains("outside preview")))
            throw new InvalidOperationException("Incorrect bounded diff preview: " + string.Join("|", lines));
        using var expanded = Menu();
        steps.Display(view.Clone());
        Choices(expanded)[1].PerformClick();
        if (copied.Single() != patch) throw new InvalidOperationException("Copy altered or shortened the supplied patch");
        Choices(expanded)[0].PerformClick();
        if (steps.Lines().Count != 2) throw new InvalidOperationException("Hide diff did not collapse the file");
        var changed = view.Clone();
        changed.Timeline[0].Diffs[0].Patch = "replacement";
        steps.Display(changed);
        Choices(open)[1].PerformClick();
        var other = view.Clone();
        other.DeviceId = "another-host";
        steps.Display(other);
        steps.Display(view);
        Choices(open)[0].PerformClick();
        Choices(open)[1].PerformClick();
        if (copied.Count != 1 || redraws != 2) throw new InvalidOperationException("Stale diff menu acted");
        block.Diffs.Clear();
        steps.Display(view);
        if (steps.HasDiffs || !steps.Lines().Single().Contains("raw transcript"))
            throw new InvalidOperationException("Missing legacy transcript fallback");
        Console.WriteLine("Passed per-file diff disclosure, bounded lines, full patch copy and stale menu checks.");
    }
}
