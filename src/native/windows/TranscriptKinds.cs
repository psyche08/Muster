using Muster.App;

namespace Muster.Windows;

// How the text transcript shows each block kind the core emits (ADR 0009).
// Rust decides every kind, title and default; this only picks the lines. The
// core's contract test lists the kinds (muster-app-core render/block_kinds.rs);
// TranscriptStepsTests mirrors it.
internal static class TranscriptKinds
{
    /// Blocks whose body stays folded under their heading until the reader opens it from the steps menu.
    public static bool Folds(string kind) => kind is "reasoning" or "compact_context";

    /// The block's first line: Rust's title, or a label for compacted context, which has none.
    public static string Heading(ChatBlock block) => block.Kind == "compact_context" ? L.T("transcript_context_compacted") : block.Title;

    /// A heading is secondary to the conversation, except where it is the block's own subject. Only
    /// Rust's tone marks a send that needs attention, never the title's words (ADR 0018).
    public static TextStyle HeadingStyle(ChatBlock block) => block.Kind switch
    {
        "working" or "activity" or "reasoning" or "compact_context" => TextStyle.WorkHeading,
        "notice" => TextStyle.Notice,
        "admitted_send" => TextStyle.Notice | TextStyle.Trailing | (block.Tone is "attention" or "failed" ? TextStyle.Attention : TextStyle.Normal),
        _ => TextStyle.Normal
    };

    /// Whether the author's name precedes the body. A notice, a turn summary, a diff and compacted context have none.
    public static bool Speaker(string kind) => kind is not ("summary" or "diff" or "notice" or "compact_context");

    /// Whether the body follows the heading. A notice's title already is its text.
    public static bool Body(ChatBlock block) =>
        block.Kind != "notice" || block.Message is not {} message || message.Text.Trim() != block.Title.Trim();
}
