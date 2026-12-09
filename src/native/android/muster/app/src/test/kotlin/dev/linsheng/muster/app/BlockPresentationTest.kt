package dev.linsheng.muster.app

import muster.app.ChatBlock
import org.junit.Assert.assertEquals
import org.junit.Test

/** Every block kind the core emits is drawn on purpose (muster-app-core `render/block_kinds.rs`, ADR 0416). */
class BlockPresentationTest {
    /** The core's `CHAT_BLOCK_KINDS`. */
    private val kinds = listOf(
        "message", "working", "activity", "reasoning", "diff", "notice", "summary", "compact_context", "provider_card",
        "admitted_send",
    )

    /** The core's `WORKING_CHILD_KINDS`. */
    private val childKinds = listOf("message", "reasoning", "activity", "notice")

    private fun block(kind: String): ChatBlock = ChatBlock.newBuilder().setId("synthetic-$kind").setKind(kind)
        .setTitle("Synthetic title").build()

    @Test fun everyCoreKindHasItsOwnPresentation() {
        val shown = kinds.map { blockPresentation(block(it).kind) }
        assertEquals("one component per kind", kinds.size, shown.toSet().size)
        assertEquals("no component is left without a kind", BlockPresentation.values().toSet(), shown.toSet())
        assertEquals(BlockPresentation.MESSAGE, blockPresentation("message"))
    }

    @Test fun workingGroupsDrawReasoningNoticesAndToolsInPlace() {
        assertEquals(
            listOf(BlockPresentation.MESSAGE, BlockPresentation.REASONING, BlockPresentation.ACTIVITY, BlockPresentation.NOTICE),
            childKinds.map { workingChildPresentation(block(it).kind) },
        )
    }

    @Test fun aKindFromANewerCoreShowsItsMessage() {
        assertEquals(BlockPresentation.MESSAGE, blockPresentation(block("synthetic_future_kind").kind))
        assertEquals(BlockPresentation.MESSAGE, workingChildPresentation("diff"))
    }
}
