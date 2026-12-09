package dev.linsheng.muster.app

/**
 * The component that draws a timeline block, by the kind Shared Rust gave it
 * (ADR 0416). Rust decides every kind, title and default; this only picks
 * the view, so each kind the core emits is drawn on purpose. The core's
 * contract test lists the kinds (muster-app-core `render/block_kinds.rs`);
 * `BlockPresentationTest` mirrors it. A kind from a newer core shows as its
 * message.
 */
enum class BlockPresentation {
    MESSAGE, WORKING, ACTIVITY, REASONING, DIFF, NOTICE, SUMMARY, COMPACT_CONTEXT, PROVIDER_CARD, ADMITTED_SEND,
}

fun blockPresentation(kind: String): BlockPresentation = when (kind) {
    "working" -> BlockPresentation.WORKING
    "activity" -> BlockPresentation.ACTIVITY
    "reasoning" -> BlockPresentation.REASONING
    "diff" -> BlockPresentation.DIFF
    "notice" -> BlockPresentation.NOTICE
    "summary" -> BlockPresentation.SUMMARY
    "compact_context" -> BlockPresentation.COMPACT_CONTEXT
    "provider_card" -> BlockPresentation.PROVIDER_CARD
    "admitted_send" -> BlockPresentation.ADMITTED_SEND
    else -> BlockPresentation.MESSAGE
}

/** Inside a Worked group: tool groups, reasoning and notices; anything else shows as its message. */
fun workingChildPresentation(kind: String): BlockPresentation = when (val shown = blockPresentation(kind)) {
    BlockPresentation.ACTIVITY, BlockPresentation.REASONING, BlockPresentation.NOTICE -> shown
    else -> BlockPresentation.MESSAGE
}
