package dev.linsheng.muster.app

import muster.app.ChatBlock
import muster.app.ChatTurnProgress
import org.junit.Assert.assertEquals
import org.junit.Test

/** Rust's token label and the running turn's clock beside its Working title (ADR 0411). */
class WorkingTitleTest {
    @Test fun elapsedTimeIsAStopwatchAndNeverNegative() {
        assertEquals(
            listOf("0:00", "0:00", "0:45", "1:12", "59:59", "1:00:00", "2:05:10", "10:00:00"),
            listOf(-3L, 0L, 45L, 72L, 3599L, 3600L, 7510L, 36_000L).map(::elapsedLabel),
        )
    }

    @Test fun titleLeavesOutWhatRustDoesNotKnow() {
        val now = 1_700_000_072L
        val working = ChatBlock.newBuilder().setKind("working").setTitle("Working").build()
        assertEquals("Working", workingTitle(working, now))
        fun with(started: Long, tokens: String) = working.toBuilder()
            .setProgress(ChatTurnProgress.newBuilder().setStartedUnix(started).setTokensLabel(tokens)).build()
        assertEquals("Working · 1:12", workingTitle(with(1_700_000_000L, ""), now))
        assertEquals("Working · 3.4k tokens · 1:12", workingTitle(with(1_700_000_000L, "3.4k tokens"), now))
        assertEquals("Working · 3.4k tokens", workingTitle(with(0L, "3.4k tokens"), now))
    }
}
