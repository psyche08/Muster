package dev.linsheng.muster.app

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.ViewAgenda
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.VerticalDivider
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.linsheng.muster.app.display.FlexPreference
import dev.linsheng.muster.app.display.FoldDisplay
import dev.linsheng.muster.app.display.WorkspaceArea
import dev.linsheng.muster.app.display.WorkspaceLayout
import dev.linsheng.muster.app.display.titleRes
import dev.linsheng.muster.app.display.workspaceLayout
import dev.linsheng.muster.app.input.KeyboardHost
import dev.linsheng.muster.app.input.KeyboardPrefs
import dev.linsheng.muster.app.input.MusterKeyboard
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import dev.linsheng.muster.core.MusterCore
import kotlinx.coroutines.delay
import muster.app.AppUpdateAction
import muster.app.Screen
import muster.app.Toast
import muster.app.ViewModel

@Composable
fun MusterTheme(content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme(), content = content)
}

/** The workspace tabs, where the switcher replaces the title (the core never shows HOME: it routes it to AGENTS). */
private val roots = setOf(Screen.DESKTOP_CHATS, Screen.AGENTS, Screen.TERMINALS)

/** What a side-by-side split shows beside the workspace's list. */
private val details = setOf(Screen.CHAT, Screen.FILES, Screen.FILE, Screen.GIT, Screen.TERMINAL)

/** The half-fold split the root resolved for the workspace on screen (top and bottom, or side by side). */
val LocalWorkspaceLayout = compositionLocalOf { WorkspaceLayout() }

