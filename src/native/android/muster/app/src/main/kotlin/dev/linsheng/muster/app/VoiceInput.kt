package dev.linsheng.muster.app

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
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
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import dev.linsheng.muster.app.input.MusterTextField
import dev.linsheng.muster.core.MusterCore
import muster.v1.VoiceInputRequest
import muster.v1.VoiceInputStatus
import muster.v1.voiceInputRequest

// Voice input's settings (ADR 0010), opened from the composer's microphone
// before a service is set up (ADR 0020). Presets fill the fields, the key
// field is write-only, and Shared Rust validates, stores and tests. Where the
// runtime cannot keep the key, it says so in `message` and nothing else is shown.

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun VoiceSetupSheet(core: MusterCore, status: VoiceInputStatus, ready: Boolean, done: () -> Unit) {
    LaunchedEffect(Unit) { core.voiceInput(voiceInputRequest { action = VoiceInputRequest.Action.GET }) }
    LaunchedEffect(ready) { if (ready) done() }
    ModalBottomSheet(onDismissRequest = done) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.voice_title), Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
            TextButton(onClick = done) { Text(stringResource(R.string.common_done)) }
        }
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(16.dp, 8.dp, 16.dp, 24.dp)) {
            VoiceInputSettings(core, status)
        }
    }
}

@Composable
fun VoiceInputSettings(core: MusterCore, status: VoiceInputStatus) {
    var preset by remember { mutableStateOf("custom") }
    var format by remember { mutableStateOf("openai") }
    var baseUrl by remember { mutableStateOf("") }
    var model by remember { mutableStateOf("") }
    var language by remember { mutableStateOf("") }
    var apiKey by remember { mutableStateOf("") }
    var enabled by remember { mutableStateOf(true) }
    var loaded by remember { mutableStateOf(false) }
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant

    /** A preset fills the fields; Custom keeps what is typed. A key typed for one service never goes to another. */
    fun choose(id: String) {
        preset = id
        val chosen = status.presetsList.firstOrNull { it.id == id } ?: return
        format = chosen.apiFormat.ifEmpty { "openai" }
        if (chosen.baseUrl.isNotEmpty() && chosen.baseUrl != baseUrl.trim()) {
            apiKey = ""
            baseUrl = chosen.baseUrl
        }
        if (id != "custom") model = chosen.model
        if (format != "openai") language = ""
    }

    // What is saved, once; with nothing saved, the first preset (DeepSeek).
    LaunchedEffect(status) {
        if (loaded || status.presetsList.isEmpty()) return@LaunchedEffect
        loaded = true
        if (!status.keyStored && status.baseUrl.isEmpty()) {
            choose(status.presetsList.first().id)
            return@LaunchedEffect
        }
        format = status.apiFormat.ifEmpty { "openai" }
        baseUrl = status.baseUrl
        model = status.model
        language = status.language
        enabled = status.enabled
        preset = status.presetsList.firstOrNull { it.id != "custom" && it.apiFormat == format && it.baseUrl == baseUrl }?.id ?: "custom"
    }

    if (!status.supported) {
        Text(status.message.ifEmpty { stringResource(R.string.voice_unavailable) }, color = secondary)
        return
    }
    val current = status.presetsList.firstOrNull { it.id == preset }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        var menu by remember { mutableStateOf(false) }
        Box {
            TextButton(onClick = { menu = true }) {
                Text(stringResource(R.string.voice_service, current?.label ?: preset))
                Icon(Icons.Default.ArrowDropDown, null)
            }
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                status.presetsList.forEach { p ->
                    DropdownMenuItem(text = { Text(p.label) }, onClick = { menu = false; choose(p.id) })
                }
            }
        }
        MusterTextField(baseUrl, { baseUrl = it }, Modifier.fillMaxWidth(), label = stringResource(R.string.voice_api_url),
            placeholder = current?.baseUrl?.ifEmpty { null } ?: "https://example.com/v1", singleLine = true) // i18n: an example URL
        if (format == "openai") {
            MusterTextField(model, { model = it }, Modifier.fillMaxWidth(), label = stringResource(R.string.chat_options_model),
                placeholder = stringResource(R.string.voice_model_placeholder), singleLine = true)
            MusterTextField(language, { language = it }, Modifier.fillMaxWidth(), label = stringResource(R.string.voice_language),
                placeholder = stringResource(R.string.voice_language_placeholder), singleLine = true)
        }
        // Rust sends the stored key only to the address it was saved for.
        val keepsKey = status.keyStored && baseUrl.trim().trimEnd('/') == status.keyBaseUrl
        // Write-only and kept off the in-app keyboard's suggestions.
        OutlinedTextField(
            apiKey, { apiKey = it }, Modifier.fillMaxWidth(), label = { Text(stringResource(R.string.voice_api_key)) },
            placeholder = { Text(stringResource(if (keepsKey) R.string.voice_api_key_saved else R.string.voice_api_key_required)) }, singleLine = true,
            visualTransformation = PasswordVisualTransformation(),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
        )
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.voice_show_microphone), Modifier.weight(1f))
            Switch(checked = enabled, onCheckedChange = { enabled = it })
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            TextButton(onClick = {
                val key = apiKey
                apiKey = ""
                loaded = true
                core.voiceInput(voiceInputRequest {
                    action = VoiceInputRequest.Action.SAVE
                    this.enabled = enabled
                    apiFormat = format
                    this.baseUrl = baseUrl.trim()
                    this.model = model.trim()
                    this.language = language.trim()
                    this.apiKey = key
                })
            }, enabled = !status.busy) { Text(stringResource(R.string.common_save)) }
            TextButton(
                onClick = { core.voiceInput(voiceInputRequest { action = VoiceInputRequest.Action.TEST }) },
                enabled = !status.busy && status.keyStored && status.baseUrl.isNotEmpty(),
            ) { Text(stringResource(R.string.voice_test_connection)) }
            if (status.keyStored) {
                TextButton(onClick = {
                    apiKey = ""
                    enabled = false
                    core.voiceInput(voiceInputRequest { action = VoiceInputRequest.Action.CLEAR_KEY })
                }, enabled = !status.busy) { Text(stringResource(R.string.voice_delete_api_key), color = MaterialTheme.colorScheme.error) }
            }
            if (status.busy) CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
        }
        if (status.message.isNotEmpty()) Text(status.message, style = MaterialTheme.typography.bodyMedium, color = secondary)
        current?.hint?.takeIf { it.isNotEmpty() }?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = secondary) }
        Text(
            stringResource(R.string.voice_footer),
            style = MaterialTheme.typography.bodySmall, color = secondary,
        )
    }
}
