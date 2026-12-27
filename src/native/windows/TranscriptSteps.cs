using Muster.App;

namespace Muster.Windows;

// One disclosure of a turn: a group, or a tool row inside its activity group. A working group's
// kind is its phase, so one opened while the turn ran follows the Worked default once it ends (ADR 0010).
internal readonly record struct StepKey(string Work, string Kind, string Id, string Tool = "");

// A drawn line that opens or closes something, with the conversation and the state it was drawn in.
internal sealed record TranscriptToggle(int Line, object Scope, StepKey Key, bool Open);

// The core supplies ordered blocks, tool/result pairing, status and lazy detail state.
internal sealed partial class TranscriptSteps
{
    ChatView? chat;
    object scope = new();
    readonly Dictionary<StepKey, bool> choices = new();
    readonly HashSet<string> requested = new();
    string opening = "";

    /// <summary>The steps of a group opened by a click are on their way, or came with this view.
    /// Its heading stays where it was clicked.</summary>
    public bool HoldsPlace { get; private set; }

    public void Display(ChatView? next)
    {
        if (chat?.DeviceId != next?.DeviceId || chat?.Session?.Id != next?.Session?.Id)
        {
            choices.Clear();
            requested.Clear();
            expandedDiffs.Clear();
            scope = new();
            opening = "";
        }
        chat = next;
        HoldsPlace = opening.Length > 0;
        if (chat?.Timeline.Any(b => b.Id == opening && b.Details is "unloaded" or "loading") != true) opening = ""; // i18n: step-load state ids
        // Rust took the request. Steps it drops later may be asked for again.
        requested.RemoveWhere(id => chat?.Timeline.Any(b => b.Id == id && b.Details == "unloaded") != true);
    }

    static bool HasSteps(ChatBlock b) =>
        b.Kind == "working" && (b.Children.Count > 0 || b.Details.Length > 0)
        || b.Kind == "activity" && b.ActivityRows.Count > 0;
    static bool Discloses(ChatBlock b) => HasSteps(b) || TranscriptKinds.Folds(b.Kind);
    public bool HasStepsMenu => VisibleBlocks().Any(e => Discloses(e.Block));

    // Rust's token label and a running turn's clock beside its Working title
    // (ADR 0010). Rust leaves out what it does not know; only the clock is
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

    static StepKey Key(ChatBlock b, string work) =>
        new(work, b.Kind != "working" ? b.Kind : b.Completed ? "worked" : "working", b.Id); // i18n: disclosure phase ids
    static StepKey Key(ChatBlock activity, string work, ChatActivityRow row) => new(work, "tool", activity.Id, row.Id);
    bool IsOpen(ChatBlock b, string work) => choices.GetValueOrDefault(Key(b, work), b.DefaultExpanded);
    static string Chevron(bool open) => open ? "  ▾" : "  ▸";

    // Rust chose the row; an unknown status adds nothing.
    static string StepLine(ChatActivityRow row) =>
        AgentSidebar.ActivityLabel(row.Status) is { Length: > 0 } status ? $"{row.Title} · {status}" : row.Title;
    static TextStyle StepStyle(ChatActivityRow row) =>
        row.Status is "failed" or "interrupted" ? TextStyle.WorkDetail | TextStyle.Attention : TextStyle.WorkDetail;

    static void Mark(List<TranscriptStyle>? styles, int line, string text, TextStyle style) =>
        styles?.Add(new(line, 0, text.ReplaceLineEndings("\n").Length, style));