/** One composable per screen the core names; the core owns the stack, so back is an intent. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MusterRoot(model: MusterModel) {
    val vm by model.viewModel.collectAsStateWithLifecycle()
    val core = model.core
    val scanRequest by model.scanRequest.collectAsState()
    val authenticating by model.authenticating.collectAsState()
    val context = LocalContext.current
    val density = LocalDensity.current
    var chatOptions by remember { mutableStateOf(false) }
    val preference by model.display.preference.collectAsState()
    val geometry by model.display.geometry.collectAsState()
    val keyboardSession = KeyboardHost.session
    var area by remember { mutableStateOf(WorkspaceArea()) }
    val inAppKeyboardHeight = KeyboardPrefs.keyboardHeight
    val layout = remember(area, geometry, preference, inAppKeyboardHeight) {
        // The in-app keyboard is not the IME, so the OS does not report its height.
        val fold = if (inAppKeyboardHeight > geometry.keyboardHeight) geometry.copy(keyboardHeight = inAppKeyboardHeight) else geometry
        workspaceLayout(area, fold, preference)
    }

    LaunchedEffect(scanRequest) {
        if (scanRequest != null) {
            val options = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
            GmsBarcodeScanning.getClient(context, options).startScan()
                .addOnSuccessListener { model.scanned(it.rawValue) }
                .addOnCanceledListener { model.scanned(null) }
                .addOnFailureListener { model.scanned(null) }
        }
    }
    var settingsGroup by rememberSaveable(Screen.SETTINGS in vm.navigationPathList) {
        mutableStateOf<SettingsGroup?>(null)
    }
    val activeSettingsGroup = settingsGroup.takeIf { vm.screen == Screen.SETTINGS }
    val navigateBack: () -> Unit = {
        if (activeSettingsGroup != null) settingsGroup = null else core.back()
    }
    val atRoot = vm.screen in roots
    // The workspace's list on the left, the conversation or terminal on the right.
    val split = layout.side && (atRoot || vm.screen in details)
    // Beside the list a conversation or terminal needs no Back: another row replaces it.
    val showsBack = (vm.canGoBack || activeSettingsGroup != null) && authenticating == null && !(split && (vm.screen == Screen.CHAT || vm.screen == Screen.TERMINAL))
    // Where the layout button applies: a conversation, a terminal or a split workspace.
    val showsLayout = split || atRoot || vm.screen == Screen.CHAT || vm.screen == Screen.TERMINAL
    // Back is the core's decision; nothing navigates while a local authentication is up.
    BackHandler(enabled = (vm.canGoBack || activeSettingsGroup != null) && authenticating == null, onBack = navigateBack)

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    if (atRoot || split) {
                        WorkspaceSwitcher(core, vm)
                    } else if (vm.screen == Screen.CHAT) {
                        Column {
                            Text(title(vm), style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(chatSubtitle(vm.chat), style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    } else {
                        Text(activeSettingsGroup?.let { stringResource(it.title) } ?: title(vm), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                },
                navigationIcon = {
                    if (showsBack) {
                        IconButton(onClick = navigateBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.common_back)) }
                    }
                },
                actions = {
                    if (vm.busy) CircularProgressIndicator(Modifier.padding(end = 8.dp).size(20.dp), strokeWidth = 2.dp)
                    if (showsLayout) LayoutMenu(model.display, preference)
                    when (vm.screen) {
                        Screen.CHAT -> ChatActions(core, vm) { chatOptions = true }
                        Screen.TERMINAL -> IconButton(onClick = { core.closeTerminal() }) { Icon(Icons.Default.Close, stringResource(R.string.common_close)) }
                        else -> {}
                    }
                    // Settings holds invites and join approvals; the badge says one waits.
                    if (atRoot) {
                        IconButton(onClick = { core.navigate(Screen.SETTINGS) }) {
                            BadgedBox(badge = { if (vm.pendingList.isNotEmpty()) Badge() }) {
                                Icon(Icons.Default.Settings, stringResource(if (vm.pendingList.isNotEmpty()) R.string.settings_join_waiting else R.string.settings_title))
                            }
                        }
                    }
                },
            )
        },
        // The in-app keyboard sits below the content like an IME would, so the
        // workspace shrinks above it and the half-fold layout counts its height.
        bottomBar = {
            keyboardSession?.let { session -> MusterKeyboard(session.target, session.enter, session.compact) }
        },
    ) { padding ->
        Box(
            Modifier.fillMaxSize().padding(padding).onGloballyPositioned { coordinates ->
                val position = coordinates.positionInWindow()
                with(density) {
                    area = WorkspaceArea(
                        left = position.x.toDp().value.toDouble(), top = position.y.toDp().value.toDouble(),
                        width = coordinates.size.width.toDp().value.toDouble(), height = coordinates.size.height.toDp().value.toDouble(),
                    )
                }
            },
        ) {
            CompositionLocalProvider(LocalWorkspaceLayout provides layout) {
                if (split) {
                    Row(Modifier.fillMaxSize()) {
                        Box(Modifier.width(layout.listWidth.dp).fillMaxHeight()) {
                            when (vm.workspace) {
                                Screen.TERMINALS -> TerminalsScreen(core, vm)
                                Screen.DESKTOP_CHATS -> DesktopChatsScreen(core, vm)
                                else -> HomeScreen(core, vm)
                            }
                        }
                        Box(Modifier.width(layout.gapWidth.dp).fillMaxHeight(), contentAlignment = Alignment.Center) { VerticalDivider() }
                        Box(Modifier.weight(1f).fillMaxHeight()) {
                            if (atRoot) WorkspaceWelcome(vm.workspace) else ScreenContent(core, vm, model, settingsGroup) { settingsGroup = it }
                        }
                    }
                } else {
                    ScreenContent(core, vm, model, settingsGroup) { settingsGroup = it }
                }
            }
            ToastStack(vm.toastsList, Modifier.align(Alignment.BottomCenter)) { core.dismiss(it) }
            authenticating?.let { reason -> AuthenticatingOverlay(reason, Modifier.align(Alignment.Center)) }
        }
    }
    if (chatOptions) ChatOptionsSheet(core, vm.chat) { chatOptions = false }
    // The phone update reminder (ADR 0417): Rust decides when it shows and
    // what it says; "Update" has Rust open the download page.
    if (vm.hasAppUpdate()) {
        val prompt = vm.appUpdate
        AlertDialog(
            onDismissRequest = { core.appUpdate(AppUpdateAction.Action.LATER_VALUE) },
            title = { Text(prompt.title) },
            text = { Text(prompt.message) },
            confirmButton = { TextButton(onClick = { core.appUpdate(AppUpdateAction.Action.OPEN_VALUE) }) { Text(prompt.openLabel) } },
            dismissButton = { TextButton(onClick = { core.appUpdate(AppUpdateAction.Action.LATER_VALUE) }) { Text(prompt.laterLabel) } },
        )
    }
}

@Composable
private fun ScreenContent(core: MusterCore, vm: ViewModel, model: MusterModel, settingsGroup: SettingsGroup?, selectSettingsGroup: (SettingsGroup) -> Unit) {
    when (vm.screen) {
        Screen.ONBOARDING -> OnboardingScreen(core, vm)
        Screen.INVITE -> InviteScreen(core, vm)
        Screen.JOIN -> JoinScreen(core, vm)
        Screen.DEVICE -> DeviceScreen(core, vm)
        Screen.HOME, Screen.AGENTS -> HomeScreen(core, vm)
        Screen.CHAT -> ChatScreen(core, vm)
        Screen.DESKTOP_CHATS -> DesktopChatsScreen(core, vm)
        Screen.TERMINALS -> TerminalsScreen(core, vm)
        Screen.TERMINAL -> TerminalScreen(core, vm)
        Screen.BROWSER -> BrowserScreen(core, vm)
        Screen.SETTINGS -> SettingsScreen(core, vm, model, settingsGroup, selectSettingsGroup)
        Screen.FILES -> FilesScreen(core, vm)
        Screen.FILE -> FileScreen(core, vm)
        Screen.GIT -> GitScreen(core, vm)
        else -> Text(stringResource(R.string.common_unknown_screen), Modifier.padding(24.dp))
    }
}

/** The right pane of a split workspace before anything is chosen. */
@Composable
private fun WorkspaceWelcome(workspace: Screen) {
    val text = stringResource(
        when (workspace) {
            Screen.TERMINALS -> R.string.workspace_welcome_terminals
            Screen.DESKTOP_CHATS -> R.string.workspace_welcome_desktop_chats
            else -> R.string.workspace_welcome_agents
        },
    )
    Column(Modifier.fillMaxSize().padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
        Icon(Icons.Default.ViewAgenda, null, Modifier.size(48.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(text, Modifier.padding(top = 12.dp).widthIn(max = 420.dp), textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** The layout choices: Automatic follows a foldable's posture, the others force a split or none. */
@Composable
private fun LayoutMenu(display: FoldDisplay, preference: FlexPreference) {
    var open by remember { mutableStateOf(false) }
    IconButton(onClick = { open = true }) { Icon(Icons.Default.ViewAgenda, stringResource(R.string.display_layout)) }
    DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
        FlexPreference.entries.forEach { option ->
            DropdownMenuItem(
                text = { Text(stringResource(option.titleRes)) },
                leadingIcon = { if (option == preference) Icon(Icons.Default.Check, null) },
                onClick = { open = false; display.select(option) },
            )
        }
    }
}

@Composable
private fun title(vm: ViewModel): String = when (vm.screen) {
    Screen.ONBOARDING -> stringResource(R.string.title_welcome)
    Screen.INVITE -> stringResource(R.string.title_invite_device)
    Screen.JOIN -> stringResource(R.string.title_joining)
    Screen.DEVICE -> vm.network.membersList.firstOrNull { it.deviceId == vm.selectedDevice }?.name ?: stringResource(R.string.title_device)
    Screen.AGENTS, Screen.HOME -> stringResource(R.string.workspace_agents)
    Screen.CHAT -> vm.chat.session.title.ifEmpty { stringResource(R.string.title_chat) }
    Screen.DESKTOP_CHATS -> stringResource(R.string.title_chat)
    Screen.TERMINALS -> stringResource(R.string.workspace_terminals)
    Screen.TERMINAL -> if (vm.terminal.session.isEmpty()) stringResource(R.string.title_terminal) else "${vm.terminal.source} · ${vm.terminal.session.take(8)}"
    Screen.BROWSER -> "Muster Extension" // i18n: product name, the same in both languages
    Screen.SETTINGS -> stringResource(R.string.settings_title)
    Screen.FILES -> vm.files.path.ifEmpty { stringResource(R.string.title_files) }
    Screen.FILE -> vm.file.path
    Screen.GIT -> if (vm.git.diffCommit.isEmpty()) stringResource(R.string.title_git_log) else vm.git.diffCommit.take(8)
    else -> "Muster" // i18n: brand
}

/** A conversation's actions, as the Apple shells offer them. */
@Composable
private fun ChatActions(core: MusterCore, vm: ViewModel, options: () -> Unit) {
    val chat = vm.chat
    if (!chat.canChooseModel && !chat.canBrowseFiles && !chat.canInterrupt && chat.endProcessKey.isEmpty()) return
    var open by remember { mutableStateOf(false) }
    // End process (ADR 0540): the row key Rust offered when the confirmation opened, empty while it is closed. The
    // question closes when the chat stops offering that key, and only that key is sent (ADR 0272).
    var ending by remember { mutableStateOf("") }
    LaunchedEffect(chat.endProcessKey) { if (ending != chat.endProcessKey) ending = "" }
    IconButton(onClick = { open = true }) { Icon(Icons.Default.MoreVert, stringResource(R.string.chat_actions)) }
    DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
        if (chat.canChooseModel) {
            DropdownMenuItem(text = { Text(stringResource(R.string.chat_model_and_effort)) }, onClick = { open = false; options() })
        }
        if (chat.canBrowseFiles) {
            DropdownMenuItem(text = { Text(stringResource(R.string.title_files)) }, onClick = { open = false; core.openFiles() })
            DropdownMenuItem(text = { Text("Git") }, onClick = { open = false; core.openGit() }) // i18n: product name
        }
        if (chat.canInterrupt) {
            DropdownMenuItem(text = { Text(stringResource(R.string.common_stop)) }, onClick = { open = false; core.agentInterrupt() })
        }
        if (chat.endProcessKey.isNotEmpty()) {
            DropdownMenuItem(text = { Text(stringResource(R.string.agent_end_process)) }, onClick = { open = false; ending = chat.endProcessKey })
        }
    }
    if (ending.isNotEmpty()) {
        AlertDialog(
            onDismissRequest = { ending = "" },
            title = { Text(stringResource(R.string.agent_end_process_confirm_title)) },
            text = { Text(stringResource(R.string.agent_end_process_confirm_body)) },
            confirmButton = {
                TextButton(onClick = {
                    val key = ending
                    ending = ""
                    if (key.isNotEmpty() && key == chat.endProcessKey) core.agentEndProcess(key)
                }) { Text(stringResource(R.string.agent_end_process), color = MaterialTheme.colorScheme.error) }
            },
            // Cancel is the default: it takes focus, and back or a tap outside also cancels.
            dismissButton = {
                val cancel = remember { FocusRequester() }
                TextButton(onClick = { ending = "" }, modifier = Modifier.focusRequester(cancel)) { Text(stringResource(R.string.common_cancel)) }
                LaunchedEffect(cancel) { runCatching { cancel.requestFocus() } }
            },
        )
    }
}

/** The core's toasts; each dismisses itself like the Apple shells' (4 s, errors 8 s). */
@Composable
fun ToastStack(toasts: List<Toast>, modifier: Modifier = Modifier, dismiss: (String) -> Unit) {
    Column(modifier.fillMaxWidth().padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        toasts.forEach { toast ->
            key(toast.id) {
                LaunchedEffect(toast.id) {
                    delay(if (toast.error) 8000 else 4000)
                    dismiss(toast.id)
                }
                Surface(
                    Modifier.fillMaxWidth().clickable { dismiss(toast.id) },
                    shape = RoundedCornerShape(10.dp),
                    color = if (toast.error) Color(0xE6C62828) else Color(0xD9424242),
                ) {
                    Text(toast.text, Modifier.padding(10.dp), color = Color.White, style = MaterialTheme.typography.bodyMedium)
                }
            }
        }
    }
}

@Composable
fun AuthenticatingOverlay(reason: String, modifier: Modifier = Modifier) {
    Surface(modifier, shape = RoundedCornerShape(14.dp), tonalElevation = 6.dp) {
        Column(Modifier.padding(20.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            CircularProgressIndicator(Modifier.size(32.dp))
            Text(reason, Modifier.padding(top = 8.dp), style = MaterialTheme.typography.bodyMedium)
        }
    }
}
