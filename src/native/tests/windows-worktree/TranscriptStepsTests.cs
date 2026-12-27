using Muster.App;
using Muster.Windows;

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
        TranslatedMessages();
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
    }

    static Drawn Draw(this TranscriptSteps steps)
    {
        var drawn = new Drawn([], [], [], [], []);
        steps.AppendTo(drawn.Lines, drawn.Pictures, links: drawn.Links, styles: drawn.Styles, toggles: drawn.Toggles);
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
            Text("See the **first** [guide](docs/a.md).\n\n", "请看第一份[指南](docs/skip.md)，或 https://example.com。\n第二行 **不加粗**。"),
            new MessagePart { Kind = "code", Language = "sh", Text = "echo one\n" },
            Text("- Second point\n", "第二点"), Text("Not translated yet.") } };
        var prompt = new ChatBlock { Id = "prompt", Kind = "message", Message = new() { Id = "m1", Role = "user", Text = "First line.\n\nSecond line." },
            Parts = { Text("First line.\n\n", "第一行。"), Text("Second line.", "第二行。"), Text("git status") } };
        var view = new ChatView { DeviceId = "host", Session = new() { Id = "chinese" }, MessageCount = 2, Timeline = { prompt, reply } };
        var steps = new TranscriptSteps();
        steps.Display(view);
        var drawn = steps.Draw();
        Check(drawn.Lines.SequenceEqual(["You", "第一行。", "First line.", "第二行。", "Second line.", "git status",
            "Assistant", "See the first guide.", "请看第一份[指南](docs/skip.md)，或 https://example.com。\r\n第二行 **不加粗**。",
            "Code · sh", "echo one", "• Second point", "第二点", "Not translated yet."]), "paired paragraphs: " + string.Join("|", drawn.Lines));
        Check(drawn.Links.Single().Destination == "docs/a.md", "a link inside the Chinese");
        TextStyle[] Styles(int line) => drawn.Styles.Where(s => s.Line == line).Select(s => s.Style).ToArray();
        Check(Styles(1).SequenceEqual([TextStyle.Prompt]) && Styles(2).SequenceEqual([TextStyle.Prompt]) &&
            Styles(3).SequenceEqual([TextStyle.Prompt | TextStyle.Paragraph]) && Styles(5).SequenceEqual([TextStyle.Prompt | TextStyle.Paragraph]),
            "one prompt with its paragraphs");
        Check(Styles(7).SequenceEqual([TextStyle.Bold]) && Styles(8).SequenceEqual([TextStyle.Translation]) && Styles(9).SequenceEqual([TextStyle.Paragraph]) &&
            Styles(10).SequenceEqual([TextStyle.Code]) && Styles(11).SequenceEqual([TextStyle.Paragraph]) && Styles(12).SequenceEqual([TextStyle.Translation]) &&
            Styles(13).SequenceEqual([TextStyle.Paragraph]), "a reply's paragraphs and their Chinese");
        var copied = new List<string>();
        Check(steps.CopyCode(copied.Add) == null && copied.Single() == "echo one\n", "code between translated paragraphs");
        reply.TranslationError = "Synthetic gateway failure";
        drawn = steps.Draw();
        Check(drawn.Lines[^1] == reply.TranslationError && drawn.Style(reply.TranslationError) == (TextStyle.Notice | TextStyle.Attention), "translation error");
        // Without Chinese the same parts are drawn as they always were.
        foreach (var part in prompt.Parts.Concat(reply.Parts)) part.Chinese = "";
        reply.TranslationError = "";
        drawn = steps.Draw();
        Check(drawn.Lines.SequenceEqual(["You", "First line.\n\nSecond line.", "Assistant", "See the first guide.", "Code · sh", "echo one\r\n",
            "• Second point", "Not translated yet."]) && !drawn.Styles.Any(s => (s.Style & (TextStyle.Translation | TextStyle.Paragraph)) != 0),
            "untranslated parts: " + string.Join("|", drawn.Lines));
        Console.WriteLine("Passed paired paragraphs, their styles, links, code and translation errors.");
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
        using var single = Menu();
        Check(steps.HasReplyActions && Names(single.Items).SequenceEqual(["Translate to Chinese", "Adjust term"]), "one reply: " + string.Join("|", Names(single.Items)));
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
        Check(Names(newer).SequenceEqual(["Read aloud"]) && Names(older).SequenceEqual(["Read aloud", "Translate to Chinese", "Adjust term"]), "what each reply offers");
        newer[0].PerformClick();
        Check(sent.Count == 2 && sent[1].Equals(new TranslationAction { Action = TranslationAction.Types.Action.Speak, Device = "host", Session = "replies",
            MessageId = "m-nested" }), "read aloud");
        // The offer can end, or the conversation change, while the menu is open.
        first.CanSpeak = first.CanAdjust = false;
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
        Check(steps.Lines().SequenceEqual(new[] { "Assistant", "Example", "Code · sh", source.ReplaceLineEndings(Environment.NewLine) }), "ordered shared parts");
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
