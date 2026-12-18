using Muster.App;

namespace Muster.Windows;

// The core supplies ordered blocks, tool/result pairing, status and lazy detail state.
internal sealed partial class TranscriptSteps
{
    ChatView? chat;
    object scope = new();
    readonly Dictionary<string, bool> groups = new();
    readonly HashSet<(string Work, string Activity, string Tool)> tools = new();

    public void Display(ChatView? next)
    {
        if (chat?.DeviceId != next?.DeviceId || chat?.Session?.Id != next?.Session?.Id)
        {
            groups.Clear();
            tools.Clear();
            expandedDiffs.Clear();
            scope = new();
        }
        chat = next;
    }

    static bool HasSteps(ChatBlock b) =>
        b.Kind == "working" && (b.Children.Count > 0 || b.Details.Length > 0)
        || b.Kind == "activity" && b.ActivityRows.Count > 0;
    public bool HasStepsMenu => VisibleBlocks().Any(e => HasSteps(e.Block) || TranscriptKinds.Folds(e.Block.Kind));

    // Rust's token label and a running turn's clock beside its Working title
    // (ADR 0411). Rust leaves out what it does not know; only the clock is
    // computed here, the same way as the other shells.
    // "0:45", "1:12", "1:02:03": a stopwatch of whole seconds.
    internal static string Elapsed(long seconds)
    {
        long s = Math.Max(0, seconds);
        var culture = System.Globalization.CultureInfo.InvariantCulture;
        return s < 3600 ? string.Format(culture, "{0}:{1:00}", s / 60, s % 60)
            : string.Format(culture, "{0}:{1:00}:{2:00}", s / 3600, s % 3600 / 60, s % 60);
    }
    internal static string WorkingTitle(ChatBlock b, long now) => b.Progress is not {} p ? b.Title
        : string.Join(" · ", new[] { b.Title, p.TokensLabel, p.StartedUnix > 0 ? Elapsed(now - (long)p.StartedUnix) : "" }
            .Where(part => part.Length > 0));
    static long Now() => DateTimeOffset.UtcNow.ToUnixTimeSeconds();
    // Progress is only ever on a top-level block.
    string Clocks(long now) => chat == null ? "" : string.Join("\n", chat.Timeline
        .Where(b => b.Progress is { StartedUnix: > 0 }).Select(b => WorkingTitle(b, now)));
    string clocks = "";
    /// <summary>A shown clock has moved on since the last render or tick: render again.</summary>
    public bool ClockTicked()
    {
        string next = Clocks(Now());
        if (next == clocks) return false;
        clocks = next;
        return true;
    }
    bool IsOpen(ChatBlock b) => groups.GetValueOrDefault(b.Id, b.DefaultExpanded);

    public void AppendTo(List<string> lines, List<TranscriptImage> images, List<TranscriptBlock>? blocks = null,
        List<TranscriptLink>? links = null, HashSet<int>? speakers = null, List<TranscriptStyle>? styles = null,
        bool compactMessages = false)
    {
        if (chat == null) return;
        if (chat.MessageCount == 0)
        {
            if (chat.Loading) lines.Add(L.T("transcript_loading"));
            else if (chat.LoadError.Length == 0)
                lines.Add(chat.Session?.TranscriptNotice is { Length: > 0 } notice ? notice : L.T("transcript_no_messages"));
        }
        long now = Now();
        clocks = Clocks(now);
        foreach (var (block, work, expanded) in VisibleBlocks())
        {
            if (block.Id.Length > 0) blocks?.Add(new(block.Id, lines.Count, images.Count));
            string heading = block.Progress is null ? TranscriptKinds.Heading(block) : WorkingTitle(block, now);
            if (block.Kind == "notice" && heading.Length > 0)
                styles?.Add(new(lines.Count, 0, heading.ReplaceLineEndings("\n").Length, TextStyle.Notice));
            if (heading.Length > 0 && block.Kind is "working" or "reasoning" or "activity")
                styles?.Add(new(lines.Count, 0, heading.ReplaceLineEndings("\n").Length, TextStyle.WorkHeading));
            if (heading.Length > 0) lines.Add(heading);
            if (TranscriptKinds.Folds(block.Kind) && !expanded) continue;
            if (TranscriptKinds.Speaker(block.Kind) && block.Message is { Role.Length: > 0 } author)
            {
                speakers?.Add(lines.Count);
                // Keep the line anchor for spacing and image order. In the conversation
                // the prompt treatment distinguishes ordinary turns without an extra heading.
                lines.Add(compactMessages && block.Kind == "message" && author.Role is "user" or "assistant" ? "" : // i18n: protocol block and role identifiers
                    author.Role switch { "user" => L.T("transcript_you"), "assistant" => L.T("transcript_assistant"), _ => author.Role });
            }
            if (block.Message is {} message)
                foreach (var bytes in message.PreviewJpegs)
                    images.Add(new TranscriptImage(lines.Count, bytes));
            if (!TranscriptKinds.Body(block)) continue;
            foreach (var text in Block(block, work, expanded, lines, links, styles)) lines.Add(text);
        }
    }

