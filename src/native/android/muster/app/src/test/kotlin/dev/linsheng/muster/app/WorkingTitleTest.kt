package dev.linsheng.muster.app

import muster.app.ChatBlock
import muster.app.ChatTurnProgress
import org.junit.Assert.assertEquals
import org.junit.Test

/** The running turn's clock and Rust's token label beside its Working title (ADR 0411). */
class WorkingTitleTest {
    @Test fun elapsedTimeIsCompactAndNeverNegative() {
        assertEquals(
            listOf("0s", "0s", "45s", "1m 12s", "59m 59s", "1h 0m", "2h 5m"),
            listOf(-3L, 0L, 45L, 72L, 3599L, 3600L, 7510L).map(::elapsedLabel),
        )
    }

    @Test fun titleLeavesOutWhatRustDoesNotKnow() {
        val now = 1_700_000_072L
        val working = ChatBlock.newBuilder().setKind("working").setTitle("Working").build()
        assertEquals("Working", workingTitle(working, now))
        fun with(started: Long, tokens: String) = working.toBuilder()
            .setProgress(ChatTurnProgress.newBuilder().setStartedUnix(started).setTokensLabel(tokens)).build()
        assertEquals("Working · 1m 12s", workingTitle(with(1_700_000_000L, ""), now))
        assertEquals("Working · 1m 12s · 3.4k tokens", workingTitle(with(1_700_000_000L, "3.4k tokens"), now))
        assertEquals("Working · 3.4k tokens", workingTitle(with(0L, "3.4k tokens"), now))
    }
}
