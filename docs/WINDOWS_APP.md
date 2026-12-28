# The Windows app

Decisions: [ADR 0019](adr/0019-windows-app.md).

This document describes how the Windows x64 desktop works: its processes,
where state lives, how it starts, and where each screen's code is. For
installing, updating, development modes and building, see the
[Windows README](../src/native/windows/README.md). For driving and checking
the GUI from a script, see the
[Windows agent development guide](WINDOWS_AGENT_DEVELOPMENT.md). Packaging,
the MSI channel and the `MusterNetwork` service are in
[DESKTOP_UPDATES.md](DESKTOP_UPDATES.md).

## Processes

| Process | Role |
|---|---|
| `Muster.exe` | Single-file WinForms shell (.NET 10). Loads `muster_ffi.dll`, renders view models, sends intents, answers effects. |
| `musterd.exe` | The daemon. Started by `Muster.exe` as its child, or by `--resume-existing-device` for an enrolled node. |
| `muster.exe` | Command line with an 8 MiB stack reserve in MSVC Debug builds, in the release's `cli` folder. |
| `muster-vnet.exe` | Network-only node for a computer without the desktop ([network](architecture/network.md)). |
| `muster-update.exe` | Demand-start LocalSystem updater for signed, newer MSI releases. |
| `muster-tun.exe` | Wintun helper; runs as the `MusterNetwork` service when installed. |
| `muster-browser-host.exe` | Chrome native messaging host. |

The shell is thin. Rust decides navigation, device choices, session
identity, action availability and every display string it sends. The shell
adds only what Windows provides: native controls, UI Automation names, the
clipboard, file pickers, the TPM presence prompt, and the power request.

## Where state lives

