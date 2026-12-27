using Muster.App;
using ReplyAction = Muster.App.TranslationAction.Types.Action;

namespace Muster.Windows;

// Translation and read-aloud in the conversation (ADR 0010 section 5a). Rust pairs the
// paragraphs and says which replies can be translated, corrected or read aloud.
internal sealed partial class TranscriptSteps
{
    // The text of a message: a prompt is plain text and a reply is Markdown. Rust splits a reply that is to be
    // translated into its paragraphs, so they stand apart in the same way before, with and without their Chinese.
    static IEnumerable<string> Prose(ChatBlock block, List<string> lines, List<TranscriptLink>? links, List<TranscriptStyle>? styles)
    {
        bool prompt = block.Message.Role == "user", next = false;
        var role = prompt ? TextStyle.Prompt : TextStyle.Normal;
        // The first line of the next part opens a paragraph.
        TextStyle Gap()
        {
            var gap = next ? TextStyle.Paragraph : TextStyle.Normal;
            next = false;
            return gap;
        }
        string Plain(string text, TextStyle style)
        {
            if ((role | style) != TextStyle.Normal) Mark(styles, lines.Count, text, role | style);
            return text;
        }
        // Markdown brings its own spans, so its gap is an empty one before them.
        void Open()
        {
            var gap = Gap();
            if (gap != TextStyle.Normal) styles?.Add(new(lines.Count, 0, 0, gap));
        }
        string Source(string text)
        {
            if (prompt) return Plain(text.Trim('\r', '\n').ReplaceLineEndings(Environment.NewLine), Gap());
            // Unchanged, so that the text is parsed once. Markdown drops the blank lines around it.
            Open();
            return links == null ? text : MarkdownLinks.Display(text, "", lines.Count, links, styles);
        }
        string Chinese(string text)
        {
            Open();
            return MarkdownLinks.Translation(text, lines.Count, styles, prompt ? role : TextStyle.Translation);
        }

        bool HasTable(MessagePart part) => !prompt && part.Comparison.Count > 0;
        if (!block.Parts.Any(p => p.Kind != "markdown" || p.Chinese.Length > 0 || HasTable(p)) && (prompt || block.Parts.Count < 2))
        {
            yield return prompt ? Plain(block.Message.Text, TextStyle.Normal) : Source(block.Message.Text);
            yield break;
        }
        bool only = block.Parts[0].TranslationOnly;
        foreach (var part in block.Parts)
        {
            // Any kind but Markdown (code, mermaid, a later kind) shows as code.
            if (part.Kind != "markdown")
            {
                yield return Plain(CodeLabel(part), Gap());
                yield return Plain(part.Text.TrimEnd('\r', '\n').ReplaceLineEndings(Environment.NewLine), TextStyle.Code);
                next = true;
                continue;
            }
            // The Chinese of a prompt is what the reader wrote, so it comes first; a reply's follows its source.
            bool translated = part.Chinese.Length > 0, table = HasTable(part);
            if (prompt && translated) yield return Chinese(part.Chinese);
            if (!only || !translated && !table) yield return Source(part.Text);
            if (table)
            {
                Open();
                yield return MarkdownLinks.Table(part.Comparison, lines.Count, styles, TextStyle.Translation);
            }
            if (!prompt && translated) yield return Chinese(part.Chinese);
            next = true;
        }
    }

    // What nobody has translated yet, wherever it is. Rust looks at the newest messages by itself.
    static IEnumerable<string> Untranslated(IEnumerable<ChatBlock> blocks) => blocks.SelectMany(b =>
        b.TranslationPending && b.Message != null ? Untranslated(b.Children).Prepend(b.Message.Id) : Untranslated(b.Children));

    readonly HashSet<string> asked = new();

    /// <summary>Asks for the messages on screen that wait for a translation: each once, until Rust says otherwise.</summary>
    public IReadOnlyList<Intent> TranslationsToAsk(IEnumerable<string> inView)
    {
        var waiting = VisibleBlocks().Where(e => e.Expanded && e.Block is { TranslationPending: true, Message.Id.Length: > 0 }
            && !asked.Contains(e.Block.Message.Id)).Select(e => e.Block).ToArray();
        if (waiting.Length == 0) return [];
        var shown = inView.ToHashSet();
        var ask = waiting.Where(b => shown.Contains(b.Id)).Select(b => b.Message.Id).ToArray();
        asked.UnionWith(ask);
        return [.. ask.Select(id => Translation(ReplyAction.Visible, id))];
    }

    Intent Translation(ReplyAction action, string message) => new() { TranslationAction = new() { Action = action,
        Device = chat!.DeviceId, Session = chat.Session.Id, MessageId = message } };

    // Folded reasoning offers nothing until its text is shown. A closed message keeps its actions, as on the Mac.
    IEnumerable<ChatBlock> Replies() => VisibleBlocks()
        .Where(e => (e.Expanded || e.Block.Kind == "message") && e.Block.Message != null && (e.Block.CanSpeak || e.Block.CanAdjust)).Select(e => e.Block);

    public bool HasReplyActions => Replies().Any();

    /// <summary>What can be done with each reply on screen, newest first; a single reply's choices need no submenu.</summary>
    public ContextMenuStrip ReplyMenu(Action<Intent> send, Action<string, string> adjust)
    {
        var menu = new ContextMenuStrip { Name = "TranscriptReplyMenu", AccessibleName = L.T("translation_reply_menu") };
        var openedIn = scope;
        var replies = Replies().Reverse().ToArray();
        for (int index = 0; index < replies.Length; index++)
        {
            var reply = replies[index];
            string id = reply.Message.Id;
            var items = menu.Items;
            if (replies.Length > 1)
            {
                var group = new ToolStripMenuItem($"{index + 1}. {Label(reply.Message.Text)}");
                menu.Items.Add(group);
                items = group.DropDownItems;
            }
            // The conversation can move on, or lose its host's services, while the menu is open.
            void Item(string text, Func<ChatBlock, bool> offered, Action<ChatBlock> act)
            {
                if (offered(reply)) items.Add(text, null, (_, _) =>
                {
                    if (scope == openedIn && Replies().FirstOrDefault(b => b.Message.Id == id && offered(b)) is {} live) act(live);
                });
            }
            void Ask(ReplyAction action) => send(Translation(action, id));
            Item(L.T("translation_read_aloud"), b => b.CanSpeak, _ => Ask(ReplyAction.Speak));
            Item(L.T("translation_retry"), b => b.CanAdjust, _ => Ask(ReplyAction.Retry));
            Item(L.T("translation_adjust_term"), b => b.CanEditTerms, b => adjust(id, b.Message.Text));
        }
        return menu;
    }
}
