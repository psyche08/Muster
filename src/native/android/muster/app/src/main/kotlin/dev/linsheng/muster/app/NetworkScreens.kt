package dev.linsheng.muster.app

import android.app.LocaleManager
import android.content.Context
import android.graphics.Bitmap
import android.os.Build
import android.os.LocaleList
import androidx.annotation.RequiresApi
import androidx.annotation.StringRes
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Computer
import androidx.compose.material.icons.filled.Dns
import androidx.compose.material.icons.filled.PersonAdd
import androidx.compose.material.icons.filled.QrCode
import androidx.compose.material.icons.filled.Smartphone
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.google.zxing.BarcodeFormat
import com.google.zxing.qrcode.QRCodeWriter
import dev.linsheng.muster.app.display.FlexPreference
import dev.linsheng.muster.app.display.titleRes
import dev.linsheng.muster.app.input.KeyboardPrefs
import dev.linsheng.muster.app.input.MusterTextField
import dev.linsheng.muster.core.MusterCore
import kotlinx.coroutines.delay
import muster.app.AccessItem
import muster.app.AccessView
import muster.app.ViewModel
import muster.app.WorkDisplay.Style as WorkStyle
import muster.v1.MemberView
import muster.v1.PendingJoin

// Onboarding, home, invite, join, device and settings: the network side.

@Composable
fun OnboardingScreen(core: MusterCore, vm: ViewModel) {
    var creating by remember { mutableStateOf(false) }
    var pasting by remember { mutableStateOf(false) }
    var editingRelay by remember { mutableStateOf(false) }
    var name by remember { mutableStateOf("home") } // i18n: the default network name, which the user edits
    var invite by remember { mutableStateOf("") }
    val relayLabel = if (vm.self.relay.isEmpty()) stringResource(R.string.network_relay_not_set) else stringResource(R.string.network_relay_value, vm.self.relay)
    Column(
        Modifier.fillMaxSize().padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Text("Muster", style = MaterialTheme.typography.headlineLarge) // i18n: brand
        Spacer(Modifier.height(8.dp))
        Text(vm.self.name, style = MaterialTheme.typography.titleMedium)
        Text(vm.self.fingerprint, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
        Spacer(Modifier.height(24.dp))
        Button(onClick = { core.join("", vm.self.name, vm.self.kind) }, Modifier.width(260.dp)) {
            Icon(Icons.Default.QrCode, null); Spacer(Modifier.width(8.dp)); Text(stringResource(R.string.network_scan_invite))
        }
        OutlinedButton(onClick = { creating = true }, Modifier.width(260.dp)) { Text(stringResource(R.string.network_create)) }
        TextButton(onClick = { pasting = true }) { Text(stringResource(R.string.network_paste_invite)) }
        // Creating a network and inviting need a relay; joining takes the invite's.
        TextButton(onClick = { editingRelay = true }) { Text(relayLabel, style = MaterialTheme.typography.bodySmall) }
        if (vm.join.phase != "idle") {
            Spacer(Modifier.height(16.dp))
            Text(vm.join.message, style = MaterialTheme.typography.bodySmall, textAlign = TextAlign.Center)
        }
    }
    if (creating) {
        AlertDialog(
            onDismissRequest = { creating = false },
            title = { Text(stringResource(R.string.network_new)) },
            text = { MusterTextField(name, { name = it }, label = stringResource(R.string.network_name), singleLine = true) },
            confirmButton = { TextButton(onClick = { core.createNetwork(name.trim()); creating = false }, enabled = name.isNotBlank()) { Text(stringResource(R.string.common_create)) } },
            dismissButton = { TextButton(onClick = { creating = false }) { Text(stringResource(R.string.common_cancel)) } },
        )
    }
    if (pasting) {
        AlertDialog(
            onDismissRequest = { pasting = false },
            title = { Text(stringResource(R.string.network_join_title)) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    MusterTextField(invite, { invite = it }, placeholder = "muster1:…", monospace = true, minHeight = 120.dp, maxHeight = 200.dp) // i18n: protocol: an invite's prefix
                    Text(stringResource(R.string.network_paste_invite_hint), style = MaterialTheme.typography.bodySmall)
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    core.join(invite.trim(), vm.self.name, vm.self.kind)
                    invite = ""
                    pasting = false
                }, enabled = invite.trim().startsWith("muster1:")) { Text(stringResource(R.string.network_join)) }
            },
            dismissButton = { TextButton(onClick = { pasting = false }) { Text(stringResource(R.string.common_cancel)) } },
        )
    }
    if (editingRelay) {
        AlertDialog(
            onDismissRequest = { editingRelay = false },
            title = { Text(stringResource(R.string.network_relay)) },
            text = { RelayEditor(core, vm) },
            confirmButton = { TextButton(onClick = { editingRelay = false }) { Text(stringResource(R.string.common_done)) } },
        )
    }
}

