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
| Presence key | Shell (`Presence.cs`, `PresencePrompt.cs`) | Separate non-exportable TPM P-256 key with forced interactive protection |
| Keep Awake | Shell (`PowerMenu.cs`) | `HKCU\Software\Muster\Desktop\KeepAwakeFlags` (1 system, 2 display) |
| Language | Shell (`Language.cs`) | `HKCU\Software\Muster\Desktop\Language` |
| Automatic updates | Shell (`DesktopUpdates.cs`) | Same key; see [DESKTOP_UPDATES.md](DESKTOP_UPDATES.md) |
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
| Composer | `ChatInput.cs`, `AttachmentPreview.cs`, `QueuedMessages.cs`, `LockedUseStatus.cs`, `ChatOptionsDialog.cs`, `VoiceInputDialog.cs` |
| Transcript | `HistoryTranscript.cs`, `HistoryTranscript.Prompts.cs`, `TranscriptKinds.cs`, `TranscriptSteps.cs`, `TranscriptDiffs.cs`, `TranscriptViewport.cs`, `JumpToLatest.cs`, `MarkdownLinks.cs`, `RichText.cs`, `NamedRichTextBox.cs` |
| Files and Git | `SourcePreview.cs`, `WorktreeNavigation.cs`, `SessionTabs.cs` |
| Terminals | `TerminalGrid.cs`, `TerminalRowLayout.cs`, `TerminalKeyboard.cs`, `TerminalDirectory.cs`, `ConversationTerminal.cs`, `RunHistoryDialog.cs` |
| Traces | `SessionTrace.cs`, `TraceOverview.cs` |
| Remote desktop | `RemoteWorkspace.cs`, `RemoteStreamSettingsDialog.cs` ([REMOTE_DESKTOP.md](REMOTE_DESKTOP.md)) |
| Settings and network | `RelayDialog.cs`, `InvitePanel.cs`, `PasteInviteDialog.cs`, `AccessDialog.cs`, `SharingDialog.cs`, `ServiceGrantsDialog.cs`, `OpenPortsDialog.cs` |
| Browser | `BrowserPanel.cs` |
| Power, language, strings | `PowerMenu.cs`, `Language.cs`, `L.cs`, `Strings.resx`, `Strings.zh-Hans.resx` |
| Core bridge | `Core.cs`, `Program.cs` |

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
  choices kept for the open conversation. Rust supplies the defaults.
- Every RichEdit window has a UI Automation name (`EM_SETUIANAME`), so
  screen readers and test scripts can find it.

## Desktop chats on Windows

The Chats page drives signed Claude and ChatGPT apps through UI
Automation in an unlocked interactive session. The adapter is Rust in
`muster-platform/src/windows/` (`chat.rs`, `provider.rs`, and `code.rs`
for the ChatGPT app). It checks the
provider's identity, resolves the conversation, fences input, and verifies
the thread link before drafting and again before submitting. How sends
work is in [DESKTOP_WRITERS.md](DESKTOP_WRITERS.md).

The sidebar's catalog and search notices go one per line into a read-only,
selectable, wrapping text field with a vertical scroll bar
(`AgentSidebar.cs`), so sessions stay reachable when several peers fail.

## How to test

- .NET tests in `src/native/tests`: `windows-agent-catalog`,
  `windows-composer`, `windows-terminal`, `windows-window`,
  `windows-worktree`. Each is a small console project that builds the
  shell's sources and checks one area.
- `src/native/tests/windows-uia-fixture.ps1` drives the GUI by UI
  Automation; `windows-installer-command.ps1` and
  `windows-node-upgrade.ps1` check the installer and node upgrade.
- Rust parts: `cargo test -p muster-agent local_path`,
  `cargo test -p musterd --test windows_managed_terminal` on Windows. The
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
