package dev.linsheng.muster.app

import android.content.Context
import android.graphics.BitmapFactory
import android.net.Uri
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.InsertDriveFile
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.SmallFloatingActionButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import com.google.protobuf.ByteString
import dev.linsheng.muster.app.input.MusterTextField
import dev.linsheng.muster.core.MusterCore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import muster.app.ChatBlock
import muster.app.ChatView
import muster.app.QueuedMessagesView
import muster.app.Screen
import muster.app.UnconfirmedSend
import muster.app.ViewModel
import muster.app.chatDraft
import muster.v1.AgentAttachment
import muster.v1.AgentMessage
import muster.v1.AgentSession
import muster.v1.InteractionAction
import muster.v1.InteractionQuestion
import muster.v1.PendingInteraction
import muster.v1.QuestionAnswer
import muster.v1.agentAttachment
import muster.v1.questionAnswer
import muster.v1.VoiceInputStatus
import java.io.ByteArrayOutputStream
import java.text.NumberFormat
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.UUID
import kotlin.math.max
import kotlin.math.min

// Agent sessions: the list across devices, and the conversation with one
// session or desktop chat. The core builds the timeline (messages, grouped
// tool activity, turn summaries) and owns every send and answer; this file
// draws them and collects the user's input. Options shown for an interaction
// are exactly what the provider offered (SECURITY I7).

/**
 * "Mon DD HH:MM:SS" in local time. [pattern] is the catalog's
 * `chat_stamp_pattern` ("12月9日 14:03:22" in Chinese); its last space
 * separates the time from the day.
 */
fun stamp(unix: Long, pattern: String = "MMM d HH:mm:ss"): String = SimpleDateFormat(pattern, Locale.US).format(Date(unix * 1000))

private fun grouped(n: Long): String = NumberFormat.getIntegerInstance(Locale.US).format(n)

/** "now", "5 min. ago", "3 hr. ago", "2 days ago" or a date. */
@Composable
fun relativeTime(unix: Long): String {
    if (unix <= 0) return ""
    val seconds = max(0L, System.currentTimeMillis() / 1000 - unix)
    return when {
        seconds < 60 -> stringResource(R.string.time_now)
        seconds < 3600 -> stringResource(R.string.time_minutes_ago, seconds / 60)
        seconds < 86400 -> stringResource(R.string.time_hours_ago, seconds / 3600)
        seconds < 2 * 86400 -> stringResource(R.string.time_one_day_ago)
        seconds < 7 * 86400 -> stringResource(R.string.time_days_ago, seconds / 86400)
        else -> SimpleDateFormat("yyyy-MM-dd", Locale.US).format(Date(unix * 1000))
    }
}