/** The relay this device registers with, in Settings and on the welcome screen. */
@Composable
fun RelayEditor(core: MusterCore, vm: ViewModel) {
    // Every frame is a new ViewModel; only a changed relay replaces the draft.
    var relay by remember(vm.self.relay) { mutableStateOf(vm.self.relay) }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        MusterTextField(relay, { relay = it }, Modifier.fillMaxWidth(), placeholder = "relay.example.com:9443", singleLine = true, monospace = true) // i18n: an example address
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(vm.self.state.relay, Modifier.weight(1f), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            TextButton(onClick = { core.setRelay(relay.trim()) }, enabled = relay.isNotBlank() && relay.trim() != vm.self.relay) { Text(stringResource(R.string.network_use_relay)) }
        }
        Text(
            stringResource(R.string.network_relay_footer),
            style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** The Agents tab: join requests above the sessions across devices. */
@Composable
fun HomeScreen(core: MusterCore, vm: ViewModel) {
    var deciding by remember { mutableStateOf<PendingJoin?>(null) }
    Column(Modifier.fillMaxSize()) {
        vm.pendingList.forEach { join ->
            PendingJoinRow(join, approve = { deciding = join }, reject = { core.decideJoin(join.deviceId, false, reason = "rejected") })
        }
        AgentsScreen(core, vm)
    }
    deciding?.let { join ->
        AccessEditor(stringResource(R.string.network_approve_named, join.name), vm.joinAccess, onDismiss = { deciding = null }) { scopes, _, _ ->
            core.decideJoin(join.deviceId, true, scopes); deciding = null
        }
    }
}

/** A device asking to join, on Home and in Settings. */
@Composable
fun PendingJoinRow(join: PendingJoin, approve: () -> Unit, reject: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceVariant).padding(16.dp, 8.dp, 8.dp, 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(Icons.Default.PersonAdd, null, tint = MaterialTheme.colorScheme.primary)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(stringResource(R.string.network_wants_to_join, join.name), style = MaterialTheme.typography.bodyLarge, maxLines = 1)
            Text("${join.kind} · ${join.fingerprint}", fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.labelSmall, maxLines = 1)
        }
        Button(onClick = approve) { Text(stringResource(R.string.network_approve_ellipsis)) }
        TextButton(onClick = reject) { Text(stringResource(R.string.network_reject), color = MaterialTheme.colorScheme.error) }
    }
}

/** A device's release version and source commit as the core reports them. */
private fun buildText(member: MemberView): String = listOf(member.version, member.commit).filter { it.isNotEmpty() }.joinToString(" · ")

@Composable
fun MemberRow(member: MemberView, onClick: () -> Unit) {
    val subtitle = listOf(member.vip, member.link).filter { it.isNotEmpty() }.joinToString(" · ")
    ListItem(
        modifier = Modifier.clickable(onClick = onClick),
        leadingContent = {
            Icon(when (member.kind) { "phone" -> Icons.Default.Smartphone; "server" -> Icons.Default.Dns; else -> Icons.Default.Computer }, null)
        },
        headlineContent = {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(member.name)
                if (member.isSelf) Text(stringResource(R.string.network_this_device_badge), style = MaterialTheme.typography.labelSmall)
                if (member.role == "admin") Text(stringResource(R.string.network_admin_badge), style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.primary)
            }
        },
        supportingContent = {
            Column {
                Text(subtitle)
                if (buildText(member).isNotEmpty()) Text(buildText(member), fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.labelSmall)
            }
        },
        trailingContent = {
            if (!member.isSelf) Box(Modifier.size(8.dp).background(if (member.connected) Color(0xFF43A047) else Color(0x66999999), CircleShape))
        },
    )
}

/**
 * Edits a member's access as the core groups it: each module's device-level
 * switch, its providers (disabled while the switch is off), then the rest.
 * Sends back every scope left on; the core validates and signs.
 */
