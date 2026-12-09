package dev.linsheng.muster.app

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import dev.linsheng.muster.app.input.MusterTextField
import dev.linsheng.muster.core.MusterCore
import muster.app.ViewModel

/**
 * The Chrome extension (Agent Halo Browser) on one device: its setup, and
 * the ad-hoc requests the core forwards to it. The target decides what the
 * extension offers and whether a request is allowed; this screen shows the
 * core's status and result and collects the request text.
 */
@Composable
fun BrowserScreen(core: MusterCore, vm: ViewModel) {
    val browser = vm.browser
    val status = browser.status
    val busy = browser.busy
    var request by remember { mutableStateOf(browser.draft) }
    // A changed draft (a browser link the core received) replaces what is being typed.
    LaunchedEffect(browser.draft) { request = browser.draft }
    val secondary = MaterialTheme.colorScheme.onSurfaceVariant
    Box(Modifier.fillMaxSize()) {
        LazyColumn(Modifier.fillMaxSize()) {
            item(key = "extension") {
                SectionHeader(stringResource(R.string.browser_extension))
                Column(Modifier.fillMaxWidth().padding(16.dp, 4.dp, 16.dp, 8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (status.connected) {
                            Icon(Icons.Default.CheckCircle, null, Modifier.size(18.dp), tint = Color(0xFF43A047))
                            Text(stringResource(R.string.browser_connected), color = Color(0xFF43A047))
                        } else {
                            Icon(Icons.Default.Warning, null, Modifier.size(18.dp), tint = secondary)
                            Text(stringResource(R.string.browser_setup_needed), color = secondary)
                        }
                    }
                    Text(status.message.ifEmpty { stringResource(R.string.browser_checking) }, style = MaterialTheme.typography.bodyMedium)
                    if (browser.local) {
                        TextButton(onClick = { core.browserSetup(install = true) }, enabled = !busy) { Text(stringResource(R.string.browser_set_up_native_host)) }
                        Text(stringResource(R.string.browser_load_unpacked_hint),
                            style = MaterialTheme.typography.bodySmall, color = secondary)
                        if (status.extensionPath.isNotEmpty()) {
                            Text(status.extensionPath, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
                        }
                    } else {
                        Text(stringResource(R.string.browser_remote_setup_hint),
                            style = MaterialTheme.typography.bodySmall, color = secondary)
                    }
                    TextButton(onClick = { core.browserSetup() }, enabled = !busy) { Text(stringResource(R.string.browser_check_connection)) }
                }
            }
            item(key = "access") {
                SectionHeader(stringResource(R.string.browser_remote_access))
                Column(Modifier.fillMaxWidth().padding(16.dp, 4.dp, 16.dp, 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(stringResource(R.string.browser_permissions_hint),
                        style = MaterialTheme.typography.bodySmall, color = secondary)
                    Text(stringResource(R.string.browser_locked_hint),
                        style = MaterialTheme.typography.bodySmall, color = secondary)
                }
            }
            item(key = "request") {
                SectionHeader(stringResource(R.string.browser_request))
                Column(Modifier.fillMaxWidth().padding(16.dp, 4.dp, 16.dp, 8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        OutlinedButton(onClick = { request = "{\"op\":\"tabs\"}" }, enabled = !busy) { Text(stringResource(R.string.browser_list_tabs)) }
                        OutlinedButton(onClick = { request = "{\"op\":\"ping\"}" }, enabled = !busy) { Text(stringResource(R.string.browser_connection_test)) }
                    }
                    MusterTextField(
                        request, { request = it }, Modifier.fillMaxWidth(),
                        placeholder = "{\"op\":\"tabs\"}", enabled = !busy, monospace = true, minHeight = 120.dp, maxHeight = 240.dp, // i18n: protocol: a request in the extension's JSON
                    )
                    Text(stringResource(R.string.browser_snapshot_hint),
                        style = MaterialTheme.typography.bodySmall, color = secondary)
                    Button(onClick = { core.browserRun(request) }, Modifier.fillMaxWidth(), enabled = !busy && request.isNotBlank()) {
                        Text(stringResource(if (browser.local) R.string.common_run else R.string.browser_run_authenticate))
                    }
                }
            }
            if (browser.result.isNotEmpty()) {
                item(key = "result") {
                    SectionHeader(stringResource(R.string.browser_result))
                    Text(browser.result, Modifier.fillMaxWidth().padding(16.dp, 4.dp, 16.dp, 16.dp),
                        fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
                }
            }
        }
        if (busy) {
            Surface(Modifier.align(Alignment.Center), shape = RoundedCornerShape(14.dp), tonalElevation = 6.dp) {
                Column(Modifier.padding(20.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    CircularProgressIndicator(Modifier.size(32.dp))
                    Text(stringResource(R.string.browser_waiting), style = MaterialTheme.typography.bodyMedium)
                }
            }
        }
    }
}
