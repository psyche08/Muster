package dev.linsheng.muster.app

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.linsheng.muster.core.MusterCore
import muster.app.ChatBlock
import muster.app.ChatDiffFile
import muster.app.ChatDiffLine

// Timeline blocks beyond messages and tool groups (ADR 0416). Shared Rust
// gives each its kind, title and default; these views only draw them.

/** Recorded reasoning: one quiet row, folded until the reader opens it. */
@Composable
fun ReasoningRow(block: ChatBlock, core: MusterCore?) {
    var expanded by remember(block.id) { mutableStateOf(block.defaultExpanded) }
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(
            Modifier.fillMaxWidth().clickable { expanded = !expanded }.padding(vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(block.title, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, color = secondary, maxLines = 1)
            Chevron(expanded)
        }
        if (expanded) ChatMarkdown(block.message.text, core, Modifier.fillMaxWidth().padding(start = 12.dp))
    }
}

/** How a turn ended, or what a group leaves out: Rust's words as a caption. */
@Composable
fun SessionNotice(block: ChatBlock) {
    Text(block.title, Modifier.fillMaxWidth().padding(vertical = 4.dp), style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant)
}

/** A provider's card (a plan, a chapter, a file): its title over its body. */
@Composable
fun ProviderCard(block: ChatBlock, core: MusterCore?) {
    Column(
        Modifier.fillMaxWidth().background(Color(0x0F808080), RoundedCornerShape(12.dp)).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(block.title, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        MessageBubble(block.message, core, block.partsList)
    }
}

/** A message this app sent that the conversation does not account for yet, under Rust's word for where it stands. */
@Composable
fun AdmittedSendRow(block: ChatBlock, core: MusterCore?) {
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Box(Modifier.alpha(0.85f)) { MessageBubble(block.message, core) }
        Text(block.title, Modifier.padding(end = 4.dp), style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.End)
    }
}

/** A recorded file change: one card per file Rust parsed, or the raw text when it parsed none. */
@Composable
fun DiffFiles(block: ChatBlock, core: MusterCore?) {
    if (block.diffsCount == 0) {
        MessageBubble(block.message, core, block.partsList)
        return
    }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        block.diffsList.forEach { file -> key(file.id) { DiffFileCard(file) } }
    }
}

/** One file's counts, and on demand its lines as Rust bounded them. */
@Composable
fun DiffFileCard(file: ChatDiffFile) {
    var expanded by remember(file.id) { mutableStateOf(false) }
    val small = MaterialTheme.typography.bodySmall
    Column(
        Modifier.fillMaxWidth().border(1.dp, Color(0x26808080), RoundedCornerShape(10.dp))
            .background(Color(0x0F808080), RoundedCornerShape(10.dp)),
    ) {
        Row(
            Modifier.fillMaxWidth().clickable { expanded = !expanded }.padding(10.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(file.path, Modifier.weight(1f), fontFamily = FontFamily.Monospace, style = small, maxLines = 2,
                overflow = TextOverflow.Ellipsis)
            Text("+${file.added}", fontFamily = FontFamily.Monospace, style = small, color = Color(0xFF43A047))
            Text("−${file.removed}", fontFamily = FontFamily.Monospace, style = small, color = Color(0xFFC62828))
            Chevron(expanded)
        }
        if (expanded) {
            Column(Modifier.fillMaxWidth().heightIn(max = 320.dp).verticalScroll(rememberScrollState()).padding(bottom = 8.dp)) {
                file.linesList.forEach { line -> DiffLineRow(line) }
            }
            if (file.truncated) {
                Text(stringResource(R.string.chat_preview_shortened), Modifier.padding(10.dp), style = small, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

@Composable
private fun DiffLineRow(line: ChatDiffLine) {
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    val small = MaterialTheme.typography.labelSmall
    val tint = when (line.kind) {
        "add" -> Color(0x1F43A047)
        "delete" -> Color(0x1FC62828)
        else -> Color.Transparent
    }
    Row(Modifier.fillMaxWidth().background(tint).padding(horizontal = 10.dp, vertical = 1.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(if (line.oldLine == 0) "" else "${line.oldLine}", Modifier.width(36.dp), fontFamily = FontFamily.Monospace,
            style = small, color = secondary, textAlign = TextAlign.End)
        Text(if (line.newLine == 0) "" else "${line.newLine}", Modifier.width(36.dp), fontFamily = FontFamily.Monospace,
            style = small, color = secondary, textAlign = TextAlign.End)
        Text(when (line.kind) { "add" -> "+"; "delete" -> "−"; else -> " " }, Modifier.width(10.dp),
            fontFamily = FontFamily.Monospace, style = small)
        Text(line.text, Modifier.weight(1f), fontFamily = FontFamily.Monospace, style = small,
            color = if (line.kind == "meta") secondary else Color.Unspecified)
    }
}
