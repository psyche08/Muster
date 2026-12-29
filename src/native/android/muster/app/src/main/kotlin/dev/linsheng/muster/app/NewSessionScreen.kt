package dev.linsheng.muster.app

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.filled.KeyboardReturn
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.Inventory2
import androidx.compose.material.icons.filled.Layers
import androidx.compose.material.icons.filled.Terminal
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material.icons.filled.Web
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.linsheng.muster.app.input.MusterTextField
import dev.linsheng.muster.core.MusterCore
import muster.app.NativeCreate
import muster.app.NewSessionBrowser
import muster.app.NewSessionPlace
import muster.app.NewSessionView

// The one way to start an agent session (ADR 0020): a device, any provider
// it offers (a native CLI or a desktop app), a folder typed, picked from
// recent folders, projects and environments, or browsed on that device, and
// an optional model. Rust owns every choice; this screen keeps only the text
// being typed. It is drawn in place of the Agents list, above the in-app
// keyboard, rather than in a dialog window that would cover it.

@Composable
fun NewSessionScreen(core: MusterCore, form: NewSessionView, draft: NativeCreate?, close: () -> Unit) {
    var directory by remember { mutableStateOf("") }
    var model by remember { mutableStateOf("") }
    var prompt by remember { mutableStateOf("") }
    var gateway by remember(form.deviceId, form.provider) { mutableStateOf("") }
    var browsing by remember { mutableStateOf(false) }
    val device = form.devicesList.firstOrNull { it.deviceId == form.deviceId }
    val provider = device?.providersList?.firstOrNull { it.id == form.provider }
    val cli = provider?.kind == "cli"
    val deviceName = device?.name ?: stringResource(R.string.new_session_the_device)
    val ready = provider != null && !form.creating && directory.isNotBlank() &&
        (!provider.needsPrompt || prompt.isNotBlank()) && (gateway.isEmpty() || form.gatewaysList.any { it.handle == gateway })

    // Opening starts on the device the Agents screen shows; a kept desktop
    // draft (a creation that failed) comes back as it was.
    LaunchedEffect(Unit) {
        if (draft != null) {
            directory = draft.directory; prompt = draft.prompt; model = draft.model
            core.newSessionSelect(draft.deviceId, draft.provider)
        } else {
            core.newSessionSelect()
        }
    }
    BackHandler { if (browsing) browsing = false else close() }

    if (browsing) {
        FolderBrowser(core, form.deviceId, form.browser, back = { browsing = false }) { chosen ->
            directory = chosen
            browsing = false
        }
        return
    }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = close) { Text(stringResource(R.string.common_cancel)) }
            Text(stringResource(R.string.agent_new_session), Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
            TextButton(
                onClick = {
                    core.createSession(form.deviceId, form.provider, directory.trim(), if (gateway.isEmpty()) model.trim() else "", prompt, gateway)
                    close()
                },
                enabled = ready,
            ) { Text(stringResource(R.string.common_create)) }
        }
        HorizontalDivider()
        Column(
            Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState()).padding(16.dp, 8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            val selected = stringResource(R.string.common_selected)
            Choice(stringResource(R.string.new_session_device), device?.let { if (it.isSelf) stringResource(R.string.new_session_this_device_named, it.name) else it.name } ?: "") { dismiss ->
                form.devicesList.forEach { d ->
                    DropdownMenuItem(
                        text = { Text(if (d.isSelf) stringResource(R.string.new_session_this_device_named, d.name) else d.name) },
                        trailingIcon = { if (d.deviceId == form.deviceId) Icon(Icons.Default.Check, selected) },
                        onClick = {
                            dismiss()
                            if (d.deviceId != form.deviceId) {
                                directory = ""
                                model = ""
                                gateway = ""
                            }
                            core.newSessionSelect(d.deviceId)
                        },
                    )
                }
            }
            Choice(stringResource(R.string.new_session_provider), provider?.label ?: "") { dismiss ->
                device?.providersList?.forEach { p ->
                    DropdownMenuItem(
                        text = { Text(p.label) },
                        leadingIcon = { Icon(if (p.kind == "app") Icons.Default.Web else Icons.Default.Terminal, null) },
                        trailingIcon = { if (p.id == form.provider) Icon(Icons.Default.Check, selected) },
                        onClick = {
                            dismiss()
                            if (p.id != form.provider) {
                                directory = ""
                                model = ""
                                gateway = ""
                            }
                            core.newSessionSelect(form.deviceId, p.id)
                        },
                    )
                }
            }

            SectionHeader(stringResource(R.string.new_session_folder))
            MusterTextField(directory, { directory = it }, Modifier.fillMaxWidth(), label = stringResource(R.string.new_session_absolute_folder, deviceName),
                singleLine = true, monospace = true)
            if (form.canBrowse) {
                OutlinedButton(onClick = { browsing = true }) {
                    Icon(Icons.Default.Folder, null, Modifier.size(18.dp))
                    Spacer(Modifier.width(8.dp))
                    Text(stringResource(R.string.new_session_browse_folders, deviceName), maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            if (form.placesList.isNotEmpty()) {
                SectionHeader(stringResource(R.string.new_session_places))
                form.placesList.forEach { place -> PlaceRow(place, directory == place.path) { directory = place.path } }
            }

            if (!form.fixedTarget) {
                SectionHeader(stringResource(R.string.chat_options_model))
                if (gateway.isEmpty()) Row(verticalAlignment = Alignment.CenterVertically) {
                    MusterTextField(model, { model = it }, Modifier.weight(1f),
                        label = stringResource(R.string.new_session_model_default), singleLine = true)
                    if (form.modelsList.isNotEmpty()) {
                        var open by remember { mutableStateOf(false) }
                        Box {
                            IconButton(onClick = { open = true }) { Icon(Icons.Default.ArrowDropDown, stringResource(R.string.new_session_choose_model)) }
                            DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
                                DropdownMenuItem(text = { Text(stringResource(R.string.new_session_provider_default)) }, onClick = { open = false; model = "" })
                                form.modelsList.forEach { name ->
                                    DropdownMenuItem(text = { Text(name) }, onClick = { open = false; model = name })
                                }
                            }
                        }
                    }
                }
                if (cli) {
                    val personal = stringResource(R.string.new_session_provider_default)
                    val route = form.gatewaysList.firstOrNull { it.handle == gateway }
                    Choice(stringResource(R.string.new_session_use_gateway), route?.name ?: personal) { dismiss ->
                        DropdownMenuItem(text = { Text(personal) }, onClick = { gateway = ""; dismiss() })
                        form.gatewaysList.forEach { option ->
                            DropdownMenuItem(text = { Text(option.name + if (option.external) " · HTTPS" else " · LAN / VNet") },
                                onClick = { gateway = option.handle; dismiss() })
                        }
                    }
                    if (form.gatewayError.isNotEmpty()) Text(form.gatewayError)
                }
                Text(
                    stringResource(if (gateway.isNotEmpty()) R.string.new_session_gateway_hint else R.string.new_session_model_hint),
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            if (provider?.needsPrompt == true) {
                SectionHeader(stringResource(R.string.new_session_first_message))
                MusterTextField(prompt, { prompt = it }, Modifier.fillMaxWidth(), minHeight = 100.dp)
                Text(
                    stringResource(if (form.requiresUnlocked) R.string.new_session_unlocked else R.string.new_session_first_message_hint),
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

/** A labelled value that opens a menu of choices. */
@Composable
private fun Choice(label: String, value: String, items: @Composable (dismiss: () -> Unit) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        Row(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).clickable { open = true }.padding(vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(label, Modifier.weight(1f))
            Text(value, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Icon(Icons.Default.ArrowDropDown, null)
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) { items { open = false } }
    }
}

@Composable
private fun PlaceRow(place: NewSessionPlace, chosen: Boolean, choose: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).clickable(onClick = choose).padding(vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Icon(
            when (place.kind) { "recent" -> Icons.Default.History; "project" -> Icons.Default.Inventory2; else -> Icons.Default.Layers },
            null, Modifier.size(20.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Column(Modifier.weight(1f)) {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(place.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(place.detail, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Text(place.path, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace,
                color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (chosen) Icon(Icons.Default.Check, stringResource(R.string.common_selected), tint = MaterialTheme.colorScheme.primary)
    }
}

/** One folder on the chosen device at a time; Rust lists it (folder names only) and keeps the listing. */
@Composable
private fun FolderBrowser(core: MusterCore, deviceId: String, browser: NewSessionBrowser, back: () -> Unit, choose: (String) -> Unit) {
    LaunchedEffect(Unit) {
        if (browser.path.isEmpty() && !browser.loading) core.newSessionBrowse(deviceId, "")
    }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = back) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.common_back)) }
            Text(if (browser.path.isEmpty()) stringResource(R.string.new_session_folders) else folderName(browser.path), Modifier.weight(1f),
                style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        HorizontalDivider()
        Box(Modifier.fillMaxWidth().weight(1f)) {
            LazyColumn(Modifier.fillMaxSize()) {
                if (browser.error.isNotEmpty()) item(key = "error") {
                    Row(Modifier.fillMaxWidth().padding(16.dp, 10.dp), horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically) {
                        Icon(Icons.Default.Warning, null, Modifier.size(16.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                        Text(browser.error, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
                if (browser.parent.isNotEmpty()) item(key = "up") {
                    Row(
                        Modifier.fillMaxWidth().clickable { core.newSessionBrowse(deviceId, browser.parent) }.padding(16.dp, 12.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.AutoMirrored.Filled.KeyboardReturn, null, Modifier.size(20.dp))
                        Text(stringResource(R.string.new_session_up_to, folderName(browser.parent)))
                    }
                }
                items(browser.entriesList, key = { "entry-${it.path}" }) { entry ->
                    Row(
                        Modifier.fillMaxWidth().clickable { core.newSessionBrowse(deviceId, entry.path) }.padding(16.dp, 12.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Default.Folder, null, Modifier.size(20.dp), tint = MaterialTheme.colorScheme.primary)
                        Text(entry.name, Modifier.weight(1f, fill = false), maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (entry.repository) {
                            Text("git", Modifier.clip(RoundedCornerShape(8.dp)).background(MaterialTheme.colorScheme.surfaceVariant) // i18n: product name
                                .padding(horizontal = 6.dp, vertical = 1.dp),
                                style = MaterialTheme.typography.labelSmall, fontFamily = FontFamily.Monospace)
                        }
                        Spacer(Modifier.weight(1f))
                        Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, Modifier.size(16.dp),
                            tint = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
                if (browser.truncated) item(key = "truncated") {
                    Text(stringResource(R.string.new_session_folders_truncated), Modifier.padding(16.dp, 8.dp),
                        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                if (browser.entriesList.isEmpty() && !browser.loading && browser.error.isEmpty() && browser.path.isNotEmpty()) {
                    item(key = "empty") { Text(stringResource(R.string.new_session_no_subfolders), Modifier.padding(16.dp), color = MaterialTheme.colorScheme.onSurfaceVariant) }
                }
            }
            if (browser.loading && browser.entriesList.isEmpty()) CircularProgressIndicator(Modifier.align(Alignment.Center))
        }
        Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
            Column(Modifier.fillMaxWidth().padding(16.dp, 10.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(browser.path, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace,
                    color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (browser.home.isNotEmpty() && browser.home != browser.path) {
                        TextButton(onClick = { core.newSessionBrowse(deviceId, "") }) {
                            Icon(Icons.Default.Home, null, Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text(stringResource(R.string.new_session_home_folder))
                        }
                    }
                    Spacer(Modifier.weight(1f))
                    Button(onClick = { choose(browser.path) }, enabled = browser.path.isNotEmpty() && !browser.loading) {
                        Text(stringResource(R.string.new_session_use_folder))
                    }
                }
            }
        }
    }
}

/** The last component of a path on either kind of host. */
private fun folderName(path: String): String =
    path.trim('/', '\\').split('/', '\\').lastOrNull { it.isNotEmpty() } ?: path