    IEnumerable<(ChatBlock Block, string Work, bool Expanded)> VisibleBlocks()
    {
        if (chat == null) yield break;
        foreach (var root in chat.Timeline)
            foreach (var entry in Walk(root, root.Id, !HasSteps(root) || IsOpen(root))) yield return entry;

        IEnumerable<(ChatBlock, string, bool)> Walk(ChatBlock block, string work, bool expanded)
        {
            if (TranscriptKinds.Folds(block.Kind)) expanded = IsOpen(block);
            yield return (block, work, expanded);
            if (expanded)
                foreach (var child in block.Children)
                    foreach (var entry in Walk(child, work, true)) yield return entry;
        }
    }

    IEnumerable<string> Block(ChatBlock b, string work, bool expanded, List<string> lines, List<TranscriptLink>? links, List<TranscriptStyle>? styles)
    {
        if (b.Kind == "diff" && b.Diffs.Count != 0)
        {
            foreach (var file in b.Diffs)
            {
                yield return DiffLabel(file);
                if (expandedDiffs.Contains((file.Id, file.Path)))
                    foreach (string line in DiffLines(file)) yield return line;
            }
            yield break;
        }
        if (b.Kind == "summary" && b.Message is {} summary)
        {
            foreach (var line in TurnFooter(summary)) yield return line;
            yield break;
        }
        if (b.Message is {} m)
        {
            string Prose(string text, string prefix) => links == null ? prefix + text
                : MarkdownLinks.Display(text, prefix, lines.Count, links, styles);
            TextStyle role = m.Role == "user" ? TextStyle.Prompt : TextStyle.Normal;
            string Styled(string text, TextStyle style = TextStyle.Normal)
            {
                if ((role | style) != TextStyle.Normal)
                    styles?.Add(new(lines.Count, 0, text.ReplaceLineEndings("\n").Length, role | style));
                return text;
            }
            if (b.Parts.Any(p => p.Kind == "code"))
            {
                foreach (var part in b.Parts)
                {
                    // Any kind but Markdown (code, mermaid, a later kind) shows as code.
                    if (part.Kind != "markdown") yield return Styled(CodeLabel(part));
                    yield return part.Kind == "markdown" && m.Role != "user" ? Prose(part.Text, "")
                        : Styled(part.Text.ReplaceLineEndings(Environment.NewLine), part.Kind == "markdown" ? TextStyle.Normal : TextStyle.Code);
                }
            }
            else yield return m.Role == "user" ? Styled(m.Text) : Prose(m.Text, "");
        }
        if (!expanded) yield break;
        string Detail(string value)
        {
            styles?.Add(new(lines.Count, 0, value.ReplaceLineEndings("\n").Length, TextStyle.WorkDetail));
            return value;
        }
        if (b.Details == "loading") yield return L.T("transcript_loading_steps");
        if (b.Details == "failed") yield return b.DetailsError;
        foreach (var row in b.ActivityRows)
        {
            yield return Detail(row.Status.Length == 0 ? row.Title : $"{row.Title} · {row.Status}");
            if (!tools.Contains((work, b.Id, row.Id))) continue;
            if (row.ToolName.Length > 0) yield return Detail(row.ToolName);
            if (row.Detail.Length > 0) yield return Detail(row.Detail);
            if (row.Output.Length > 0) yield return Detail(L.T("transcript_output") + "\r\n" + row.Output);
        }
    }

    static IEnumerable<string> TurnFooter(Muster.V1.AgentMessage message)
    {
        var usage = message.Usage;
        string time = WorktreeNavigation.Time(message.TsUnix);
        string ended = time.Length == 0 ? L.T("transcript_end_time_unavailable") : L.F("transcript_ended_at", time);
        yield return usage?.Model is { Length: > 0 } model ? $"{ended} · {model}" : ended;

        if (usage?.TokensKnown == true)
        {
            string hit = usage.CacheHitKnown ? $"{usage.CacheHitPercent:F1}%" : L.T("transcript_unavailable");
            yield return L.F("transcript_turn_tokens", usage.InputTokens, usage.OutputTokens, hit);
        }
        else if (usage?.RequestCount > 0)
            yield return L.F("transcript_partial_turn_tokens", usage.InputTokens, usage.OutputTokens);
        else
            yield return L.T("transcript_tokens_unavailable");

        if (usage?.CostKnown == true)
        {
            string snapshot = usage.PricingDate.Length > 0 ? " · " + L.F("transcript_pricing_snapshot", usage.PricingDate) : "";
            yield return (usage.CostSource == "recorded" ? L.F("transcript_cost_recorded", usage.CostUsd)
                : L.F("transcript_cost_estimated", usage.CostUsd)) + snapshot;
        }
        else
            yield return L.T("transcript_cost_unavailable");
    }

    static string CodeLabel(MessagePart part) => part.Language.Length > 0 ? L.T("transcript_code") + " · " + part.Language : L.T("transcript_code");

    sealed record CodeBlock(string Message, int Index, string Language, string Text);