@Composable
fun AccessEditor(title: String, access: AccessView, onDismiss: () -> Unit, memberRole: String? = null, onSave: (List<String>, String, Boolean) -> Unit) {
    val canClearPorts = memberRole != null && !access.networkAdvanced && access.hasSavedPortRules
    var clearPorts by remember(canClearPorts) { mutableStateOf(false) }
    var role by remember(memberRole) { mutableStateOf(memberRole) }
    val offered: List<AccessItem> = access.sectionsList.flatMap { (if (it.hasToggle()) listOf(it.toggle) else emptyList()) + it.itemsList }
    var addedScopes by remember { mutableStateOf(emptyList<String>()) }
    val selected = remember { mutableStateOf(offered.filter { it.granted }.map { it.scope }.toSet()) }
    @Composable
    fun row(item: AccessItem, enabled: Boolean, indent: Boolean) {
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier
            .padding(start = if (indent) 24.dp else 0.dp)
            .clickable(enabled = enabled) {
                selected.value = if (item.scope in selected.value) selected.value - item.scope else selected.value + item.scope
            }) {
            Checkbox(checked = item.scope in selected.value, onCheckedChange = null, enabled = enabled)
            Text(item.label)
        }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = {
            LazyColumn {
                if (memberRole != null) {
                    item {
                        Text(stringResource(R.string.network_role), style = MaterialTheme.typography.labelLarge)
                        // The role ids the core takes, with their names.
                        listOf("member" to R.string.network_role_member, "admin" to R.string.network_role_admin).forEach { (value, label) ->
                            Row(Modifier.fillMaxWidth().clickable { role = value }, verticalAlignment = Alignment.CenterVertically) {
                                RadioButton(selected = role == value, onClick = null)
                                Text(stringResource(label), Modifier.padding(8.dp))
                            }
                        }
                    }
                }
                access.sectionsList.forEach { section ->
                    item {
                        Text(section.title, Modifier.padding(top = 12.dp), style = MaterialTheme.typography.labelLarge)
                        if (section.hasToggle()) row(section.toggle, enabled = true, indent = false)
                        section.itemsList.forEach { item ->
                            row(item, enabled = !item.requiresToggle || section.toggle.scope in selected.value, indent = item.requiresToggle)
                        }
                        if (section.id == "network" && canClearPorts) {
                            ListItem(headlineContent = { Text(stringResource(R.string.network_clear_port_rules)) },
                                trailingContent = { Switch(checked = clearPorts, onCheckedChange = { clearPorts = it }) })
                        }
                        val prefix = when (section.id) {
                            "network" -> if (access.networkAdvanced) "net:" else null
                            "chats", "agents" -> "${section.id}:"
                            else -> null
                        }
                        if (prefix != null) {
                            val provider = section.hasToggle()
                            val enabled = !provider || section.toggle.scope in selected.value
                            addedScopes.filter { it.startsWith(prefix) }.forEach { scope ->
                                row(AccessItem.newBuilder().setScope(scope).setLabel(scope.removePrefix(prefix)).build(), enabled, provider)
                            }
                            var entry by rememberSaveable(section.id) { mutableStateOf("") }
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Box(Modifier.weight(1f)) {
                                    MusterTextField(entry, { entry = it }, label = if (provider) stringResource(R.string.network_provider_id) else "tcp/443", // i18n: an example port scope
                                        singleLine = true, monospace = true)
                                }
                                TextButton(enabled = enabled && entry.isNotBlank(), onClick = {
                                    val scope = prefix + entry.trim()
                                    if (scope !in addedScopes && offered.none { it.scope == scope }) addedScopes += scope
                                    selected.value += scope
                                    entry = ""
                                }) { Text(stringResource(if (provider) R.string.network_add_provider else R.string.network_add_port)) }
                            }
                        }
                        if (section.footer.isNotEmpty()) Text(section.footer, style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = {
                val scopes = (offered.map { it.scope } + addedScopes).filter { it in selected.value }
                onSave(scopes, role.takeUnless { it == memberRole }.orEmpty(), canClearPorts && clearPorts)
            }) { Text(stringResource(R.string.common_save)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.common_cancel)) } },
    )
}