    public void AppendTo(List<string> lines, List<TranscriptPicture> images, List<TranscriptBlock>? blocks = null,
        List<TranscriptLink>? links = null, HashSet<int>? speakers = null, List<TranscriptStyle>? styles = null,
        bool compactMessages = false, List<TranscriptToggle>? toggles = null)
    {
        void Line(string text, TextStyle style)
        {
            if (style != TextStyle.Normal) Mark(styles, lines.Count, text, style);
            lines.Add(text);
        }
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
            if (heading.Length > 0)
            {
                if (Discloses(block))
                {
                    toggles?.Add(new(lines.Count, scope, Key(block, work), expanded));
                    heading += Chevron(expanded);
                }
                Line(heading, TranscriptKinds.HeadingStyle(block));
            }
            if (block.Kind == "working" && !expanded)
                foreach (var row in block.StepPreview)
                {
                    toggles?.Add(new(lines.Count, scope, Key(block, work), false));
                    Line(StepLine(row), StepStyle(row));
                }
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
                foreach (var picture in Pictures(message, lines.Count)) images.Add(picture);
            if (!TranscriptKinds.Body(block)) continue;
            foreach (var text in Block(block, work, expanded, lines, links, styles, toggles)) lines.Add(text);
        }
    }

    IEnumerable<(ChatBlock Block, string Work, bool Expanded)> VisibleBlocks()
    {
        if (chat == null) yield break;
        foreach (var root in chat.Timeline)
            foreach (var entry in Walk(root, root.Id)) yield return entry;

        IEnumerable<(ChatBlock, string, bool)> Walk(ChatBlock block, string work)
        {
            bool expanded = !Discloses(block) || IsOpen(block, work);
            yield return (block, work, expanded);
            if (!expanded) yield break;
            foreach (var child in block.Children)
                foreach (var entry in Walk(child, work)) yield return entry;
        }
    }

    IEnumerable<string> Block(ChatBlock b, string work, bool expanded, List<string> lines, List<TranscriptLink>? links,
        List<TranscriptStyle>? styles, List<TranscriptToggle>? toggles)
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
            if (summary.Usage is { Changes.Count: > 0 and var changed }) yield return L.F("worktree_changed_files", changed);
            if (summary.Usage?.ChangesIncomplete == true) yield return L.T("worktree_changes_unavailable");
            if (!b.ChangesOnly)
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
            if (b.Parts.Any(p => p.Chinese.Length > 0))
            {
                foreach (var (text, style, markdown) in Paired(b))
                {
                    // Markdown brings its own spans, so its paragraph's gap is an empty one.
                    if (markdown && style != TextStyle.Normal) styles?.Add(new(lines.Count, 0, 0, style));
                    yield return markdown ? Prose(text, "") : Styled(text.ReplaceLineEndings(Environment.NewLine), style);
                }
            }
            else if (b.Parts.Any(p => p.Kind != "markdown"))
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
            if (b.TranslationError.Length > 0)
            {
                Mark(styles, lines.Count, b.TranslationError, TextStyle.Notice | TextStyle.Attention);
                yield return b.TranslationError;
            }
        }
        if (!expanded) yield break;
        string Detail(string value, TextStyle style = TextStyle.WorkDetail)
        {
            Mark(styles, lines.Count, value, style);
            return value;
        }
        // An open group asks for its steps once it is in view.
        if (b.Details is "unloaded" or "loading") yield return Detail(L.T("transcript_loading_steps")); // i18n: step-load state ids
        if (b.Details == "failed") yield return Detail(b.DetailsError);
        foreach (var row in b.ActivityRows)
        {
            var key = Key(b, work, row);
            bool more = HasMore(row), open = more && choices.GetValueOrDefault(key);
            if (more) toggles?.Add(new(lines.Count, scope, key, open));
            yield return Detail(more ? StepLine(row) + Chevron(open) : StepLine(row), StepStyle(row));
            if (!open) continue;
            if (row.ToolName.Length > 0) yield return Detail(row.ToolName);
            if (row.Detail.Length > 0) yield return Detail(row.Detail);
            if (row.Output.Length > 0) yield return Detail(L.T("transcript_output") + "\r\n" + row.Output);
        }
    }

    static bool HasMore(ChatActivityRow row) => row.ToolName.Length > 0 || row.Detail.Length > 0 || row.Output.Length > 0;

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

    static string Label(string text)
    {
        int length = Math.Min(text.Length, 60);
        if (length > 0 && length < text.Length && char.IsHighSurrogate(text[length - 1])) length--;
        string line = string.Join(" ", text[..length].Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries));
        return (length < text.Length ? line + "…" : line).Replace("&", "&&");
    }

    static Intent LoadWork(string block) => new() { AgentLoadWork = new() { Block = block } };

    // Everything on screen that opens or closes, in the state it is drawn in.
    IEnumerable<(StepKey Key, bool Open, ChatBlock Block)> Disclosures()
    {
        foreach (var (block, work, expanded) in VisibleBlocks())
        {
            if (Discloses(block)) yield return (Key(block, work), expanded, block);
            if (!expanded) continue;
            foreach (var row in block.ActivityRows.Where(HasMore))
                yield return (Key(block, work, row), choices.GetValueOrDefault(Key(block, work, row)), block);
        }
    }

    /// <summary>Opens or closes what a heading, a preview line or a menu item named, while it still is as it was drawn.</summary>
    public void Toggle(TranscriptToggle toggle, Action<Intent> send, Action redraw, bool clicked = false)
    {
        if (toggle.Scope != scope ||
            Disclosures().FirstOrDefault(d => d.Key == toggle.Key && d.Open == toggle.Open).Block is not {} block) return;
        choices[toggle.Key] = !toggle.Open;
        if (clicked) opening = toggle.Open ? "" : block.Id;
        if (!toggle.Open && block.Details == "unloaded" && requested.Add(block.Id)) send(LoadWork(block.Id));
        redraw();
    }

    /// <summary>The open groups on screen whose steps nobody has asked for. A failed load waits for the reader's Retry.</summary>
    public IReadOnlyList<string> StepsToLoad(IEnumerable<string> inView)
    {
        var waiting = chat?.Timeline.Where(b => b.Kind == "working" && b.Details == "unloaded" && !requested.Contains(b.Id)
            && IsOpen(b, b.Id)).Select(b => b.Id).ToArray();
        if (waiting is not { Length: > 0 }) return [];
        var load = waiting.Intersect(inView).ToArray();
        requested.UnionWith(load);
        return load;
    }

    public ContextMenuStrip Menu(Action<Intent> send, Action redraw)
    {
        var menu = new ContextMenuStrip { Name = "TranscriptStepsMenu", AccessibleName = L.T("chat_work_steps") };
        var openedIn = scope;
        EventHandler Flip(StepKey key, bool open) => (_, _) => Toggle(new(0, openedIn, key, open), send, redraw);
        string prompt = "";
        int ordinal = 0;
        ToolStripMenuItem? group = null;
        foreach (var (b, work, expanded) in VisibleBlocks())
        {
            var key = Key(b, work);
            if (TranscriptKinds.Folds(b.Kind))
            {
                string action = b.Kind == "compact_context"
                    ? expanded ? L.T("transcript_hide_compacted") : L.T("transcript_show_compacted")
                    : expanded ? L.T("transcript_hide_reasoning") : L.T("transcript_show_reasoning");
                menu.Items.Add($"{++ordinal}. {action}" + (prompt.Length > 0 ? $" — {prompt}" : ""), null, Flip(key, expanded));
                continue;
            }
            if (b.Id == work)
            {
                if (b.Message is { Role: "user" } message) prompt = Label(message.Text);
                if (!HasSteps(b)) continue;
                string label = $"{++ordinal}. {Label(b.Title)}";
                group = new ToolStripMenuItem(prompt.Length > 0 ? $"{label} — {prompt}" : label);
                menu.Items.Add(group);
                group.DropDownItems.Add(expanded ? L.T("transcript_hide_steps") : L.T("transcript_show_steps"), null, Flip(key, expanded));
                if (expanded && b.Details is "failed" or "unloaded")
                    group.DropDownItems.Add(b.Details == "failed" ? L.T("transcript_retry_steps") : L.T("transcript_load_steps"), null, (_, _) => // i18n: step-load state id
                    {
                        if (openedIn == scope && Disclosures().Any(d => d.Key == key && d.Open && d.Block.Details is "failed" or "unloaded"))
                            send(LoadWork(b.Id));
                    });
            }
            else if (!HasSteps(b) || group == null) continue;
            else AddItem(b.Title, key, expanded);
            if (!expanded) continue;
            foreach (var row in b.ActivityRows.Where(HasMore))
                AddItem(row.Title, Key(b, work, row), choices.GetValueOrDefault(Key(b, work, row)));
        }
        return menu;

        void AddItem(string title, StepKey key, bool open)
        {
            var item = new ToolStripMenuItem(Label(title)) { Checked = open };
            item.Click += Flip(key, open);
            group!.DropDownItems.Add(item);
        }
    }
}
