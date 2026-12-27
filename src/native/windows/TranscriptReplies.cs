using Muster.App;
using ReplyAction = Muster.App.TranslationAction.Types.Action;

namespace Muster.Windows;

// Translation and read-aloud in the conversation (ADR 0010 section 5a). Rust pairs the
// paragraphs and says which replies can be translated, corrected or read aloud.
internal sealed partial class TranscriptSteps
{
    // The Chinese of a prompt is what the reader wrote, so it comes first; a reply's follows its
    // source. It is plain text: never Markdown, a link or a command.
    static IEnumerable<(string Text, TextStyle Style, bool Markdown)> Paired(ChatBlock block)
    {
        bool prompt = block.Message.Role == "user";
        var gap = TextStyle.Normal;
        foreach (var part in block.Parts)
        {
            string text = part.Text.Trim('\r', '\n');
            if (part.Kind != "markdown")
            {
                yield return (CodeLabel(part), gap, false);
                yield return (part.Text.TrimEnd('\r', '\n'), TextStyle.Code, false);
            }
            else if (prompt)
            {
                if (part.Chinese.Length > 0) yield return (part.Chinese, gap, false);
                yield return (text, part.Chinese.Length > 0 ? TextStyle.Normal : gap, false);
            }
            else
            {
                yield return (text, gap, true);
                if (part.Chinese.Length > 0) yield return (part.Chinese, TextStyle.Translation, false);
            }
            gap = TextStyle.Paragraph;
        }
    }

    // A folded reply offers nothing until its text is shown.
    IEnumerable<ChatBlock> Replies() => VisibleBlocks()
        .Where(e => e.Expanded && e.Block.Message != null && (e.Block.CanSpeak || e.Block.CanAdjust)).Select(e => e.Block);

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
            void Ask(ReplyAction action) => send(new() { TranslationAction = new() { Action = action,
                Device = chat!.DeviceId, Session = chat.Session.Id, MessageId = id } });
            Item(L.T("translation_read_aloud"), b => b.CanSpeak, _ => Ask(ReplyAction.Speak));
            Item(L.T("translation_retry"), b => b.CanAdjust, _ => Ask(ReplyAction.Retry));
            Item(L.T("translation_adjust_term"), b => b.CanAdjust, b => adjust(id, b.Message.Text));
        }
        return menu;
    }
}