@Composable
fun InviteScreen(core: MusterCore, vm: ViewModel) {
    val clipboard = LocalClipboardManager.current
    var secondsLeft by remember { mutableLongStateOf(0L) }
    LaunchedEffect(vm.invite.expiresUnix) {
        while (true) {
            secondsLeft = vm.invite.expiresUnix - System.currentTimeMillis() / 1000
            delay(1000)
        }
    }
    Column(Modifier.fillMaxSize().padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
        if (vm.invite.text.isEmpty()) {
            CircularProgressIndicator()
        } else {
            val bitmap = remember(vm.invite.text) { qrBitmap(vm.invite.text) }
            Image(bitmap.asImageBitmap(), stringResource(R.string.network_invite_qr), Modifier.size(280.dp))
            Text(vm.invite.text, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, maxLines = 4)
            Text(if (secondsLeft > 0) stringResource(R.string.network_invite_expires, secondsLeft / 60, "%02d".format(secondsLeft % 60)) else stringResource(R.string.network_invite_expired),
                style = MaterialTheme.typography.bodySmall)
            Row {
                TextButton(onClick = { clipboard.setText(AnnotatedString(vm.invite.text)) }) { Text(stringResource(R.string.common_copy)) }
                TextButton(onClick = { core.showInvite() }) { Text(stringResource(R.string.network_new_invite)) }
            }
        }
        Text(stringResource(R.string.network_invite_hint),
            style = MaterialTheme.typography.bodySmall, textAlign = TextAlign.Center)
    }
}

fun qrBitmap(text: String, size: Int = 640): Bitmap {
    val matrix = QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, size, size)
    val bitmap = Bitmap.createBitmap(size, size, Bitmap.Config.RGB_565)
    for (x in 0 until size) for (y in 0 until size) bitmap.setPixel(x, y, if (matrix[x, y]) android.graphics.Color.BLACK else android.graphics.Color.WHITE)
    return bitmap
}

@Composable
fun JoinScreen(core: MusterCore, vm: ViewModel) {
    Column(Modifier.fillMaxSize().padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
        if (vm.join.phase != "failed" && vm.join.phase != "joined") CircularProgressIndicator()
        Spacer(Modifier.height(16.dp))
        Text(vm.join.message, textAlign = TextAlign.Center)
        if (vm.join.phase == "failed") TextButton(onClick = { core.back() }) { Text(stringResource(R.string.common_back)) }
    }
}

private enum class PresenceAction { Enroll, Revoke }

