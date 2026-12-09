package dev.linsheng.muster.app

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material.icons.automirrored.filled.List
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Computer
import androidx.compose.material.icons.filled.GridView
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import dev.linsheng.muster.app.input.MusterTextField
import muster.app.DevicePickerView
import dev.linsheng.muster.core.MusterCore
import muster.app.Screen
import muster.app.ViewModel

// The tabs above the lists: which workspace (Chat, Agents, Terminals) and,
// within Agents and Terminals, which device. The core owns both choices;
// these only render them and send the intent.

/** The tab the core says the screen belongs to (Home counts as Agents). */
fun selectedWorkspace(vm: ViewModel): Screen = when (vm.workspace) {
    Screen.DESKTOP_CHATS, Screen.TERMINALS -> vm.workspace
    else -> Screen.AGENTS
}

private val workspaceTabs = listOf(R.string.workspace_agents to Screen.AGENTS, R.string.workspace_terminals to Screen.TERMINALS)

@Composable
fun WorkspaceSwitcher(core: MusterCore, vm: ViewModel) {
    val selected = selectedWorkspace(vm)
    Row(Modifier.clip(RoundedCornerShape(16.dp)).background(MaterialTheme.colorScheme.surfaceVariant).padding(2.dp)) {
        workspaceTabs.forEach { (label, screen) ->
            val on = selected == screen
            Text(
                stringResource(label),
                Modifier.clip(RoundedCornerShape(14.dp))
                    .background(if (on) MaterialTheme.colorScheme.surface else Color.Transparent)
                    .clickable {
                        if (on) return@clickable
                        when (screen) {
                            Screen.DESKTOP_CHATS -> core.openDesktopChats()
                            Screen.TERMINALS -> core.openTerminals(vm.agents.deviceId.ifEmpty { "*" })
                            else -> core.openAgents(vm.terminals.deviceId.ifEmpty { "*" })
                        }
                    }
                    .padding(horizontal = 12.dp, vertical = 6.dp),
                style = MaterialTheme.typography.labelLarge,
                color = if (on) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/**
 * The device switcher above Agents and Terminals (ADR 0389). Rust orders the
 * devices; a few show as chips, more as the current choice and a searchable
 * list grouped by presence. A long press opens a device's details.
 */
@Composable
fun DeviceTabs(vm: ViewModel, selected: String, select: (String) -> Unit, details: (String) -> Unit, modifier: Modifier = Modifier) {
    val picker = vm.devicePicker
    val current = picker.devicesList.firstOrNull { it.deviceId == selected }
    var listing by remember { mutableStateOf(false) }
    val allDevices = stringResource(R.string.device_picker_all)
    Row(modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        LazyRow(
            Modifier.weight(1f),
            contentPadding = PaddingValues(start = 12.dp, end = if (picker.overflow) 8.dp else 12.dp, top = 8.dp, bottom = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            // With many devices and one chosen, "All devices" shrinks to its
            // icon so the chosen device and the list button both fit.
            item(key = "*") { DeviceTab(allDevices, "*", null, selected == "*", picker.overflow && current != null, select, details) }
            if (picker.overflow) {
                if (current != null) item(key = current.deviceId) { DeviceTab(current.name, current.deviceId, current.online, true, false, select, details) }
            } else {
                items(picker.devicesList, key = { it.deviceId }) { device ->
                    DeviceTab(device.name, device.deviceId, device.online, selected == device.deviceId, false, select, details)
                }
            }
        }
        if (picker.overflow) {
            val choose = stringResource(R.string.device_picker_choose, picker.online, picker.devicesCount)
            Row(
                Modifier.padding(end = 12.dp).clip(RoundedCornerShape(16.dp)).background(MaterialTheme.colorScheme.surfaceVariant)
                    .clickable { listing = true }.padding(horizontal = 10.dp, vertical = 7.dp)
                    .semantics { contentDescription = choose },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Icon(Icons.AutoMirrored.Filled.List, null, Modifier.size(16.dp))
                Text("${picker.online}/${picker.devicesCount}", style = MaterialTheme.typography.labelLarge)
                Icon(Icons.Default.ArrowDropDown, null, Modifier.size(16.dp))
            }
        }
    }
    if (listing) {
        DevicePickerSheet(picker, selected, onDismiss = { listing = false },
            select = { listing = false; select(it) }, details = { listing = false; details(it) })
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun DeviceTab(name: String, id: String, online: Boolean?, on: Boolean, compact: Boolean, select: (String) -> Unit, details: (String) -> Unit) {
    val content = if (on) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurface
    Row(
        Modifier.clip(RoundedCornerShape(16.dp))
            .background(if (on) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceVariant)
            .combinedClickable(onClick = { select(id) }, onLongClick = { if (id != "*") details(id) })
            .semantics { contentDescription = name; selected = on }
            .padding(horizontal = 12.dp, vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (compact) {
            Icon(Icons.Default.GridView, null, Modifier.size(18.dp), tint = content)
        } else {
            Text(name, style = MaterialTheme.typography.labelLarge, maxLines = 1, color = content)
        }
        if (online != null) PresenceDot(online, on)
    }
}

@Composable
private fun PresenceDot(online: Boolean, on: Boolean) {
    Box(Modifier.size(6.dp).background(
        if (online) Color(0xFF43A047) else if (on) Color(0xB3FFFFFF) else Color(0x66999999), CircleShape))
}

/** Every device, searchable, online ones first (Rust's order). */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
private fun DevicePickerSheet(picker: DevicePickerView, selected: String, onDismiss: () -> Unit, select: (String) -> Unit, details: (String) -> Unit) {
    var query by remember { mutableStateOf("") }
    val q = query.trim()
    val matches = if (q.isEmpty()) picker.devicesList else picker.devicesList.filter {
        it.name.contains(q, ignoreCase = true) || it.detail.contains(q, ignoreCase = true)
    }
    val online = matches.filter { it.online }
    val offline = matches.filter { !it.online }
    @Composable
    fun row(name: String, detail: String, id: String, online: Boolean?) {
        Row(
            Modifier.fillMaxWidth().combinedClickable(onClick = { select(id) }, onLongClick = { if (id != "*") details(id) })
                .padding(horizontal = 16.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Icon(if (id == "*") Icons.Default.GridView else Icons.Default.Computer, null, Modifier.size(22.dp),
                tint = if (online == false) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface)
            Column(Modifier.weight(1f)) {
                Text(name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(detail, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (selected == id) Icon(Icons.Default.Check, stringResource(R.string.common_selected), tint = MaterialTheme.colorScheme.primary)
        }
    }
    ModalBottomSheet(onDismissRequest = onDismiss) {
        Text(stringResource(R.string.device_picker_title), Modifier.padding(horizontal = 16.dp), style = MaterialTheme.typography.titleMedium)
        MusterTextField(query, { query = it }, Modifier.fillMaxWidth().padding(16.dp, 8.dp), placeholder = stringResource(R.string.device_picker_search), singleLine = true)
        LazyColumn(Modifier.fillMaxWidth().fillMaxHeight(0.7f)) {
            if (q.isEmpty()) item(key = "*") { row(stringResource(R.string.device_picker_all), stringResource(R.string.device_picker_all_detail), "*", null) }
            if (online.isNotEmpty()) {
                item(key = "online") { SectionHeader(stringResource(R.string.device_picker_online, online.size)) }
                items(online, key = { it.deviceId }) { row(it.name, it.detail, it.deviceId, true) }
            }
            if (offline.isNotEmpty()) {
                item(key = "offline") { SectionHeader(stringResource(R.string.device_picker_offline, offline.size)) }
                items(offline, key = { it.deviceId }) { row(it.name, it.detail, it.deviceId, false) }
            }
            if (matches.isEmpty()) {
                item(key = "none") {
                    Text(stringResource(R.string.device_picker_no_match, q), Modifier.padding(16.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}

/** The first letter in upper case: "codex" → "Codex". */
fun capitalized(text: String): String = text.replaceFirstChar { it.uppercaseChar() }

/** A byte count as "512 B", "1.5 KB" or "2.0 MB". */
fun bytesText(v: Long): String = when {
    v < 1024 -> "$v B"
    v < 1024 * 1024 -> "%.1f KB".format(v / 1024.0)
    else -> "%.1f MB".format(v / 1024.0 / 1024.0)
}

/** A caption row inside a list, like a section header. */
@Composable
fun SectionHeader(title: String) {
    Text(title, Modifier.padding(16.dp, 12.dp, 16.dp, 4.dp), style = MaterialTheme.typography.labelLarge,
        color = MaterialTheme.colorScheme.onSurfaceVariant)
}

/** A transport or read error shown inline above a list. */
@Composable
fun ErrorLine(text: String) {
    Row(Modifier.fillMaxWidth().padding(16.dp, 6.dp), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Icon(Icons.Default.Warning, null, Modifier.size(14.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(text, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}
