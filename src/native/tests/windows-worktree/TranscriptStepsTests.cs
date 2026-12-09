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
        var activity = new ChatBlock { Id = "activity", Kind = "activity", Title = "Tools",
            ActivityRows = { new ChatActivityRow { Id = "tool", Title = "Read sample", Detail = "sample.txt",
                Status = "completed", Output = "first result", ToolName = "Read" } } };
        first.Children.Add(activity);
        var second = first.Clone();
        second.Id = "second";
        second.DefaultExpanded = true;
        second.Children[0].ActivityRows[0].Output = "second result";
        view.Timeline.Add(second);
        using (var menu = Menu()) Group(menu).DropDownItems[1].PerformClick();
        string rendered = string.Join("\n", steps.Lines());
        Check(rendered.Contains("Read sample · completed") && rendered.Contains("sample.txt") &&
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
        Group(stale).DropDownItems[1].PerformClick();
        Check(sent.Count == 2 && prior == updates && !steps.Lines().Any(line => line.Contains("first result")),
              "stale action after navigating away and back");
        using (var menu = Menu()) Group(menu, 1).DropDownItems[0].PerformClick();
        Check(!steps.Lines().Contains("Read sample · completed"), "collapse Rust-default-expanded steps");
        ReasoningDisclosure();
        TurnSummaries();
        WorkingProgress();
        CopyCodeBlocks();
        FileDiffs();
        BlockKinds();
        Console.WriteLine("Passed native work disclosure, lazy loading, retry, context isolation and transcript notices.");
    }

    // Every block kind the core emits: muster-app-core render/block_kinds.rs
    // (CHAT_BLOCK_KINDS and WORKING_CHILD_KINDS, ADR 0416).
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
            "Worked", "Assistant", "Synthetic child-message", "Reasoning", "1 tool call", "Read sample · completed", "1 earlier step not shown",
            "1 tool call", "Read sample · completed",
            "Reasoning",
            "File changes", "sample.txt    +1 −0",
            "Turn: failed",
            "End time unavailable", "Token usage unavailable", "Cost unavailable",
            "Context compacted",
            "Plan", "Assistant", "Synthetic plan",
            "Sending", "You", "Synthetic prompt"];
        var lines = steps.Lines();
        Check(lines.SequenceEqual(expected), "Every kind drawn on purpose: " + string.Join("|", lines));
        using (var menu = steps.Menu(_ => throw new InvalidOperationException("Unexpected request"), () => {}))
            menu.Items.Cast<ToolStripItem>().Single(item => item.Text!.Contains("Show compacted context")).PerformClick();
        steps.Display(view.Clone());
        lines = steps.Lines();
        int label = lines.IndexOf("Context compacted");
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

    // Rust's token label and a running turn's clock beside its Working title (ADR 0411).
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
        Console.WriteLine("Passed completed turn usage, cost, availability and ordering checks.");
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