@Composable
fun DeviceScreen(core: MusterCore, vm: ViewModel) {
    val member = vm.network.membersList.firstOrNull { it.deviceId == vm.selectedDevice }
    if (member == null) { Text(stringResource(R.string.device_not_found), Modifier.padding(24.dp)); return }
    /** What this page offers for the member, as the core decided it. */
    val actions = vm.deviceActions
    var editing by remember { mutableStateOf(false) }
    var presenceAction by remember(member.deviceId) { mutableStateOf<PresenceAction?>(null) }
    var grantLocked by remember(member.deviceId) { mutableStateOf(false) }
    var removing by remember { mutableStateOf(false) }
    var ssh by remember { mutableStateOf(false) }
    LazyColumn(Modifier.fillMaxSize()) {
        item { ListItem(headlineContent = { Text(stringResource(R.string.device_kind)) }, supportingContent = { Text(member.kind) }) }
        item { ListItem(headlineContent = { Text(stringResource(R.string.device_role)) }, supportingContent = { Text(member.role) }) }
        if (member.vip.isNotEmpty()) item { ListItem(headlineContent = { Text(stringResource(R.string.device_virtual_ip)) }, supportingContent = { Text(member.vip) }) }
        item { ListItem(headlineContent = { Text(stringResource(R.string.device_fingerprint)) }, supportingContent = { Text(member.fingerprint, fontFamily = FontFamily.Monospace) }) }
        if (member.link.isNotEmpty()) item { ListItem(headlineContent = { Text(stringResource(R.string.device_link)) }, supportingContent = { Text(member.link) }) }
        // From the link heartbeat; empty until the device reports it.
        item { ListItem(headlineContent = { Text(stringResource(R.string.device_version)) }, supportingContent = { Text(member.version.ifEmpty { stringResource(R.string.device_not_reported) }) }) }
        item { ListItem(headlineContent = { Text(stringResource(R.string.device_commit)) }, supportingContent = { Text(member.commit.ifEmpty { stringResource(R.string.device_not_reported) }, fontFamily = FontFamily.Monospace) }) }
        val lockedUse = vm.deviceLockedUseList.firstOrNull { it.deviceId == member.deviceId }
        val mask = vm.deviceBlackoutList.firstOrNull { it.deviceId == member.deviceId }
        if (lockedUse != null || mask != null) item { DeviceControlTiles(core, lockedUse, mask) }
        if (vm.selectedDeviceHasServices) {
            item { SectionHeader(stringResource(R.string.device_section_use)) }
            item { ListItem(modifier = Modifier.clickable { core.openBrowser(member.deviceId) }, headlineContent = { Text(stringResource(R.string.device_chrome_browser), color = MaterialTheme.colorScheme.primary) }) }
            item { ListItem(modifier = Modifier.clickable { core.openAgents() }, headlineContent = { Text(stringResource(R.string.device_agent_sessions), color = MaterialTheme.colorScheme.primary) }) }
            item { ListItem(modifier = Modifier.clickable { core.openTerminals() }, headlineContent = { Text(stringResource(R.string.workspace_terminals), color = MaterialTheme.colorScheme.primary) }) }
            if (actions.canCover) {
                item { ListItem(modifier = Modifier.clickable { core.setCover(true, member.deviceId) }, headlineContent = { Text(stringResource(R.string.device_cover_screen), color = MaterialTheme.colorScheme.primary) }) }
                item { ListItem(modifier = Modifier.clickable { core.setCover(false, member.deviceId) }, headlineContent = { Text(stringResource(R.string.device_uncover_screen), color = MaterialTheme.colorScheme.primary) }) }
            }
            if (actions.canSsh) {
                item { ListItem(modifier = Modifier.clickable { ssh = true }, headlineContent = { Text("SSH", color = MaterialTheme.colorScheme.primary) }) } // i18n: protocol name
            }
        }
        if (actions.showAccess) {
            item { SectionHeader(stringResource(R.string.device_access_other)) }
            items(vm.deviceAccess.sectionsList, key = { it.id }) { ListItem(headlineContent = { Text(it.title) }, supportingContent = { Text(it.summary) }) }
        }
        if (actions.canEditAccess) {
            item { ListItem(modifier = Modifier.clickable { editing = true }, headlineContent = { Text(stringResource(R.string.device_change_access), color = MaterialTheme.colorScheme.primary) }) }
        }
        if (actions.hasPresenceEnrolled()) {
            item {
                ListItem(
                    headlineContent = { Text(stringResource(R.string.device_presence_key)) },
                    supportingContent = { Text(stringResource(if (actions.presenceEnrolled) R.string.device_presence_enrolled else R.string.device_presence_not_enrolled)) },
                    trailingContent = {
                        Column {
                            TextButton(onClick = { grantLocked = false; presenceAction = PresenceAction.Enroll }) {
                                Text(stringResource(if (actions.presenceEnrolled) R.string.device_enroll_current_key else R.string.device_enroll_ellipsis))
                            }
                            if (actions.presenceEnrolled) {
                                TextButton(onClick = { presenceAction = PresenceAction.Revoke }) { Text(stringResource(R.string.device_revoke_ellipsis)) }
                            }
                        }
                    },
                )
            }
        }
        if (actions.canRemove) {
            item { ListItem(modifier = Modifier.clickable { removing = true }, headlineContent = { Text(stringResource(R.string.device_remove_from_network), color = MaterialTheme.colorScheme.error) }) }
        }
    }
    if (editing) AccessEditor(stringResource(R.string.device_access_for, member.name), vm.deviceAccess, { editing = false }, member.role) { scopes, role, clearPorts ->
        core.setScopes(member.deviceId, scopes, role, clearPorts); editing = false
    }
    if (presenceAction != null && actions.hasPresenceEnrolled()) {
        val revoke = presenceAction == PresenceAction.Revoke
        AlertDialog(
            onDismissRequest = { presenceAction = null },
            title = { Text(stringResource(if (revoke) R.string.device_revoke_presence_title else R.string.device_enroll_presence_title)) },
            text = {
                Column {
                    Text(member.name)
                    if (!revoke) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Checkbox(checked = grantLocked, onCheckedChange = { grantLocked = it })
                            Text(stringResource(R.string.device_grant_locked_control))
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = {
                core.setMemberPresence(member.deviceId, revoke, !revoke && grantLocked)
                presenceAction = null
            }) { Text(stringResource(if (revoke) R.string.device_revoke else R.string.device_enroll)) } },
            dismissButton = { TextButton(onClick = { presenceAction = null }) { Text(stringResource(R.string.common_cancel)) } },
        )
    }
    if (removing) AlertDialog(
        onDismissRequest = { removing = false },
        title = { Text(stringResource(R.string.device_remove_title, member.name)) },
        text = { Text(stringResource(R.string.device_remove_body)) },
        confirmButton = { TextButton(onClick = { core.removeDevice(member.deviceId); removing = false }) { Text(stringResource(R.string.common_remove), color = MaterialTheme.colorScheme.error) } },
        dismissButton = { TextButton(onClick = { removing = false }) { Text(stringResource(R.string.common_cancel)) } },
    )
    if (ssh) SshDialog({ ssh = false }) { user, port -> core.openSsh(port, user, 80, 24); ssh = false }
}