| State | Owner | Where |
|---|---|---|
| Store, socket, roster, logs | musterd | `%LOCALAPPDATA%\Muster` (`musterd.sock`, `musterd.log`), or `MUSTER_DIR` |
| Device identity | musterd | Per-user P-256 key in the Microsoft Platform Crypto Provider (TPM), with an exclusive owner lock |
| API keys of the LLM gateways and voice input | musterd | `secrets\*.dpapi` in the state directory, sealed with the user's DPAPI key ([ADR 0019](adr/0019-windows-app.md) §8) |
| Diagnostic records | Shell (`DesktopDiagnostics.cs`) | `Diagnostics\performance.jsonl` and `performance.previous.jsonl` in the state directory, at most 2 MiB each, exactly as Rust wrote them |
| Presence key | Shell (`Presence.cs`, `PresencePrompt.cs`) | Separate non-exportable TPM P-256 key with forced interactive protection |
| Keep Awake | Shell (`PowerMenu.cs`) | `HKCU\Software\Muster\Desktop\KeepAwakeFlags` (1 system, 2 display) |
| Language | Shell (`Language.cs`) | `HKCU\Software\Muster\Desktop\Language` |
| Automatic updates | Shell (`DesktopUpdates.cs`) | Same key; see [DESKTOP_UPDATES.md](DESKTOP_UPDATES.md) |
| Test versions | An administrator, through `muster-update.exe` | `HKLM\SOFTWARE\Muster\TestUpdates`; present means allowed ([DESKTOP_UPDATES.md](DESKTOP_UPDATES.md#test-versions-for-windows)) |
| Window ownership | Shell (`DesktopInstance.cs`) | Named mutex scoped to the user and session; a window property marks the owner |
| Drafts, catalog, transcripts | Shared Rust | The core's state; the shell keeps only per-conversation view choices (expanded steps, disclosure) |

## Startup

1. `Program.cs` reads the arguments: none for the normal desktop,
   `--connect-installed` to attach to the installed node, or
   `--connect-isolated <socket>` in an isolated development build.
2. `DesktopInstance.Run` takes the mutex. If another window owns it, the
   new launch activates that window and exits. An isolated launch exits
   with a message instead.
3. `Core.NeedsStart` calls `muster_desktop_check`. If the daemon is not
   running, the window shows "Start musterd". `Core.Open` then calls
   `muster_desktop_prepare`; the shell's callback starts
   `musterd.exe --log` and Rust waits for the socket.
4. `muster_core_new` creates the core with the state directory, socket and
   locale. The shell relays `WM_ACTIVATEAPP` as the core's lifecycle, so
   protected calls are cancelled when the user switches away.

## Code map

| Area | Files |
|---|---|
| Main window, toolbar, navigation | `Desktop.cs`, `WorkspaceStyle.cs`, `WorkspaceWelcome.cs`, `DeviceMenu.cs`, `ButtonMenu.cs` |
| Agents directory and actions | `AgentSidebar.cs`, `AgentRowMenu.cs`, `NewSessionDialog.cs`, `RelatedSessions.cs` |
| Desktop chats | `DesktopChatSidebar.cs` |
| Composer | `ChatInput.cs`, `AttachmentPreview.cs`, `QueuedMessages.cs`, `LockedUseStatus.cs`, `ChatOptionsDialog.cs`, `TranslationBar.cs`, `GlossaryDialog.cs`, `HandoffMenu.cs` |
| Voice and speech | `ComposerVoice.cs`, `VoiceRecorder.cs`, `VoiceInputDialog.cs`, `SpeechPlayer.cs` |
| Transcript | `HistoryTranscript.cs`, `HistoryTranscript.Prompts.cs`, `HistoryTranscript.Pointer.cs`, `TranscriptKinds.cs`, `TranscriptSteps.cs`, `TranscriptReplies.cs`, `TranscriptPictures.cs`, `TranscriptDiffs.cs`, `TranscriptViewport.cs`, `JumpToLatest.cs`, `MarkdownLinks.cs`, `RichText.cs`, `NamedRichTextBox.cs` |
| Files and Git | `SourcePreview.cs`, `PreviewTools.cs`, `ImageView.cs`, `WorktreeNavigation.cs`, `SessionTabs.cs` |
| Terminals | `TerminalGrid.cs`, `TerminalRowLayout.cs`, `TerminalKeyboard.cs`, `TerminalDirectory.cs`, `ConversationTerminal.cs`, `RunHistoryDialog.cs` |
| Traces | `SessionTrace.cs`, `TraceOverview.cs` |
| Remote desktop | `RemoteWorkspace.cs`, `RemoteStreamSettingsDialog.cs` ([REMOTE_DESKTOP.md](REMOTE_DESKTOP.md)) |
| Settings and network | `SettingsGroups.cs`, `SettingRow.cs`, `NotedSwitch.cs`, `WorkDisplaySettings.cs`, `MergeGroupDialog.cs`, `TranslationSettings.cs`, `LlmApiDialog.cs`, `ReportDialog.cs`, `RelayDialog.cs`, `InvitePanel.cs`, `PasteInviteDialog.cs`, `AccessDialog.cs`, `SharingDialog.cs`, `ServiceGrantsDialog.cs`, `OpenPortsDialog.cs` |
| Browser | `BrowserPanel.cs` |
| Power, language, strings | `PowerMenu.cs`, `Language.cs`, `L.cs`, `Strings.resx`, `Strings.zh-Hans.resx` |
| Core bridge | `Core.cs`, `Program.cs`, `DesktopDiagnostics.cs` |

## How the conversation is drawn

- The transcript is one read-only RichEdit control for all roles. Assistant
  prose is parsed with Markdig; user prompts and code stay literal. Prompts
  are drawn as rounded bubbles in the same paint as the text.
- Links are RichEdit link ranges with the destination kept aside. Session
  links go back to Rust with `OpenFileLink`; web and mail links open in the
  system handler only after a click.
- While a reply streams, the shell appends only new text when nothing
  before it changed, batches document changes, and restores the reading
  position before the next paint.
- Painting waits for layout. The session list keeps unchanged entries and
  composes each frame offscreen, so a refresh never shows a half-cleared
  list; prompt bubbles repaint once the transcript settles on the intended
  viewport. A newly opened latest page puts the caret at the end. Work
  headings get extra space and secondary tool rows an indent.
- Expanded work steps, reasoning disclosure and per-file diffs are view
  choices kept for the open conversation, per turn, phase and block. Rust
  supplies the defaults, and the rows shown under a closed group.
- Rust also says how each row starts (`ChatBlock.presentation`). A direct
  row has no heading: reasoning is only its text, and a step shows its
  title, status, detail and output. An expanded or collapsed one, a user or
  assistant message included, has a heading that opens and closes it. A
  closed message keeps its translation error and its reply actions. A
  question never folds.
- Steps that Rust merges inside a turn (`ChatBlock.step_group`) have one
  heading before the first of them, also in the Work steps menu. The choice
  stays when the turn ends. A merged group of a CLI conversation is a
  `working` block instead, whose choice belongs to its phase. Its members
  carry a group with an empty id, so test the group for presence.
- A plain click, or Enter at the caret, on a heading, a step or a picture
  opens or closes it (`HistoryTranscript.Pointer.cs`). These lines are not
  RichEdit links, so a selection can still run across them, and the line
  stays where it was clicked, also while its steps load, until the reader
  moves the view.
- Otherwise a reader at the end follows it, and anyone else keeps the first
  block that starts in the upper half of the view, or else the line at the
  top (`TranscriptViewport`). A message the reader sends brings the end on
  screen.
- `RichText.AppendLiteral` replaces NUL and U+FFF9 to U+FFFF, one character
  for one. RichEdit has none of them, and lines, links and pictures are found
  by their offset.
- An open group whose steps are not loaded asks for them once a line of it
  is on screen. A failed load waits for **Retry loading steps**.
- A translated message is drawn paragraph by paragraph: a reply's
  translation below its source, a prompt's Chinese above it in the same
  bubble. A translation is formatted like other prose, but nothing in it is
  a link or a command. A translated table stands below the source table.
  With **Translation only** the source gives way wherever a translation
  exists; code always stays.
- A message in view that waits for its translation is asked for once. It is
  asked for again after it left the view or stopped waiting in between. What
  is folded asks for nothing.
- The exact command of an approval is drawn in the code font.
- Files, a picture or Git history opened from a conversation leaves the
  hidden transcript as it is, so Back returns to the same place.
- Every RichEdit window has a UI Automation name (`EM_SETUIANAME`), so
  screen readers and test scripts can find it.

## Pictures and file previews

`ImageView` shows transcript originals
([ADR 0026](adr/0026-original-conversation-images.md)), image files and
composer attachments. It fits a picture to the window and zooms to 8 times
(Ctrl+wheel, Ctrl+Plus, Ctrl+Minus, Ctrl+0 or a double click). A picture
over 24 megapixels, or 16,384 pixels on a side, is decoded at 4,096 pixels
on its longest side. Text and diffs have a row with find (Ctrl+F, F3), Wrap
lines (off at first) and Copy.

## Composer, voice and speech

- The translation switch, a term of the draft and the wait before a
  translated draft is sent show above the composer. The draft handoff,
  the model, the microphone and Send are inside it. Voice notices show
  below it.
- When the host cannot translate, the bar says why, or where to set it up,
  and offers **Retry translation connection**. New session shows the reason
  only, because a retry belongs to an open conversation.
- Page Up and Page Down in the composer scroll the conversation while the
  whole draft is visible. A longer draft pages itself, and an input method
  keeps its own pages.
- The microphone records the default Windows input device through `winmm`:
  16 kHz mono 16-bit PCM, at most 120 seconds, in process memory only.
  Shared Rust receives the WAV bytes and sends them to be transcribed. Send
  during a recording ends it and sends the draft once its words are in.
- A recording is thrown away when the conversation or its tab changes, the
  composer goes away or becomes read-only, the window closes, or the Windows session
  is locked, disconnected or logged off.
- When Windows withholds the microphone, the notice opens
  `ms-settings:privacy-microphone`.
- A conversation whose host recognizes speech itself needs no service on
  this PC: the voice setup then only turns the microphone on. In the full
  form a typed key is cleared when a preset names another service, a stored
  key counts only for the address it was saved for, and Test connection
  waits until the form is saved.
- Read aloud plays the MP3 or WAV clip from memory with the WinRT
  `MediaPlayer`. `SpeechPlayer` tells them apart by the first bytes. Windows
  N editions need the Media Feature Pack; without it the request fails and
  Rust says so.

## Settings

The pages are Member permissions, Local sharing, Network, This device,
Appearance, Agent and Updates.

- Entries carry their page (`SettingsGroups.cs`). A section that Rust asks
  for (`ViewModel.settings_section`) is followed once per request: General
  opens Appearance and Access opens Local sharing.
- Appearance sets the Working and Worked styles, how each message type
  starts, which steps share a heading, and the group headings
  ([Conversation](CONVERSATION_WORKBENCH.md#which-steps-appear)). Each change
  is saved at once. One of a message type or of merging sends all row
  preferences, because Rust drops an incomplete set.
- The group editor (`MergeGroupDialog.cs`) sends every edit to Rust as a
  draft and shows the example or the error that comes back. Save is on only
  while the answer belongs to the draft on screen. Closing the editor drops
  the draft.
- Agent starts with the translation languages and display of this viewer
  (`TranslationSettings.cs`), which need no gateway. Windows has no system
  translator, so it offers no engine.
- A page with many choices scrolls (`ChoicesPanel`). The wheel over a closed
  list scrolls the page and never changes a setting (`SettingPicker`). An
  open list keeps the row the reader is on when a new view arrives, and only
  the row it closes on is a choice: Escape takes back what the arrow keys
  passed. Text below the last control that takes the keyboard could not be
  reached without a mouse, so notes stand above their choices, and a switch
  scrolls into view together with its explanation.
- Gateway settings, a window opened from Agent while Rust reports
  `GatewayView.supported`, edits gateways, the route of each service and the glossary as one
  document, saved with the revision it started from. A draft with edits
  never moves to another revision: Save stays off until the reader reloads.
  A key is sent with one save and forgotten, whatever the outcome.
- Local sharing names agents and desktop apps as Rust projects them and
  keeps identifiers it does not know. Everything is saved with `SetPolicy`.
- This device opens the voice input settings and Report a problem
  ([ADR 0022](adr/0022-diagnostics.md)). Closing the report drops it.
- A dialog with `AutoScaleMode.Dpi` builds its controls between
  `SuspendLayout()` and `ResumeLayout(true)`. Otherwise its client size is
  not scaled on a high-DPI display.

## Desktop chats on Windows

The Chats page drives signed Claude and ChatGPT apps through UI
Automation in an unlocked interactive session. The adapter is Rust in
`muster-platform/src/windows/` (`chat.rs`, `provider.rs`, `code.rs` for
Codex threads in the ChatGPT app and `claude_code.rs` for Claude Code
sessions in the Claude app). It checks the
provider's identity, resolves the conversation, fences input, and verifies
the thread link before drafting and again before submitting. How sends
work is in [DESKTOP_WRITERS.md](DESKTOP_WRITERS.md).

Claude Chat can be minimized or in the background before a send.
Muster temporarily restores a minimized window for UI Automation.
Chat and Code use the same window guard when another window fully
covers Claude and Chromium stops drawing its page. Muster
tries to restore the previous foreground window and minimized state
when input and window identity are unchanged. The receipt observer is
read-only and cannot activate a window.

The sidebar's catalog and search notices go one per line into a read-only,
selectable, wrapping text field with a vertical scroll bar
(`AgentSidebar.cs`), so sessions stay reachable when several peers fail.

## How to test

- .NET tests in `src/native/tests`: `windows-agent-catalog`,
  `windows-composer`, `windows-terminal`, `windows-window`,
  `windows-worktree`. Each is a small console project that builds the
  shell's sources and checks one area. `windows-shell-tests.ps1` builds and
  runs all of them, as the Windows CI job does. Set `__COMPAT_LAYER` to
  `DPIUNAWARE` first to see them at 100% scaling on a high-DPI display.
- `src/native/tests/windows-uia-fixture.ps1` drives the GUI by UI
  Automation; `windows-installer-command.ps1` and
  `windows-node-upgrade.ps1` check the installer and node upgrade.
- Rust: `cargo test --workspace --exclude muster-fileguard-ffi` on Windows,
  as the Windows CI job does; the file guard's C interface is Unix code. The
  daemon tests sign with a software key, so they run beside an installed
  daemon and never touch its identity
  ([ADR 0003](adr/0003-identity-and-access.md) §5).
- Interactive checks (high DPI, high contrast, presence prompt, provider
  windows) follow [WINDOWS_AGENT_DEVELOPMENT.md](WINDOWS_AGENT_DEVELOPMENT.md).

## Limits

- Window labels change language only after Muster reopens; Rust text
  changes at once.
- The daemon is not a Windows service. The desktop starts it, or the
  enrolled user resumes it with `musterd.exe --resume-existing-device`.
- Debug and Release use a single WiX MSI family. Bootstrap, ZIP migration
  and local builds require administrator approval. Subsequent signed
  upgrades use `MusterUpdate`. Installed acceptance is still open.
- The full desktop and the network-only node cannot run for the same
  account at the same time.
- Desktop chat control needs an unlocked interactive session and depends
  on the provider apps' UI Automation tree.