    IEnumerable<CodeBlock> VisibleCode()
    {
        foreach (var (block, _, expanded) in VisibleBlocks())
        {
            if (block.Message == null || (TranscriptKinds.Folds(block.Kind) && !expanded)) continue;
            for (int index = 0; index < block.Parts.Count; index++)
                if (block.Parts[index] is { Kind: not "markdown", Text.Length: > 0 } part)
                    yield return new(block.Message.Id, index, part.Language, part.Text);
        }
    }

    public bool HasCode => VisibleCode().Any();

    public ContextMenuStrip? CopyCode(Action<string> copy)
    {
        var blocks = VisibleCode().ToArray();
        if (blocks.Length == 1)
        {
            copy(blocks[0].Text);
            return null;
        }
        if (blocks.Length == 0) return null;
        var openedIn = scope;
        var menu = new ContextMenuStrip { AccessibleName = L.T("transcript_copy_code_block") };
        for (int index = 0; index < blocks.Length; index++)
        {
            var block = blocks[index];
            string language = block.Language.Length > 0 ? Label(block.Language) : L.T("transcript_code");
            menu.Items.Add($"{index + 1}. {language} — {Label(block.Text)}", null, (_, _) =>
            {
                if (scope == openedIn && VisibleCode().Contains(block)) copy(block.Text);
            });
        }
        return menu;
    }

    static IEnumerable<(string Activity, ChatActivityRow Row)> Rows(ChatBlock block)
    {
        foreach (var row in block.ActivityRows) yield return (block.Id, row);
        foreach (var child in block.Children)
            foreach (var entry in Rows(child)) yield return entry;
    }

    static string Label(string text)
    {
        int length = Math.Min(text.Length, 60);
        if (length > 0 && length < text.Length && char.IsHighSurrogate(text[length - 1])) length--;
        string line = string.Join(" ", text[..length].Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries));
        return (length < text.Length ? line + "…" : line).Replace("&", "&&");
    }

    public ContextMenuStrip Menu(Action<Intent> send, Action redraw)
    {
        var menu = new ContextMenuStrip { Name = "TranscriptStepsMenu", AccessibleName = L.T("chat_work_steps") };
        var openedIn = scope;
        ChatBlock? Current(string id) => scope == openedIn ? chat?.Timeline.FirstOrDefault(b => b.Id == id && HasSteps(b)) : null;
        string prompt = "";
        int ordinal = 0;
        if (chat == null) return menu;
        foreach (var (b, work, visibleBody) in VisibleBlocks())
        {
            if (TranscriptKinds.Folds(b.Kind))
            {
                string action = b.Kind == "compact_context"
                    ? visibleBody ? L.T("transcript_hide_compacted") : L.T("transcript_show_compacted")
                    : visibleBody ? L.T("transcript_hide_reasoning") : L.T("transcript_show_reasoning");
                menu.Items.Add($"{++ordinal}. {action}" + (prompt.Length > 0 ? $" — {prompt}" : ""), null, (_, _) =>
                {
                    if (scope != openedIn || !VisibleBlocks().Any(e => e.Block.Kind == b.Kind &&
                        e.Block.Id == b.Id && e.Expanded == visibleBody)) return;
                    groups[b.Id] = !visibleBody;
                    redraw();
                });
                continue;
            }
            if (b.Id != work) continue;
            if (b.Message is { Role: "user" } message) prompt = Label(message.Text);
            if (!HasSteps(b)) continue;
            string label = $"{++ordinal}. {Label(b.Title)}";
            var group = new ToolStripMenuItem(prompt.Length > 0 ? $"{label} — {prompt}" : label);
            menu.Items.Add(group);
            bool expanded = IsOpen(b);
            group.DropDownItems.Add(expanded ? L.T("transcript_hide_steps") : L.T("transcript_show_steps"), null, (_, _) =>
            {
                if (Current(b.Id) is not {} live || IsOpen(live) != expanded) return;
                groups[live.Id] = !expanded;
                if (!expanded && live.Details == "unloaded")
                    send(new() { AgentLoadWork = new() { Block = live.Id } });
                redraw();
            });
            if (expanded && b.Details is "failed" or "unloaded")
                group.DropDownItems.Add(b.Details == "failed" ? L.T("transcript_retry_steps") : L.T("transcript_load_steps"), null, (_, _) => // i18n: step-load state id
                {
                    if (Current(b.Id) is {} live && IsOpen(live) && live.Details is "failed" or "unloaded")
                        send(new() { AgentLoadWork = new() { Block = live.Id } });
                });
            if (!expanded) continue;
            foreach (var (activity, row) in Rows(b))
            {
                var key = (b.Id, activity, row.Id);
                bool shown = tools.Contains(key);
                var tool = new ToolStripMenuItem(Label(row.Title)) { Checked = shown };
                tool.Click += (_, _) =>
                {
                    if (Current(b.Id) is not {} live || !IsOpen(live) ||
                        !Rows(live).Any(e => e.Activity == activity && e.Row.Id == row.Id)) return;
                    if (shown) tools.Remove(key); else tools.Add(key);
                    redraw();
                };
                group.DropDownItems.Add(tool);
            }
        }
        return menu;
    }
}