/** In-app SSH from this phone to the selected device, opened as a terminal. */
@Composable
fun SshDialog(onDismiss: () -> Unit, onConnect: (String, Int) -> Unit) {
    var user by remember { mutableStateOf("") }
    var port by remember { mutableStateOf("22") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("SSH") }, // i18n: protocol name
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                MusterTextField(user, { user = it }, label = stringResource(R.string.ssh_user), singleLine = true, monospace = true)
                MusterTextField(port, { port = it }, label = stringResource(R.string.ssh_port), singleLine = true, monospace = true)
                Text(stringResource(R.string.ssh_hint), style = MaterialTheme.typography.bodySmall)
            }
        },
        confirmButton = { TextButton(onClick = { onConnect(user.trim(), port.toIntOrNull() ?: 22) }, enabled = user.isNotBlank()) { Text(stringResource(R.string.ssh_connect)) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.common_cancel)) } },
    )
}

internal enum class SettingsGroup(@StringRes val title: Int) {
    Permissions(R.string.settings_group_permissions), Display(R.string.settings_group_display),
    Network(R.string.settings_group_network), Device(R.string.settings_group_device),
}

/**
 * The app's display language (ADR 0018): the system's, or Android 13's
 * per-app language, which Android Settings › Apps › Muster › Language sets
 * too. `tag` is what LocaleManager takes; the activity is recreated on a
 * change and passes the language its resources resolved to the core.
 */
private enum class AppLanguage(val tag: String) { SYSTEM(""), ENGLISH("en"), CHINESE("zh-Hans") }

@RequiresApi(Build.VERSION_CODES.TIRAMISU)
private fun appLanguage(context: Context): AppLanguage {
    val locales = context.getSystemService(LocaleManager::class.java).applicationLocales
    return when {
        locales.isEmpty -> AppLanguage.SYSTEM
        locales[0].language == "zh" -> AppLanguage.CHINESE
        else -> AppLanguage.ENGLISH
    }
}

@RequiresApi(Build.VERSION_CODES.TIRAMISU)
private fun setAppLanguage(context: Context, language: AppLanguage) {
    context.getSystemService(LocaleManager::class.java).applicationLocales =
        if (language == AppLanguage.SYSTEM) LocaleList.getEmptyLocaleList() else LocaleList.forLanguageTags(language.tag)
}