/** The subtitle under a conversation's title: provider and device. */
fun chatSubtitle(chat: ChatView): String =
    listOf(chat.providerLabel, chat.session.deviceName).filter { it.isNotEmpty() }.joinToString(" · ")

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AgentsScreen(core: MusterCore, vm: ViewModel) {
    val agents = vm.agents
    /** The session shown beside the list (a split workspace). */
    val shown = if (vm.screen == Screen.CHAT) "${vm.chat.deviceId}:${vm.chat.session.id}" else ""
    var creating by remember { mutableStateOf(false) }
    if (creating) {
        NewSessionScreen(core, agents.newSession, if (agents.hasNativeCreateDraft()) agents.nativeCreateDraft else null) { creating = false }
        return
    }
    Column(Modifier.fillMaxSize()) {
        DeviceTabs(vm, agents.deviceId, select = { core.openAgents(it) }, details = { core.selectDevice(it) })
        PullToRefreshBox(isRefreshing = false, onRefresh = { core.openAgents(agents.deviceId) }, modifier = Modifier.fillMaxWidth().weight(1f)) {
            LazyColumn(Modifier.fillMaxSize()) {
                // One form for every provider a device offers (ADR 0020).
                if (agents.newSession.devicesList.isNotEmpty()) {
                    item(key = "new-session") {
                        TextButton(onClick = { creating = true }, enabled = !agents.newSession.creating, modifier = Modifier.padding(horizontal = 8.dp)) {
                            Icon(Icons.Default.Add, null, Modifier.size(18.dp))
                            Spacer(Modifier.width(8.dp))
                            Text(stringResource(if (agents.newSession.creating) R.string.agent_creating_session else R.string.agent_new_session))
                        }
                    }
                }
                items(agents.errorsList, key = { "error-$it" }) { ErrorLine(it) }
                if (agents.sessionsList.isEmpty()) {
                    item(key = "empty") {
                        if (agents.loading) {
                            CircularProgressIndicator(Modifier.padding(24.dp))
                        } else {
                            Text(stringResource(R.string.agent_list_empty), Modifier.padding(24.dp),
                                color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
                itemsIndexed(agents.sessionsList, key = { _, it -> "${it.deviceId}:${it.id}" }) { index, session ->
                    val key = "${session.deviceId}:${session.id}"
                    SessionRow(
                        session,
                        launch = agents.launchLabelsList.getOrElse(index) { "" },
                        modifier = Modifier.background(if (shown == key) MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.4f) else Color.Transparent)
                            .clickable { core.openAgent(session.id, session.deviceId) },
                    )
                    HorizontalDivider(Modifier.padding(horizontal = 16.dp))
                }
            }
        }
    }
}

@Composable
fun SessionRow(session: AgentSession, modifier: Modifier = Modifier, launch: String = "") {
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    Column(modifier.fillMaxWidth().padding(16.dp, 10.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                capitalized(session.provider),
                Modifier.background(if (session.provider == "codex") Color(0x261E88E5) else Color(0x26FB8C00), RoundedCornerShape(8.dp))
                    .padding(6.dp, 2.dp),
                style = MaterialTheme.typography.labelSmall,
            )
            Text(session.title.ifEmpty { session.id }, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge,
                fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Column(horizontalAlignment = Alignment.End) {
                StateBadge(session.state)
                if (session.processState == "running" && session.state == "unknown") {
                    Text(stringResource(R.string.agent_process_alive), style = MaterialTheme.typography.labelSmall, color = secondary)
                }
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            // How it was started (Desktop, CLI, …), as Rust labels it.
            if (launch.isNotEmpty()) {
                Text(launch, Modifier.background(secondary.copy(alpha = 0.15f), RoundedCornerShape(8.dp)).padding(horizontal = 5.dp),
                    style = MaterialTheme.typography.labelSmall, color = secondary)
            }
            if (session.deviceName.isNotEmpty()) {
                Text(session.deviceName, style = MaterialTheme.typography.bodySmall, fontWeight = FontWeight.Medium)
            }
            Text(session.cwd, Modifier.weight(1f), style = MaterialTheme.typography.bodySmall, color = secondary,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(relativeTime(session.updatedUnix), style = MaterialTheme.typography.bodySmall, color = secondary)
        }
    }
}

@Composable
fun StateBadge(state: String) {
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    // `state` is the session's state id; only the words beside it are the shell's.
    when (state) {
        "running" -> Text("● " + stringResource(R.string.agent_state_working), style = MaterialTheme.typography.labelSmall, color = Color(0xFF43A047))
        "waiting_approval" -> Text("✋ " + stringResource(R.string.agent_state_needs_you), style = MaterialTheme.typography.labelSmall, color = Color(0xFFFB8C00))
        "idle" -> Text(stringResource(R.string.agent_state_idle), style = MaterialTheme.typography.labelSmall, color = secondary)
        "ended" -> Text(stringResource(R.string.agent_state_ended), style = MaterialTheme.typography.labelSmall, color = secondary)
        else -> Text(stringResource(R.string.agent_state_unknown), style = MaterialTheme.typography.labelSmall, color = secondary)
    }
}

/** The conversation's content tabs; Conversation is labelled Chat. */
private enum class ChatContentTab(@StringRes val label: Int) {
    CONVERSATION(R.string.chat_tab_chat), ACTIVITY(R.string.chat_tab_activity), TERMINAL(R.string.chat_tab_terminal),
}

/** The Activity tab's views; `empty` is shown when a session list has no rows. */
private enum class ChatActivityTab(@StringRes val label: Int, @StringRes val empty: Int) {
    TRACING(R.string.chat_activity_tracing, R.string.chat_no_trace_events),
    SUBAGENTS(R.string.chat_activity_subagents, R.string.chat_no_subagents),
    SESSIONS(R.string.chat_activity_sessions, R.string.chat_no_sessions),
}

@Composable
fun ChatScreen(core: MusterCore, vm: ViewModel) {
    val chat = vm.chat
    val layout = LocalWorkspaceLayout.current
    val list = rememberLazyListState()
    val scope = rememberCoroutineScope()
    // A desktop chat keeps its draft when the core moves it to another Mac
    // (every Mac shows the same conversation).
    val sessionKey = if (chat.session.mode == "chat") "chat:${chat.session.id}" else "${chat.deviceId}:${chat.session.id}"
    var atLatest by remember(sessionKey) { mutableStateOf(true) }
    var contentTab by remember(sessionKey) { mutableStateOf(ChatContentTab.CONVERSATION) }
    var activityTab by remember(sessionKey) { mutableStateOf(ChatActivityTab.TRACING) }
    CodePreviewDialog(chat, core) { contentTab = ChatContentTab.TERMINAL }
    val leading = (if (chat.loading && chat.messageCount == 0) 1 else 0) +
        (if (chat.loadError.isNotEmpty()) 1 else 0) +
        (if (!chat.loading && chat.messageCount == 0 && chat.loadError.isEmpty()) 1 else 0) +
        (if (chat.hasEarlier) 1 else 0)
    // Top and bottom: the cards sit in the lower pane, with the composer.
    val total = leading + chat.timelineList.size + (if (layout.flex) 0 else chat.interactionsList.size)
    suspend fun toLatest() {
        if (total > 0) { list.scrollToItem(total - 1); list.scrollBy(100000f) }
    }
    // Follow new messages and cards while the reader is at the latest one.
    LaunchedEffect(sessionKey, total) { if (atLatest) toLatest() }
    LaunchedEffect(list) {
        snapshotFlow { list.isScrollInProgress }.collect { scrolling ->
            if (!scrolling) {
                val info = list.layoutInfo
                atLatest = info.totalItemsCount == 0 || info.visibleItemsInfo.lastOrNull()?.index == info.totalItemsCount - 1
            }
        }
    }
    Column(Modifier.fillMaxSize()) {
        if (chat.session.parentSessionId.isNotEmpty()) {
            TextButton(onClick = { core.openAgent(chat.session.parentSessionId, chat.deviceId) }) { Text(stringResource(R.string.chat_parent_session)) }
        }
        Text("${chat.providerLabel} · ${chat.session.deviceName}", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
        Row(Modifier.padding(horizontal = 16.dp, vertical = 6.dp).fillMaxWidth().background(MaterialTheme.colorScheme.surfaceContainer, RoundedCornerShape(14.dp)).padding(4.dp)) {
            ChatContentTab.entries.forEach { tab ->
                TextButton(modifier = Modifier.weight(1f).background(if (contentTab == tab) MaterialTheme.colorScheme.primaryContainer else Color.Transparent, RoundedCornerShape(10.dp)), enabled = tab != ChatContentTab.TERMINAL || chat.terminal.available, onClick = {
                    if (tab != contentTab) {
                        if (tab == ChatContentTab.TERMINAL) core.sessionTerminal(0)
                        else if (contentTab == ChatContentTab.TERMINAL) core.sessionTerminal(3)
                        contentTab = tab
                    }
                }) {
                    Text(stringResource(tab.label), maxLines = 1, fontWeight = if (contentTab == tab) FontWeight.Bold else FontWeight.Normal)
                }
            }
        }
        if (contentTab == ChatContentTab.TERMINAL) {
            CodeRunHistory(chat, core)
            Text(chat.terminal.cwd, style = MaterialTheme.typography.labelSmall, modifier = Modifier.padding(8.dp))
            Row {
                TextButton(enabled = !chat.terminal.busy && !chat.terminal.attached && chat.terminal.available, onClick = { core.sessionTerminal(0) }) { Text(stringResource(R.string.chat_terminal_start)) }
                TextButton(enabled = chat.terminal.canEnd, onClick = { core.sessionTerminal(1) }) { Text(stringResource(R.string.chat_terminal_end)) }
                TextButton(enabled = chat.terminal.canRestart, onClick = { core.sessionTerminal(2) }) { Text(stringResource(R.string.chat_terminal_restart)) }
            }
            if (chat.terminal.busy) Text(stringResource(R.string.chat_terminal_starting))
            if (chat.terminal.error.isNotEmpty()) Text(chat.terminal.error, color = MaterialTheme.colorScheme.error)
            if (chat.terminal.attached || vm.terminal.ended) TerminalScreen(core, vm)
            else if (!chat.terminal.busy) Text(stringResource(R.string.chat_terminal_stopped))
            return@Column
        }
        if (contentTab == ChatContentTab.ACTIVITY) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly) {
                ChatActivityTab.entries.forEach { tab ->
                    TextButton(onClick = { activityTab = tab }) { Text(stringResource(tab.label), fontWeight = if (activityTab == tab) FontWeight.Bold else FontWeight.Normal) }
                }
            }
            LazyColumn(Modifier.weight(1f).fillMaxWidth(), contentPadding = PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (activityTab == ChatActivityTab.TRACING) {
                    item { Text(stringResource(R.string.chat_trace_caption), style = MaterialTheme.typography.labelMedium) }
                    if (chat.hasEarlier) item { TextButton(onClick = { core.agentLoadEarlier() }) { Text(stringResource(R.string.chat_load_earlier_events)) } }
                    if (chat.traceList.isEmpty()) item { Text(stringResource(activityTab.empty)) }
                    items(chat.traceList, key = { it.id }) { span ->
                        var expanded by remember(span.id) { mutableStateOf(false) }
                        Column {
                            TextButton(onClick = { expanded = !expanded }) {
                                val duration = if (span.durationKnown) stringResource(R.string.chat_trace_duration, span.durationSeconds) else ""
                                Text(listOf(span.title, span.status, duration).filter { it.isNotEmpty() }.joinToString(" · "))
                            }
                            if (span.startedUnix > 0) Text(relativeTime(span.startedUnix), style = MaterialTheme.typography.labelSmall)
                            if (expanded) Text(span.detail, style = MaterialTheme.typography.bodySmall)
                        }
                    }
                } else {
                    val sessions = if (activityTab == ChatActivityTab.SUBAGENTS) chat.session.subagentsList else chat.session.subsessionsList
                    if (sessions.isEmpty()) item { Text(stringResource(activityTab.empty)) }
                    items(sessions, key = { it.id }) { child ->
                        TextButton(onClick = { core.openAgent(child.id, chat.deviceId) }) {
                            Column(Modifier.weight(1f)) { Text(child.title.ifEmpty { child.id }); Text(child.relationship, style = MaterialTheme.typography.labelSmall) }
                            StateBadge(child.state)
                        }
                    }
                }
            }
            return@Column
        }
        Box(if (layout.flex) Modifier.height(layout.readingHeight.dp).fillMaxWidth() else Modifier.weight(1f).fillMaxWidth()) {
            LazyColumn(
                Modifier.fillMaxSize(), state = list,
                contentPadding = PaddingValues(horizontal = 16.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                if (chat.loading && chat.messageCount == 0) {
                    item(key = "loading") {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.dp)
                            Text(stringResource(R.string.chat_loading_conversation), color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
                if (chat.loadError.isNotEmpty()) item(key = "load-error") { ErrorLine(chat.loadError) }
                if (!chat.loading && chat.messageCount == 0 && chat.loadError.isEmpty()) {
                    item(key = "empty") { Text(stringResource(R.string.chat_no_messages), color = MaterialTheme.colorScheme.onSurfaceVariant) }
                }
                if (chat.hasNewer) item { TextButton(onClick = { core.agentLoadEarlier(newer = true) }, enabled = !chat.loading) { Text(stringResource(R.string.chat_load_newer)) } }
                if (chat.hasEarlier) {
                    item(key = "earlier") {
                        TextButton(onClick = { atLatest = false; core.agentLoadEarlier() }, Modifier.fillMaxWidth()) { Text(stringResource(R.string.chat_load_earlier)) }
                    }
                }
                items(chat.timelineList, key = { it.id }) { block -> BlockView(block, core) }
                if (!layout.flex) {
                    items(chat.interactionsList, key = { "interaction-${it.id}" }) { interaction ->
                        InteractionCard(
                            interaction,
                            submitting = chat.respondingInteraction.isNotEmpty(),
                            error = chat.responseError,
                            outcomeUnknown = chat.responseUnknown,
                        ) { option, answers -> core.agentRespond(interaction.id, option, "", answers) }
                    }
                }
            }
            if (!atLatest || chat.hasNewer) {
                SmallFloatingActionButton(
                    onClick = { core.agentLoadEarlier(latest = true); scope.launch { atLatest = true; toLatest() } },
                    Modifier.align(Alignment.BottomCenter).padding(bottom = 8.dp),
                ) { Icon(Icons.Default.KeyboardArrowDown, stringResource(R.string.chat_jump_to_latest)) }
            }
        }
        // Top and bottom: the composer, actions and cards scroll on their own below the crease.
        if (layout.flex) Spacer(Modifier.height(layout.hingeHeight.dp))
        val lower = if (layout.flex) Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState()) else Modifier.fillMaxWidth()
        Column(lower.padding(12.dp, 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (chat.queue.messagesList.isNotEmpty() || chat.queue.error.isNotEmpty()) {
                QueuedMessagesCard(chat.queue) { id, option -> core.agentRespond(id, option) }
            }
            if (chat.lockedUseStatus.isNotEmpty()) {
                Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                    Text(chat.lockedUseStatus, Modifier.weight(1f), style = MaterialTheme.typography.bodySmall)
                    if (chat.canCancelLockedUse) TextButton(onClick = { core.cancelLockedUse() }) { Text(stringResource(R.string.common_cancel)) }
                }
            }
            // Rust names why this conversation takes no new message; the reason
            // replaces the composer. One composer per conversation: a new key
            // starts an empty draft.
            if (chat.composerDisabledReason.isNotEmpty()) {
                Text(chat.composerDisabledReason, Modifier.padding(12.dp), style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
            } else {
                key(sessionKey) { ChatComposer(core, chat, stacked = layout.flex, voiceInput = vm.voiceInput) }
            }
            if (layout.flex) {
                chat.interactionsList.forEach { interaction ->
                    key(interaction.id) {
                        InteractionCard(
                            interaction,
                            submitting = chat.respondingInteraction.isNotEmpty(),
                            error = chat.responseError,
                            outcomeUnknown = chat.responseUnknown,
                        ) { option, answers -> core.agentRespond(interaction.id, option, "", answers) }
                    }
                }
            }
        }
    }
}

@Composable
private fun BlockView(block: ChatBlock, core: MusterCore) {
    when (blockPresentation(block.kind)) {
        BlockPresentation.WORKING -> WorkingGroup(block, core)
        BlockPresentation.ACTIVITY -> ActivityGroup(block)
        BlockPresentation.REASONING -> ReasoningRow(block, core)
        BlockPresentation.DIFF -> DiffFiles(block, core)
        BlockPresentation.NOTICE -> SessionNotice(block)
        BlockPresentation.COMPACT_CONTEXT -> CompactContext(block.message, core)
        BlockPresentation.PROVIDER_CARD -> ProviderCard(block, core)
        BlockPresentation.ADMITTED_SEND -> AdmittedSendRow(block, core)
        BlockPresentation.SUMMARY -> Column(Modifier.fillMaxWidth()) {
            TurnChanges(block.message) { path -> core.openChange(block.message.id, path) }
            if (!block.changesOnly) TurnFooter(block.message)
        }
        BlockPresentation.MESSAGE -> MessageBubble(block.message, core, block.partsList)
    }
}

/** The core supplies the queue, order, actions and outcomes. This card renders it. */
@Composable
private fun QueuedMessagesCard(queue: QueuedMessagesView, respond: (String, String) -> Unit) {
    Column(
        Modifier.fillMaxWidth().border(1.dp, MaterialTheme.colorScheme.outlineVariant, RoundedCornerShape(12.dp)).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(stringResource(R.string.chat_queue_title, queue.messagesCount), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Column(Modifier.heightIn(max = 180.dp).verticalScroll(rememberScrollState())) {
            queue.messagesList.forEachIndexed { index, message ->
                if (index > 0) HorizontalDivider()
                Row(Modifier.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(message.prompt, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, maxLines = 3, overflow = TextOverflow.Ellipsis)
                    // Each action the core offers, under its label in this app's language;
                    // a destructive one (Delete) is a trash icon.
                    val enabled = !queue.submitting && !queue.outcomeUnknown
                    message.actionsList.forEach { action ->
                        if (action.role == InteractionAction.Role.DESTRUCTIVE) {
                            IconButton(onClick = { respond(message.id, action.id) }, enabled = enabled) {
                                Icon(Icons.Filled.Delete, contentDescription = stringResource(R.string.chat_queue_delete))
                            }
                        } else {
                            OutlinedButton(onClick = { respond(message.id, action.id) }, enabled = enabled) {
                                Text(action.label, style = MaterialTheme.typography.labelSmall)
                            }
                        }
                    }
                }
            }
        }
        if (queue.error.isNotEmpty()) Text(queue.error, style = MaterialTheme.typography.bodySmall, color = Color(0xFFFB8C00))
    }
}

private class PickedAttachment(val value: AgentAttachment, val image: Boolean) {
    val id: String = UUID.randomUUID().toString()
}

private fun displayName(context: Context, uri: Uri): String {
    context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
        if (cursor.moveToFirst()) cursor.getString(0)?.takeIf { it.isNotEmpty() }?.let { return it }
    }
    return uri.lastPathSegment?.substringAfterLast('/') ?: "file" // i18n: file name sent with the attachment
}

private fun mimeType(context: Context, uri: Uri, name: String): String =
    context.contentResolver.getType(uri)
        ?: MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase())
        ?: "application/octet-stream"

/** At most `limit + 1` bytes, so an oversized file is refused without being held whole; null when it cannot be opened. */
private fun readUpTo(context: Context, uri: Uri, limit: Int): ByteArray? =
    context.contentResolver.openInputStream(uri)?.use { stream ->
        val out = ByteArrayOutputStream()
        val buffer = ByteArray(64 * 1024)
        var remaining = limit + 1
        while (remaining > 0) {
            val n = stream.read(buffer, 0, min(buffer.size, remaining))
            if (n < 0) break
            out.write(buffer, 0, n)
            remaining -= n
        }
        out.toByteArray()
    }

/**
 * The draft and its attachments. Sending hands both to the core with a
 * draft id; the draft is cleared only when the core reports that id as sent,
 * so a failed send keeps what the user wrote.
 */
@Composable
fun ChatComposer(
    core: MusterCore,
    chat: ChatView,
    modifier: Modifier = Modifier,
    stacked: Boolean = false,
    /** The device's voice settings, for the setup sheet the mic opens before a service is configured (ADR 0020). */
    voiceInput: VoiceInputStatus = VoiceInputStatus.getDefaultInstance(),
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var text by remember { mutableStateOf(chat.draft.text) }
    /** Changes with every keystroke; the core clears a draft by its exact revision. */
    var draftRevision by remember { mutableStateOf(chat.draft.revision.ifEmpty { UUID.randomUUID().toString() }) }
    var attachments by remember { mutableStateOf(listOf<PickedAttachment>()) }
    var importing by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    var preview by remember { mutableStateOf<PickedAttachment?>(null) }
    var voiceSetup by remember { mutableStateOf(false) }
    var chatOptions by remember(chat.session.id) { mutableStateOf(false) }
    var submittedDraft by remember { mutableStateOf("") }
    var submittedRevision by remember { mutableStateOf("") }
    val busy = chat.sending || importing
    val empty = text.isBlank() && attachments.isEmpty()
    /** Rust sets the limit to zero where attachments are not offered (desktop chats). */
    val acceptsAttachments = chat.attachmentCountLimit > 0
    val followUp = stringResource(R.string.chat_follow_up)

    // The draft the core issued for this conversation, read with every intent
    // sent while this composer is on screen. The key is the core's, never a
    // path the shell made up.
    val draftKey = chat.draft.key
    DisposableEffect(draftKey) {
        val id = core.composerDraft.register { chatDraft { key = draftKey; this.text = text; revision = draftRevision } }
        onDispose { core.composerDraft.unregister(id) }
    }
    // Older snapshots cannot overwrite newer keystrokes: only this exact
    // revision, which the core clears when a send finishes after re-entry.
    LaunchedEffect(chat.draft) {
        if (chat.draft.revision == draftRevision && chat.draft.text != text) text = chat.draft.text
    }
    LaunchedEffect(chat.sentDraftId) {
        val receipt = chat.sentDraftId
        if (receipt.isEmpty() || receipt != submittedDraft) return@LaunchedEffect
        if (draftRevision == submittedRevision) { text = ""; attachments = emptyList(); error = "" }
        submittedDraft = ""
    }

    /** `releasing`: the unconfirmed send's token, once the user has checked the Mac. */
    fun send(releasing: String = "") {
        if (empty || busy) return
        submittedDraft = UUID.randomUUID().toString()
        submittedRevision = draftRevision
        core.agentSend(text, attachments.map { it.value }, submittedDraft, releasing)
    }

    /** Reads a picked file within the core's advertised limits. */
    fun read(uri: Uri, image: Boolean, current: List<PickedAttachment>): PickedAttachment {
        val countLimit = chat.attachmentCountLimit
        val bytesLimit = chat.attachmentBytesLimit
        val used = current.sumOf { it.value.data.size().toLong() }
        val name = displayName(context, uri)
        val data = readUpTo(context, uri, bytesLimit.coerceAtMost(Int.MAX_VALUE.toLong() - 1).toInt())
            ?: throw IllegalStateException(context.getString(R.string.chat_attachment_unreadable))
        if (current.size >= countLimit || used + data.size > bytesLimit) {
            throw IllegalStateException(context.getString(R.string.chat_attachment_limit, countLimit, bytesText(bytesLimit)))
        }
        val type = mimeType(context, uri, name)
        val value = agentAttachment { this.name = name; mediaType = type; this.data = ByteString.copyFrom(data) }
        return PickedAttachment(value, image || type.startsWith("image/"))
    }

    fun addAll(uris: List<Uri>, images: Boolean) {
        if (uris.isEmpty()) return
        scope.launch {
            importing = true
            try {
                for (uri in uris) {
                    try {
                        val current = attachments
                        val picked = withContext(Dispatchers.IO) { read(uri, images, current) }
                        attachments = current + picked
                        error = ""
                    } catch (failure: Exception) {
                        error = failure.message ?: context.getString(R.string.chat_attachment_unreadable)
                    }
                }
            } finally {
                importing = false
            }
        }
    }

    val photoContract = remember(chat.attachmentCountLimit) { ActivityResultContracts.PickMultipleVisualMedia(max(2, chat.attachmentCountLimit)) }
    val pickPhotos = rememberLauncherForActivityResult(photoContract) { uris -> addAll(uris, true) }
    val fileContract = remember { ActivityResultContracts.OpenMultipleDocuments() }
    val pickFiles = rememberLauncherForActivityResult(fileContract) { uris -> addAll(uris, false) }

    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (chat.hasUnconfirmed()) UnconfirmedCard(chat.unconfirmed, enabled = !empty && !busy) { send(it) }
        Surface(
            Modifier.fillMaxWidth(), shape = RoundedCornerShape(24.dp),
            color = MaterialTheme.colorScheme.surfaceVariant,
            border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
        ) {
            Column(Modifier.padding(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (attachments.isNotEmpty()) {
                    Row(Modifier.horizontalScroll(rememberScrollState()).padding(2.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        attachments.forEach { item ->
                            key(item.id) {
                                AttachmentChip(item, busy, onPreview = { preview = item }, onRemove = { attachments = attachments - item })
                            }
                        }
                    }
                }
                // The provider's suggested next prompt is the empty field's
                // ghost text (the core's placeholder); Tab or Use takes it (ADR 0010).
                val suggesting = text.isEmpty() && chat.composerSuggestion.isNotEmpty()
                val acceptSuggestion = {
                    val accepted = suggesting && !busy
                    if (accepted) {
                        text = chat.composerSuggestion
                        draftRevision = UUID.randomUUID().toString()
                    }
                    accepted
                }
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.Top) {
                    // Top and bottom: the keyboard is up from the start, below the crease.
                    MusterTextField(
                        text = text,
                        onChange = { text = it; draftRevision = UUID.randomUUID().toString() },
                        modifier = Modifier.weight(1f).onPreviewKeyEvent { event ->
                            event.key == Key.Tab && event.type == KeyEventType.KeyDown && acceptSuggestion()
                        },
                        placeholder = chat.composerPlaceholder.ifEmpty { followUp },
                        enabled = !busy,
                        outlined = false,
                        maxLines = 8,
                        autoFocus = stacked,
                        compactKeyboard = stacked,
                        colors = TextFieldDefaults.colors(
                            focusedContainerColor = Color.Transparent, unfocusedContainerColor = Color.Transparent,
                            disabledContainerColor = Color.Transparent, focusedIndicatorColor = Color.Transparent,
                            unfocusedIndicatorColor = Color.Transparent, disabledIndicatorColor = Color.Transparent,
                        ),
                    )
                    if (suggesting) {
                        val useSuggestion = stringResource(R.string.chat_use_suggestion)
                        TextButton(
                            onClick = { acceptSuggestion() }, enabled = !busy,
                            modifier = Modifier.semantics { contentDescription = useSuggestion },
                        ) { Text(stringResource(R.string.chat_use)) }
                    }
                }

                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (acceptsAttachments) {
                        var menu by remember { mutableStateOf(false) }
                        Box {
                            IconButton(onClick = { menu = true }, enabled = !busy) { Icon(Icons.Default.Add, stringResource(R.string.chat_add_attachment)) }
                            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                                DropdownMenuItem(text = { Text(stringResource(R.string.chat_photo_library)) }, onClick = {
                                    menu = false
                                    pickPhotos.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
                                })
                                DropdownMenuItem(text = { Text(stringResource(R.string.chat_add_files)) }, onClick = { menu = false; pickFiles.launch(arrayOf("*/*")) })
                            }
                        }
                    }
                    if (chat.canChooseModel) {
                        val label = stringResource(R.string.chat_model_and_effort)
                        TextButton(
                            onClick = { chatOptions = true }, enabled = !busy,
                            modifier = Modifier.semantics { contentDescription = label },
                        ) { Text(stringResource(R.string.chat_options_model)) }
                    }
                    Spacer(Modifier.weight(1f))
                    // Not set up yet: the mic opens the voice settings (recording itself is Apple-only so far).
                    if (chat.voice.setup) {
                        IconButton(onClick = { voiceSetup = true }) {
                            Icon(Icons.Default.Mic, stringResource(R.string.voice_set_up), Modifier.alpha(0.7f))
                        }
                    }
                    if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                    if (chat.canInterrupt && empty && !chat.sending) {
                        IconButton(onClick = { core.agentInterrupt() }) { Icon(Icons.Default.Stop, stringResource(R.string.common_stop), tint = Color(0xFF3D63ED)) }
                    } else {
                        IconButton(onClick = { send() }, enabled = !empty && !busy) {
                            Icon(Icons.Default.ArrowUpward, stringResource(R.string.chat_send_message), Modifier.alpha(if (!empty && !busy) 1f else 0.35f))
                        }
                    }
                }
            }
        }
        if (error.isNotEmpty()) {
            Text(error, Modifier.padding(start = 8.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
        }
    }
    if (chatOptions && chat.canChooseModel) ChatOptionsSheet(core, chat) { chatOptions = false }
    if (voiceSetup) VoiceSetupSheet(core, voiceInput, ready = chat.voice.available) { voiceSetup = false }
    preview?.let { item ->
        Dialog(onDismissRequest = { preview = null }) {
            Surface(shape = RoundedCornerShape(16.dp)) {
                Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(item.value.name, Modifier.weight(1f), style = MaterialTheme.typography.titleSmall, maxLines = 2)
                        TextButton(onClick = { preview = null }) { Text(stringResource(R.string.common_done)) }
                    }
                    val bitmap = remember(item.id) { decode(item.value.data.toByteArray(), 2) }
                    if (bitmap != null) Image(bitmap, item.value.name, Modifier.fillMaxWidth(), contentScale = ContentScale.Fit)
                }
            }
        }
    }
}

private fun decode(bytes: ByteArray, sample: Int) = runCatching {
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })?.asImageBitmap()
}.getOrNull()

@Composable
private fun AttachmentChip(item: PickedAttachment, busy: Boolean, onPreview: () -> Unit, onRemove: () -> Unit) {
    Row(
        Modifier.background(MaterialTheme.colorScheme.surface, RoundedCornerShape(12.dp)).padding(6.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        val thumbnail = if (item.image) remember(item.id) { decode(item.value.data.toByteArray(), 8) } else null
        if (thumbnail != null) {
            Image(thumbnail, null, Modifier.size(56.dp).clip(RoundedCornerShape(8.dp)).clickable { onPreview() }, contentScale = ContentScale.Crop)
        } else {
            Icon(Icons.AutoMirrored.Filled.InsertDriveFile, null, Modifier.size(40.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(item.value.name, Modifier.widthIn(max = 140.dp), style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(bytesText(item.value.data.size().toLong()), style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        IconButton(onClick = onRemove, Modifier.size(28.dp), enabled = !busy) {
            Icon(Icons.Default.Close, stringResource(R.string.common_remove_named, item.value.name), Modifier.size(14.dp))
        }
    }
}

/**
 * The Mac refused the last send: an earlier one has no receipt from the
 * desktop app. Once the user has looked at the conversation on the Mac
 * and it is not there, this draft goes again and releases it.
 */
@Composable
private fun UnconfirmedCard(refusal: UnconfirmedSend, enabled: Boolean, send: (String) -> Unit) {
    Column(
        Modifier.fillMaxWidth().background(Color(0x1FFB8C00), RoundedCornerShape(14.dp)).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text(stringResource(R.string.chat_unconfirmed_title), style = MaterialTheme.typography.titleSmall)
        Text(stringResource(R.string.chat_unconfirmed_body), style = MaterialTheme.typography.bodySmall)
        Text(refusal.message, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Button(
            onClick = { send(refusal.token) }, enabled = enabled,
            colors = ButtonDefaults.buttonColors(containerColor = Color(0xFFFB8C00)),
        ) { Text(stringResource(R.string.chat_unconfirmed_send)) }
    }
}

/** Draft selections are user input only; Shared Rust validates and submits them. */
@Composable
fun InteractionCard(
    interaction: PendingInteraction,
    submitting: Boolean,
    error: String,
    outcomeUnknown: Boolean,
    respond: (String, List<QuestionAnswer>) -> Unit,
) {
    var expanded by remember(interaction.id) { mutableStateOf(false) }
    val selections = remember(interaction.id) { mutableStateMapOf<String, List<String>>() }
    val custom = remember(interaction.id) { mutableStateListOf<String>() }
    val answers = remember(interaction.id) { mutableStateMapOf<String, String>() }
    val enabled = !submitting && !outcomeUnknown

    fun selected(question: String, option: String) = selections[question]?.contains(option) == true

    fun toggle(question: InteractionQuestion, option: String) {
        val current = selections[question.id] ?: emptyList()
        if (question.multiSelect) {
            selections[question.id] = if (option in current) current - option else current + option
        } else {
            selections[question.id] = listOf(option)
            custom.remove(question.id)
        }
    }

    fun toggleOther(question: InteractionQuestion) {
        if (question.id in custom) {
            custom.remove(question.id)
        } else {
            custom.add(question.id)
            if (!question.multiSelect) selections[question.id] = emptyList()
        }
    }

    fun writes(question: InteractionQuestion) = question.id in custom || question.optionsList.isEmpty()

    fun submit() {
        respond("", interaction.questionsList.map { question ->
            questionAnswer {
                questionId = question.id
                optionIds.addAll(question.optionsList.filter { selected(question.id, it.id) }.map { it.id })
                text = if (writes(question)) answers[question.id] ?: "" else ""
            }
        })
    }

    @Composable
    fun choice(multi: Boolean, on: Boolean, label: String, detail: String, onToggle: () -> Unit) {
        Row(
            Modifier.fillMaxWidth()
                .border(1.dp, if (on) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.outlineVariant, RoundedCornerShape(10.dp))
                .background(if (on) MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.3f) else MaterialTheme.colorScheme.surface, RoundedCornerShape(10.dp))
                .clickable(enabled = enabled) { onToggle() }.padding(12.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            if (multi) Checkbox(checked = on, onCheckedChange = null, enabled = enabled) else RadioButton(selected = on, onClick = null, enabled = enabled)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(label, fontWeight = if (on) FontWeight.Medium else FontWeight.Normal)
                if (detail.isNotEmpty()) Text(detail, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }

    @Composable
    fun questionView(question: InteractionQuestion, index: Int) {
        val secondary = MaterialTheme.colorScheme.onSurfaceVariant
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (index > 0) HorizontalDivider()
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("${index + 1} / ${interaction.questionsCount}", style = MaterialTheme.typography.bodySmall, color = secondary)
                if (question.header.isNotEmpty()) Text(question.header, style = MaterialTheme.typography.bodySmall, color = secondary)
                Spacer(Modifier.weight(1f))
                Text(stringResource(if (question.multiSelect) R.string.chat_question_select_all else R.string.chat_question_select_one), style = MaterialTheme.typography.bodySmall, color = secondary)
            }
            Text(question.prompt, fontWeight = FontWeight.Medium)
            question.optionsList.forEach { option ->
                key(option.id) {
                    choice(question.multiSelect, selected(question.id, option.id), option.label, option.description) { toggle(question, option.id) }
                }
            }
            if (question.allowText) {
                if (question.optionsList.isNotEmpty()) {
                    choice(question.multiSelect, question.id in custom, stringResource(R.string.chat_question_other), stringResource(R.string.chat_question_other_detail)) { toggleOther(question) }
                }
                if (writes(question)) {
                    MusterTextField(
                        answers[question.id] ?: "", { answers[question.id] = it }, Modifier.fillMaxWidth(),
                        placeholder = stringResource(R.string.chat_question_your_answer), enabled = enabled, minHeight = 60.dp,
                    )
                }
            }
        }
    }

    @Composable
    fun card() {
        Column(
            Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(18.dp)).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(
                stringResource(
                    if (interaction.optional) R.string.chat_optional_answer
                    else if (interaction.kind == "question") R.string.chat_input_needed
                    else R.string.chat_approval_needed,
                ),
                style = MaterialTheme.typography.titleMedium,
            )
            if (interaction.questionsList.isEmpty()) {
                Text(interaction.prompt)
                // Exactly the provider's options (SECURITY I7), as the core's actions:
                // the label in this app's language, the id sent back.
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    interaction.actionsList.forEach { action ->
                        OutlinedButton(onClick = { respond(action.id, emptyList()) }, enabled = enabled) { Text(action.label) }
                    }
                }
            } else {
                interaction.questionsList.forEachIndexed { index, question -> key(question.id) { questionView(question, index) } }
                Button(onClick = { submit() }, Modifier.fillMaxWidth(), enabled = enabled) {
                    if (submitting) {
                        CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp, color = Color.White)
                        Spacer(Modifier.width(8.dp))
                    }
                    Text(stringResource(if (submitting) R.string.chat_submitting else R.string.chat_submit_answers))
                }
            }
            if (error.isNotEmpty()) Text(error, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
            if (outcomeUnknown) {
                Text(stringResource(R.string.chat_check_answer_on_desktop), style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }

    if (interaction.optional) {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(Modifier.clickable { expanded = !expanded }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(stringResource(R.string.chat_optional_answer), color = MaterialTheme.colorScheme.onSurfaceVariant)
                Chevron(expanded)
            }
            if (expanded) card()
        }
    } else {
        card()
    }
}

@Composable
internal fun Chevron(expanded: Boolean) {
    Icon(if (expanded) Icons.Default.KeyboardArrowUp else Icons.Default.KeyboardArrowDown, null, Modifier.size(16.dp),
        tint = MaterialTheme.colorScheme.onSurfaceVariant)
}

/** A turn's working phase: commentary and tool groups, folded once the turn completes. */
@Composable
fun WorkingGroup(block: ChatBlock, core: MusterCore?) {
    val title = rememberWorkingTitle(block)
    if (block.childrenCount == 0 && block.details.isEmpty()) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            // Waiting on someone is a complete marker: no spinner.
            if (!block.completed) CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
            Text(title, style = MaterialTheme.typography.bodyMedium.copy(fontFeatureSettings = "tnum"),
                color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        return
    }
    /** The reader's choice; until then the core's default_expanded applies. */
    var toggled by remember(block.id) { mutableStateOf<Boolean?>(null) }
    val expanded = toggled ?: block.defaultExpanded
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(
            Modifier.fillMaxWidth().clickable { toggled = !expanded }.padding(vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (block.completed) Icon(Icons.Default.Check, null, Modifier.size(14.dp), tint = secondary)
            else CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
            Text(title, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium.copy(fontFeatureSettings = "tnum"),
                color = secondary, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Chevron(expanded)
        }
        if (expanded) {
            block.childrenList.forEach { child ->
                key(child.id) {
                    when (workingChildPresentation(child.kind)) {
                        BlockPresentation.ACTIVITY -> ActivityGroup(child)
                        BlockPresentation.REASONING -> ReasoningRow(child, core)
                        BlockPresentation.NOTICE -> Text(child.title, style = MaterialTheme.typography.bodySmall, color = secondary)
                        else -> MessageBubble(child.message, core, child.partsList)
                    }
                }
            }
            WorkDetails(block, core)
        } else {
            block.stepPreviewList.forEach { step ->
                val symbol = when (step.status) {
                    "failed", "interrupted" -> "⚠"
                    "completed" -> "✓"
                    "running" -> "◌"
                    else -> "○"
                }
                Text("$symbol  ${step.title}", Modifier.fillMaxWidth().clickable { toggled = true },
                    style = MaterialTheme.typography.bodyMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

/** "0:45", "1:12", "1:02:03": a stopwatch of whole seconds since a running turn started (ADR 0010). */
fun elapsedLabel(seconds: Long): String {
    val s = maxOf(0L, seconds)
    val (h, m, sec) = Triple(s / 3600, s % 3600 / 60, s % 60)
    return if (h > 0) "%d:%02d:%02d".format(Locale.ROOT, h, m, sec) else "%d:%02d".format(Locale.ROOT, m, sec)
}

/**
 * "Working · 3.4k tokens · 1:12" (ADR 0010): Rust decides the start time and
 * the token label, and leaves out what it does not know; only the clock is
 * computed here. Tabular digits keep the clock's width steady as it ticks.
 */
fun workingTitle(block: ChatBlock, nowSeconds: Long): String {
    if (!block.hasProgress()) return block.title
    val started = block.progress.startedUnix
    val clock = if (started > 0) elapsedLabel(nowSeconds - started) else ""
    return listOf(block.title, block.progress.tokensLabel, clock).filter { it.isNotEmpty() }.joinToString(" · ")
}

/** The Working title, ticking once a second while the running turn has a clock. */
@Composable
private fun rememberWorkingTitle(block: ChatBlock): String {
    var now by remember { mutableLongStateOf(System.currentTimeMillis() / 1000) }
    val ticking = block.hasProgress() && block.progress.startedUnix > 0
    LaunchedEffect(block.id, ticking) {
        while (ticking) {
            now = System.currentTimeMillis() / 1000
            delay(1000 - System.currentTimeMillis() % 1000)
        }
    }
    return workingTitle(block, now)
}

/**
 * An expanded group whose steps are not loaded yet (ADR 0010). Rust decides
 * the state; this asks for the steps when shown and offers a retry.
 */
@Composable
private fun WorkDetails(block: ChatBlock, core: MusterCore?) {
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    when (block.details) {
        "unloaded", "loading" -> {
            if (block.details == "unloaded") LaunchedEffect(block.id) { core?.agentLoadWork(block.id) }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp)
                Text(stringResource(R.string.chat_loading_steps), style = MaterialTheme.typography.bodySmall, color = secondary)
            }
        }
        "failed" -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(block.detailsError, Modifier.weight(1f), style = MaterialTheme.typography.bodySmall, color = secondary, maxLines = 3)
            TextButton(onClick = { core?.agentLoadWork(block.id) }) { Text(stringResource(R.string.common_retry)) }
        }
    }
}

@Composable
fun ActivityGroup(block: ChatBlock) {
    var expanded by remember(block.id) { mutableStateOf(block.defaultExpanded) }
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(
            Modifier.fillMaxWidth().clickable { expanded = !expanded }.padding(vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text("⌘", Modifier.width(20.dp), style = MaterialTheme.typography.bodyMedium, color = secondary)
            Text(block.title.ifEmpty { stringResource(R.string.chat_tool_activity) }, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, color = secondary, maxLines = 1)
            Chevron(expanded)
        }
        // Shared Rust gives every activity group its rows (calls paired with output).
        if (expanded) block.activityRowsList.forEach { row -> key(row.id) { ToolActivityRow(row) } }
    }
}

@Composable
fun ToolActivityRow(row: muster.app.ChatActivityRow) {
    var expanded by remember(row.id) { mutableStateOf(false) }
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    val symbol = when (row.category) { "read" -> "📖"; "search" -> "🔍"; else -> "›_" }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(
            Modifier.fillMaxWidth().clickable { expanded = !expanded }.padding(vertical = 3.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(symbol, Modifier.width(20.dp), style = MaterialTheme.typography.bodySmall, color = secondary)
            Text(row.title, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, color = secondary, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Chevron(expanded)
        }
        if (expanded) {
            Column(
                Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(14.dp)).padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Text(if (row.category == "shell") "Shell" else row.toolName, style = MaterialTheme.typography.bodySmall, color = secondary) // i18n: the tool's name, the same in both languages
                Text(row.detail, Modifier.fillMaxWidth().heightIn(max = 280.dp).verticalScroll(rememberScrollState()),
                    fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
                if (row.output.isNotEmpty()) {
                    Text(stringResource(R.string.chat_tool_output), style = MaterialTheme.typography.bodySmall, color = secondary)
                    Text(row.output, Modifier.fillMaxWidth().heightIn(max = 280.dp).verticalScroll(rememberScrollState()),
                        fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
                }
                Text(stringResource(if (row.isResult) R.string.chat_tool_output_received else R.string.chat_tool_arguments), Modifier.fillMaxWidth(),
                    style = MaterialTheme.typography.labelSmall, color = secondary, textAlign = TextAlign.End)
            }
        }
    }
}

@Composable
fun TurnChanges(message: AgentMessage, open: (String) -> Unit) {
    val changes = message.usage.changesList
    if (changes.isEmpty() && !message.usage.changesIncomplete) return
    var expanded by remember(message.id) { mutableStateOf(true) }
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    Column(
        Modifier.fillMaxWidth().padding(top = 10.dp)
            .border(1.dp, Color(0x26808080), RoundedCornerShape(12.dp))
            .background(Color(0x0F808080), RoundedCornerShape(12.dp)).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Row(Modifier.fillMaxWidth().clickable { expanded = !expanded }, verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(stringResource(R.string.chat_changed_files, changes.size), Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium)
            Chevron(expanded)
        }
        if (expanded) {
            if (message.usage.changesIncomplete) {
                Text(stringResource(R.string.chat_changes_incomplete), style = MaterialTheme.typography.bodySmall, color = secondary)
            }
            changes.forEach { change ->
                key(change.path) {
                    Row(
                        Modifier.fillMaxWidth().clickable { open(change.path) }.padding(vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(change.openPath.ifEmpty { change.path }, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall,
                                maxLines = 2, overflow = TextOverflow.Ellipsis)
                            if (change.previousPath.isNotEmpty()) {
                                Text(stringResource(R.string.chat_change_from, change.previousPath), style = MaterialTheme.typography.labelSmall, color = secondary)
                            }
                        }
                        if (change.countsKnown) {
                            Text("+${change.additions}", fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, color = Color(0xFF43A047))
                            Text("−${change.deletions}", fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, color = Color(0xFFC62828))
                        } else {
                            Text(changeKindLabel(change.kind), style = MaterialTheme.typography.bodySmall, color = secondary)
                        }
                    }
                }
            }
        }
    }
}

/** A recorded change's kind (add | update | delete | rename), as words; a kind from a newer core shows as it came. */
@Composable
private fun changeKindLabel(kind: String): String = when (kind) {
    "add" -> stringResource(R.string.chat_change_add)
    "update" -> stringResource(R.string.chat_change_update)
    "delete" -> stringResource(R.string.chat_change_delete)
    "rename" -> stringResource(R.string.chat_change_rename)
    else -> capitalized(kind)
}

@Composable
fun TurnFooter(message: AgentMessage) {
    var details by remember(message.id) { mutableStateOf(false) }
    val usage = message.usage
    val expiry = if (usage.hasCacheExpiry()) usage.cacheExpiry else null
    val stampPattern = stringResource(R.string.chat_stamp_pattern)

    /** Input, output and cache hit for the whole turn. */
    val tokens = run {
        val counts = stringResource(R.string.chat_usage_counts, grouped(usage.inputTokens), grouped(usage.outputTokens))
        when {
            usage.tokensKnown && usage.cacheHitKnown -> stringResource(R.string.chat_usage_turn, counts, "%.1f%%".format(usage.cacheHitPercent))
            usage.tokensKnown -> stringResource(R.string.chat_usage_turn_no_hit, counts)
            usage.requestCount > 0 -> stringResource(R.string.chat_usage_partial_turn, counts)
            else -> stringResource(R.string.chat_usage_unavailable)
        }
    }

    /** The estimated expiry (or range): the time alone on the turn's day, with the date otherwise. */
    fun ends(seconds: Boolean): String {
        if (expiry == null) return ""
        val turnDay = { text: String -> text.substringBeforeLast(' ') }
        val clock = { unix: Long ->
            val full = stamp(unix, stampPattern)
            val time = full.substringAfterLast(' ')
            val shown = if (seconds) time else time.substringBeforeLast(':')
            if (turnDay(full) == turnDay(stamp(message.tsUnix, stampPattern))) shown else "${turnDay(full)} $shown"
        }
        return if (expiry.untilUnix > expiry.fromUnix) "${clock(expiry.fromUnix)}–${clock(expiry.untilUnix)}" else clock(expiry.fromUnix)
    }

    /** The core's TTL estimate and, to the minute, when it lapses. */
    val cache = when {
        expiry == null -> stringResource(R.string.chat_cache_ttl_unavailable)
        expiry.fromUnix <= 0 -> expiry.label
        else -> stringResource(R.string.chat_cache_until, expiry.label, ends(false))
    }

    val detailLines = buildList {
        add(
            if (usage.tokensKnown) {
                stringResource(R.string.chat_usage_requests, usage.requestCount, grouped(usage.cacheReadTokens), grouped(usage.cacheWriteTokens))
            } else {
                stringResource(R.string.chat_usage_requests_no_breakdown, usage.requestCount)
            },
        )
        if (expiry != null && expiry.fromUnix > 0) add(stringResource(R.string.chat_cache_estimated_expiry, ends(true)))
        if (usage.firstRequestCacheHitKnown) add(stringResource(R.string.chat_cache_first_request_hit, "%.1f%%".format(usage.firstRequestCacheHitPercent)))
        val gap = expiry?.observedGapSeconds ?: 0L
        if (gap > 0) add(stringResource(R.string.chat_cache_observed_gap, grouped(gap)))
        if (expiry == null) add(stringResource(R.string.chat_cache_no_expiry)) else if (expiry.detail.isNotEmpty()) add(expiry.detail)
        add(stringResource(R.string.chat_cache_hit_rate_note))
    }

    // cost_source is an id: recorded | estimated | unavailable.
    val cost = when {
        !usage.costKnown -> stringResource(R.string.chat_cost_unavailable)
        usage.costSource == "recorded" -> stringResource(R.string.chat_cost_recorded, usage.costUsd)
        else -> stringResource(R.string.chat_cost_estimated, usage.costUsd)
    }

    val small = MaterialTheme.typography.labelSmall
    Column(Modifier.fillMaxWidth().padding(vertical = 8.dp).alpha(0.6f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        HorizontalDivider()
        Row(Modifier.fillMaxWidth()) {
            Text(if (message.tsUnix > 0) stamp(message.tsUnix, stampPattern) else stringResource(R.string.chat_end_time_unavailable), Modifier.weight(1f), style = small)
            Text(usage.model, style = small, maxLines = 1)
        }
        Text(tokens, style = small, maxLines = 1, overflow = TextOverflow.Ellipsis)
        // One line for the cache; tapping it shows the details.
        Text("${if (details) "▾" else "▸"} $cache", Modifier.fillMaxWidth().clickable { details = !details },
            style = small, maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (details) detailLines.forEach { line -> Text(line, Modifier.padding(start = 12.dp), style = small) }
        Text(cost, style = small)
    }
}

@Composable
fun CompactContext(message: AgentMessage, core: MusterCore?) {
    var expanded by remember(message.id) { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth().padding(vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(Modifier.clickable { expanded = !expanded }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(stringResource(R.string.chat_compact_context), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Chevron(expanded)
        }
        if (expanded) ChatMarkdown(message.text, core)
    }
}

@Composable
fun MessageBubble(message: AgentMessage, core: MusterCore?, parts: List<muster.app.MessagePart> = emptyList()) {
    val user = message.role == "user"
    Row(Modifier.fillMaxWidth().padding(vertical = 6.dp), horizontalArrangement = if (user) Arrangement.End else Arrangement.Start) {
        Column {
            message.previewJpegsList.forEach { jpeg ->
                val bitmap = remember(jpeg) { decode(jpeg.toByteArray(), 1) }
                if (bitmap != null) {
                    Image(bitmap, stringResource(R.string.chat_image_preview), Modifier.widthIn(max = 320.dp).heightIn(max = 260.dp),
                        contentScale = ContentScale.Fit)
                }
            }
            if (parts.any { it.kind == "code" }) {
                ConversationParts(parts, core)
            } else if (user) {
                Text(
                    message.text,
                    Modifier.widthIn(max = 320.dp).background(MaterialTheme.colorScheme.primaryContainer, RoundedCornerShape(20.dp)).padding(16.dp, 10.dp),
                    style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onPrimaryContainer,
                )
            } else {
                ChatMarkdown(message.text, core, Modifier.fillMaxWidth())
            }
        }
    }
}
