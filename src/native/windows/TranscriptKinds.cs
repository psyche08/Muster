using Muster.App;
using Presentation = Muster.App.WorkDisplay.Types.Presentation;

namespace Muster.Windows;

// How the text transcript shows each block kind the core emits (ADR 0009).
// Rust decides every kind, title and default; this only picks the lines. The
// core's contract test lists the kinds (muster-app-core render/block_kinds.rs);
// TranscriptStepsTests mirrors it.
internal static class TranscriptKinds
{
    /// Shown as it is: the reader's row preference leaves this block without a heading to open or close (ADR 0010).
    public static bool Direct(ChatBlock block) => block.Presentation == Presentation.Direct;

    /// Blocks whose body folds under their heading. Rust sends the reader's choice for each row; a block without
    /// one keeps the way of its kind. A question always shows its choices, as on the Mac.
    public static bool Folds(ChatBlock block) => block.Kind switch
    {
        "compact_context" => true,
        "reasoning" => !Direct(block),
        "message" => block.Message is not { Questions.Count: > 0 } && block.Presentation is (Presentation.Expanded or Presentation.Collapsed),
        _ => false
    };

    /// The block's first line: Rust's title, or a label for what has none.
    public static string Heading(ChatBlock block) => block.Kind switch
    {
        "compact_context" => L.T("transcript_context_compacted"),
        "reasoning" or "activity" when Direct(block) => "",
        "message" when Folds(block) => Opening(block.Message),
        _ => block.Title
    };

    // The first line of a folded message names it, as on the Mac. One with only pictures is named by its author.
    static string Opening(Muster.V1.AgentMessage message)
    {
        foreach (var line in message.Text.AsSpan().EnumerateLines())
            if (!line.IsWhiteSpace()) return TranscriptSteps.Short(line.Trim().ToString());
        return Author(message.Role);
    }

    public static string Author(string role) =>
        role switch { "user" => L.T("transcript_you"), "assistant" => L.T("transcript_assistant"), _ => role };

    /// A heading is secondary to the conversation, except where it is the block's own subject. Only
    /// Rust's tone marks a send that needs attention, never the title's words (ADR 0018).
    public static TextStyle HeadingStyle(ChatBlock block) => block.Kind switch
    {
        "working" or "activity" or "reasoning" or "compact_context" or TranscriptSteps.Merge => TextStyle.WorkHeading,
        "message" when Folds(block) => TextStyle.WorkHeading,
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