@Composable
private fun WorkStyleChoice(core: MusterCore, completed: Boolean, current: WorkStyle) {
    val styles = if (completed) listOf(
        WorkStyle.ONE_LINE to R.string.work_one,
        WorkStyle.ISSUES to R.string.work_history,
        WorkStyle.CHANGES_AND_CHECKS to R.string.work_checks,
    ) else listOf(
        WorkStyle.LATEST_STEP to R.string.work_latest,
        WorkStyle.ISSUES to R.string.work_issues,
        WorkStyle.STEP_LIST to R.string.work_steps,
    )
    val common = listOf(
        WorkStyle.SHOW_ALL to R.string.work_all,
        WorkStyle.COLLAPSE_COMMANDS to R.string.work_collapse,
        WorkStyle.FINAL_ONLY to R.string.work_final,
    )
    Column(Modifier.padding(horizontal = 16.dp)) {
        (styles + common).forEach { (style, label) ->
            Row(
                Modifier.fillMaxWidth().clickable { core.setWorkDisplay(completed, style) }.padding(vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                RadioButton(selected = style == current, onClick = null)
                Text(stringResource(label), Modifier.padding(start = 8.dp))
            }
        }
    }
}

/** System, English or 简体中文; the two languages are named in their own language. */
@RequiresApi(Build.VERSION_CODES.TIRAMISU)
@Composable
private fun LanguageChoice() {
    val context = LocalContext.current
    var current by remember { mutableStateOf(appLanguage(context)) }
    Column(Modifier.padding(horizontal = 16.dp)) {
        AppLanguage.entries.forEach { option ->
            Row(
                Modifier.fillMaxWidth().clickable {
                    if (option != current) { current = option; setAppLanguage(context, option) }
                }.padding(vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                RadioButton(selected = option == current, onClick = null)
                Text(
                    when (option) {
                        AppLanguage.SYSTEM -> stringResource(R.string.settings_language_system)
                        AppLanguage.ENGLISH -> "English" // i18n: a language's own name, the same in every language
                        AppLanguage.CHINESE -> "简体中文" // i18n: a language's own name, the same in every language
                    },
                    Modifier.padding(start = 8.dp),
                )
            }
        }
        Text(stringResource(R.string.settings_language_footer), style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
internal fun SettingsScreen(core: MusterCore, vm: ViewModel, model: MusterModel, group: SettingsGroup?, selectGroup: (SettingsGroup) -> Unit) {
    val clipboard = LocalClipboardManager.current
    var deciding by remember { mutableStateOf<PendingJoin?>(null) }
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    LazyColumn(Modifier.fillMaxSize()) {
        when (group) {
            null -> items(SettingsGroup.entries.toList()) { category ->
                ListItem(
                    headlineContent = { Text(stringResource(category.title)) },
                    trailingContent = { Text("›", color = secondary) },
                    modifier = Modifier.clickable { selectGroup(category) },
                )
            }
            SettingsGroup.Permissions -> {
                if (vm.network.accessMode.isNotEmpty()) {
                    item {
                        ListItem(
                            headlineContent = { Text(stringResource(R.string.settings_access_mode)) },
                            // access_mode is an id: basic | advanced.
                            supportingContent = { Text(stringResource(if (vm.network.accessMode == "basic") R.string.settings_access_basic else R.string.settings_access_advanced)) },
                            trailingContent = {
                                if (vm.canInvite) {
                                    val basic = vm.network.accessMode == "basic"
                                    TextButton(onClick = { core.setNetworkAccessMode(if (basic) "advanced" else "basic") }) {
                                        Text(stringResource(if (basic) R.string.settings_use_advanced else R.string.settings_use_basic))
                                    }
                                }
                            },
                        )
                    }
                }
                items(vm.pendingList, key = { "pending-${it.deviceId}" }) { join ->
                    PendingJoinRow(join, approve = { deciding = join }, reject = { core.decideJoin(join.deviceId, false, reason = "rejected") })
                }
                items(vm.network.membersList, key = { it.deviceId }) { member ->
                    MemberRow(member) { core.selectDevice(member.deviceId) }
                    val lockedUse = vm.deviceLockedUseList.firstOrNull { it.deviceId == member.deviceId }
                    val mask = vm.deviceBlackoutList.firstOrNull { it.deviceId == member.deviceId }
                    if (lockedUse != null || mask != null) DeviceControlTiles(core, lockedUse, mask)
                }
                if (vm.canInvite) {
                    item {
                        TextButton(onClick = { core.showInvite() }, Modifier.padding(start = 8.dp)) {
                            Icon(Icons.Default.QrCode, null); Spacer(Modifier.width(8.dp)); Text(stringResource(R.string.network_invite_device))
                        }
                    }
                }
            }
            SettingsGroup.Display -> {
                // Android 13 and later choose an app's language; older versions follow the system.
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    item { SectionHeader(stringResource(R.string.settings_language)) }
                    item { LanguageChoice() }
                }
                if (vm.hasWorkDisplay()) {
                    item { SectionHeader(stringResource(R.string.work_working)) }
                    item { WorkStyleChoice(core, false, vm.workDisplay.working) }
                    item { SectionHeader(stringResource(R.string.work_worked)) }
                    item { WorkStyleChoice(core, true, vm.workDisplay.worked) }
                }
                item { SectionHeader(stringResource(R.string.settings_half_fold)) }
                item {
                    val preference by model.display.preference.collectAsState()
                    Column(Modifier.padding(horizontal = 16.dp)) {
                        Text(stringResource(R.string.settings_half_fold_hint),
                            style = MaterialTheme.typography.bodySmall, color = secondary)
                        FlexPreference.entries.forEach { option ->
                            Row(Modifier.fillMaxWidth().clickable { model.display.select(option) }.padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                                RadioButton(selected = option == preference, onClick = null)
                                Text(stringResource(option.titleRes), Modifier.padding(start = 8.dp))
                            }
                        }
                    }
                }
                item {
                    ListItem(
                        headlineContent = { Text(stringResource(R.string.settings_muster_keyboard)) },
                        supportingContent = { Text(stringResource(R.string.settings_muster_keyboard_hint)) },
                        trailingContent = { Switch(!KeyboardPrefs.systemKeyboard, { KeyboardPrefs.useSystem(!it) }) },
                    )
                }
                item {
                    ListItem(
                        headlineContent = { Text(stringResource(R.string.settings_terminal_keyboard)) },
                        supportingContent = { Text(stringResource(R.string.settings_terminal_keyboard_hint)) },
                        trailingContent = { Switch(!KeyboardPrefs.terminalSystemKeyboard, { KeyboardPrefs.useSystemInTerminal(!it) }) },
                    )
                }
            }
            SettingsGroup.Network -> {
                item { SectionHeader(stringResource(R.string.network_relay)) }
                item { Box(Modifier.padding(horizontal = 16.dp)) { RelayEditor(core, vm) } }
            }
            SettingsGroup.Device -> {
                item {
                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text(vm.self.name)
                        Text(vm.self.fingerprint, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, color = secondary)
                        val notReported = stringResource(R.string.device_not_reported)
                        Text(stringResource(R.string.settings_device_key, vm.self.keyLabel), style = MaterialTheme.typography.bodySmall, color = secondary)
                        Text(stringResource(if (model.keys.presencePublicKey != null) R.string.settings_presence_key_keystore else R.string.settings_presence_key_none),
                            style = MaterialTheme.typography.bodySmall, color = secondary)
                        Text(stringResource(R.string.settings_device_version, vm.self.version.ifEmpty { notReported }), style = MaterialTheme.typography.bodySmall, color = secondary)
                        Text(stringResource(R.string.settings_device_commit, vm.self.commit.ifEmpty { notReported }), fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, color = secondary)
                    }
                }
                core.sshPublicKeyLine()?.let { line ->
                    item {
                        ListItem(headlineContent = { Text(stringResource(R.string.settings_ssh_public_key)) },
                            supportingContent = { Text(line, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, maxLines = 3) },
                            trailingContent = { TextButton(onClick = { clipboard.setText(AnnotatedString(line)) }) { Text(stringResource(R.string.common_copy)) } })
                    }
                }
            }
        }
    }
    deciding?.let { join ->
        AccessEditor(stringResource(R.string.network_approve_named, join.name), vm.joinAccess, onDismiss = { deciding = null }) { scopes, _, _ ->
            core.decideJoin(join.deviceId, true, scopes); deciding = null
        }
    }
}

/** Locked Use and the forced mask side by side (ADR 0004); Rust decides what each switch allows. */
@Composable
private fun DeviceControlTiles(core: MusterCore, lockedUse: muster.app.DeviceLockedUseView?, mask: muster.app.DeviceBlackoutView?) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        lockedUse?.let { control ->
            DeviceControlTile(stringResource(R.string.device_locked_use), control.status, control.on, control.enabled, busy = false, Modifier.weight(1f)) {
                core.setDeviceLockedUse(it, control.deviceId)
            }
        }
        mask?.let { control ->
            DeviceControlTile(stringResource(R.string.device_force_cover), control.status, control.on, control.enabled, control.busy, Modifier.weight(1f)) {
                core.setBlackout(it, control.deviceId)
            }
        }
    }
}

@Composable
private fun DeviceControlTile(title: String, status: String, on: Boolean, enabled: Boolean, busy: Boolean, modifier: Modifier, set: (Boolean) -> Unit) {
    Column(
        modifier.background(MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.5f), RoundedCornerShape(12.dp)).padding(12.dp, 8.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(title, Modifier.weight(1f), style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (busy) CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp)
            Switch(checked = on, enabled = enabled, onCheckedChange = set)
        }
        Text(status, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 3, overflow = TextOverflow.Ellipsis)
    }
}
