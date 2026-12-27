# ADR 0019: The Windows app

- Date: 2026-12-18
- Status: Accepted
- Domain: windows-app
- Fact document: [WINDOWS_APP.md](../WINDOWS_APP.md)
- Related: [ADR 0002](0002-network.md), [ADR 0003](0003-identity-and-access.md),
  [ADR 0005](0005-desktop-writers.md), [ADR 0008](0008-native-cli-sessions.md),
  [ADR 0009](0009-session-catalog.md), [ADR 0010](0010-conversation-view.md),
  [ADR 0015](0015-terminals.md), [ADR 0018](0018-mac-app.md),
  [ADR 0020](0020-mobile-apps.md), [ADR 0021](0021-updates-and-distribution.md),
  [ADR 0022](0022-diagnostics.md)

## Context

The Windows x64 desktop is a WinForms shell (`src/native/windows`) over the
Shared Rust core in `muster_ffi.dll`. Beside it run the daemon
`musterd.exe`, the command line, a network-only node, and the Wintun
helper. The device identity is a per-user TPM key.

The shell follows the same rule as every platform app (AGENTS.md,
"Cross-platform architecture"): it renders view models, collects input,
sends typed intents and adapts what only Windows provides. Most of the
archived records here brought one Mac feature to Windows. Each one
repeated that rule for its own screen. Together they describe a desktop
that mirrors the Mac's workspace, drawn with native WinForms and RichEdit
controls, and checked with UI Automation.

This record consolidates the archived records listed under "Records it
replaces".

## Decision

### 1. Processes, identity and startup

- `Muster.exe` is a single-file WinForms app. It loads `muster_ffi.dll` and
  starts the daemon through the same Shared Rust startup ABI as the Mac
  (`muster_desktop_check`, `muster_desktop_prepare`;
  [ADR 0018](0018-mac-app.md) §2). On Windows the shell answers only
  `Register`, `RecoverStopped` and `Inspect`: it starts `musterd.exe --log`
  as its own child and never installs a service. Automatic preparation is a
  Mac choice; when the daemon is not running, the Windows window shows a
  Start button first. (was 0235, 0236)
- State lives in `%LOCALAPPDATA%\Muster` (store and `musterd.sock`), or
  `MUSTER_DIR` for development. `Muster.exe --connect-installed` attaches to
  the installed node and never starts one. (was 0236)
- The daemon signs with a persistent per-user P-256 key in the Microsoft
  Platform Crypto Provider (TPM) and holds an exclusive owner lock on the
  identity and roster. Development never weakens this; it uses a separate
  fixture (§3). (was 0232, 0235, 0236)
- A network-only node (`muster-vnet.exe`) can run without the desktop. It
  joins with the existing invite and administrator approval, refuses
  application and forward streams, and stops its adapter when its signed
  membership or address changes. Packet handling, Wintun and the
  `MusterNetwork` service belong to [ADR 0002](0002-network.md) and
  [ADR 0021](0021-updates-and-distribution.md). (was 0232)
- The presence key is a separate, persisted, non-exportable TPM P-256 key
  with mandatory interactive protection. Registration is refused when the
  provider can sign silently (`Presence.cs` probes with a silent handle).
  The wire format and administrator enrollment are unchanged
  ([ADR 0003](0003-identity-and-access.md)). (was 0234)
- Desktop chats drive signed Claude and ChatGPT windows in the interactive
  session through UI Automation. Conversation resolution, input fencing and
  send receipts are shared with the macOS adapter
  ([ADR 0005](0005-desktop-writers.md)). For Claude Chat the adapter
  temporarily restores an iconic window without asking for focus and
  guards cleanup against intervening input ([ADR 0006](0006-accessibility-control.md)).
  The Codex title menu is found by
  the legacy selector, or else by the one named, enabled, expandable button
  in the chat toolbar; the exact thread link is verified before drafting
  and again before submitting. (was 0234, 0488)
- The shell writes the same bounded application log as the Mac app
  ([ADR 0022](0022-diagnostics.md)). (was 0235)
- Reserve 8 MiB of main-thread stack for the unoptimized MSVC CLI.
  Keep the release linker defaults. Check the packaged CLI with
  `--version` and `--help` without starting a node.
- Install both Debug and Release with the machine MSI. The desktop
  delegates updates to Shared Rust and the service in
  [ADR 0021](0021-updates-and-distribution.md).
  (was 0466)

### 2. One maximized window per user session

- `DesktopInstance` takes a named mutex scoped to the current user and
  session before it builds the window or the Rust client. A second launch
  activates the marked window of the first, restoring it if minimized.
  Installed and development builds share the mutex. The command line,
  daemon and network node have their own lifecycles. (was 0239, 0250)
- The window opens maximized with normal chrome and taskbar; a window the
  user resized keeps its size. (was 0239)

### 3. Development as the signed-in user

- `dev.ps1` builds the shell, FFI and command line into a user-writable
  Cargo target and has three modes. Client attaches to the installed node
  with its own view cache and logs. Daemon runs the `local-dev` Cargo
  example: a synthetic identity, a fresh temporary store, loopback, and no
  driver; it is never in the installer. Isolated starts that fixture and
  connects a GUI built with `MusterIsolatedDevelopment`, with device
  authentication and presence callbacks off, and shuts the fixture down
  when the GUI closes. `-Release` reuses a release build. (was 0236, 0250)
- An isolated launch that finds a GUI already open exits with a message;
  it never activates the live window as if it were its own. (was 0250)

### 4. Workspace layout and navigation

- The toolbar holds the workspace switcher, which follows the Mac's root
  and split-page rules and shows Multica only when Rust projects it. Agents
  search sits on the right; Settings and Refresh sit under Tools. (was 0275,
  0530)
- The directory has its own column, about a quarter of the window; the
  conversation title, tabs, content, actions and composer stay together in
  the detail column. The directory root shows a centered welcome view.
  (was 0264, 0275)
- One sidebar (`AgentSidebar`) serves the Agents root and its chat, file
  and Git pages: shared sections, search, device filter, create actions
  and row menus. Selection is restored by action identity across refreshes.
  Parent rows support inline disclosure, the context menu and arrow keys.
  Agents and Terminals share one device strip (`DeviceMenu`), with the
  picker when choices overflow ([ADR 0020](0020-mobile-apps.md) §2).
  (was 0264, 0530)
- Back is shown when the core allows it, except on split conversations,
  where it is redundant. Back sends a one-step intent with the displayed
  path, so a late second click cannot pop an unseen parent. Alt+Left is
  Back and Ctrl+comma is Settings; a terminal grid keeps its own input.
  Navigation always goes through the draft-preserving intent path.
  (was 0263, 0530)
- Each one-shot button menu lives only as long as its anchor control
  (`ButtonMenu`), and is released after the current input event so the
  chosen item can finish. (was 0256)

### 5. Agents and desktop chats

- Session creation collects input in native controls from the hosts,
  providers, pending states and refused draft that Rust supplies, and sends
  the same typed intents as the Apple app. Context actions resolve against
  the selected Rust row and its current flags. Known platform information
  omits incompatible hosts; unknown platforms stay eligible for the live
  preflight. (was 0241)
- Ending a side chat asks first, with Cancel as the default. The shell
  captures the conversation key when the dialog opens; Rust checks it
  against the active conversation before ending. (was 0272)
- The desktop chats sidebar (`DesktopChatSidebar`) shows the projected
  provider picker, host, directory and errors. Cached rows stay readable,
  but opening is disabled until a live probe verifies a host; the cached
  device is only a preference for that probe. An unreachable host clears
  the route at once. (was 0249, 0273)
- Folders that Windows reports with the verbatim prefix (`\\?\`) are
  written in plain form when parsing the plain form gives the same file
  (`muster_agent::local_path`); otherwise they stay verbatim. This rule is
  shared Rust and applies to CLI sessions on Windows
  ([ADR 0008](0008-native-cli-sessions.md)). (was 0443)
- Catalog and search notices go one per line into a read-only, selectable,
  wrapping text field with a vertical scroll bar, so sessions stay reachable
  when several peers fail. (was 0267)

### 6. Conversation

- The composer keeps a native editor revision scoped to the Rust draft
  key. A receipt applies only to the revision it was submitted from. The
  shell renders the unconfirmed-send message with retry and dismiss, and
  the completion suggestion, through existing intents. Rust owns
  persistence, delivery evidence and retry. (was 0237)
- Attachments come from a file picker, drag and drop, or a pasted image,
  within the count and byte limits in `ChatView`, and travel in
  `AgentSend`. Return sends, Shift+Return adds a line, and IME
  composition is left to the editor. (was 0238)
- The editor and Send sit in one rounded surface, with attachment, model
  and send controls below the editor. The provider message queue shows
  above the composer; Locked Use status and its Cancel show beside it.
  (was 0265, 0266, 0276, 0531)
- Model and effort open in an owned dialog that sends only the chosen
  name. The shell relays `WM_ACTIVATEAPP`, so switching applications still
  cancels protected calls by Rust's lifecycle rules. (was 0254)
- The transcript is one read-only RichEdit for user, system and assistant
  messages. Assistant prose is parsed with Markdig (CommonMark); user
  prompts and code stay literal. Prompts are rounded bubbles (radius 20,
  insets 16 by 10, at most 525 logical pixels wide). Fonts are Segoe UI
  10.5, 9.75 and 9 points, and Consolas 9 for code. (was 0276, 0358, 0532)
- Links are native RichEdit link ranges. Session destinations go through
  `OpenFileLink`; `http`, `https` and `mailto` open in the system handler
  after a user gesture. Rendering does no network or file access.
  (was 0269)
- How a row starts, which steps share a heading and what is translated come
  from Rust with each block. The shell decides folding once for a block, and
  drawing, code, pictures, menus and requests all use that decision. The
  heading of a group merged inside a turn belongs to the turn and the group,
  not to the phase, so a reader's choice stays when the turn ends. A merged
  group of a CLI conversation is a block of its own and, as on the Mac,
  starts anew then.
- A translation is parsed as Markdown in a mode that registers no link: only
  the source can open anything. The prompt of an approval is drawn verbatim
  in the code style, so a command cannot pass for a reply.
- Work steps open from a toolbar menu indexed by turn; expansion choices,
  reasoning disclosure and per-file diffs are kept per block for the open
  conversation, starting from Rust's defaults. Unloaded groups load with
  `AgentLoadWork`. A footer at each turn summary shows time, tokens, cache
  hit and cost from `TurnUsage`. Jump to latest uses the shared
  latest-history intent. (was 0248, 0258, 0259, 0268, 0358)
- Streaming is stable: the shell applies the final state once, appends
  only the new text when the existing text, formatting, links and anchors
  are unchanged, batches document changes and restores the viewport before
  the paint. (was 0531)
- Painting waits for layout. The session list keeps its native control,
  keyboard and accessibility behavior, keeps unchanged entries and composes
  each frame offscreen, so a refresh never shows a half-cleared list.
  Prompt bubbles repaint once RichEdit settles on the intended viewport. A
  newly opened latest page puts the caret at the end; later updates keep
  the selection. Work headings get extra space and secondary tool rows an
  indent in the same selectable document, with the temporary paragraph
  terminator also applied to the final work heading and detail. Ordering,
  disclosure defaults, actions and session identity stay in the Rust
  projection. Repaints coalesce and keep selection, focus, scroll anchors
  and draft text. (was 0545)
- Each RichEdit window is named for UI Automation with `EM_SETUIANAME`
  (`NamedRichTextBox`). (was 0270)
- Headings, step rows and pictures answer a plain click or Enter at the
  caret. They are not RichEdit links: a selection can run across them, and
  a drag, a modified click or a click that only clears a selection opens
  nothing. What was pressed is what opens, also when the view moves before
  the release. A line whose state has changed since is ignored. The menus
  stay for the keyboard and for screen readers.
- A clicked line stays where it is, also until the steps it asked for have
  come or the reader has moved the view. Otherwise the first block that
  starts in the upper half of the view keeps its place, so steps arriving
  above do not push the text being read away; without one, or once it is
  gone, the line at the top does. The reader's own message brings the latest
  row on screen when it is admitted, once.
- Characters RichEdit cannot hold (NUL, U+FFF9 to U+FFFF) are drawn as one
  visible sign each. RichEdit refuses or drops them, and every offset after
  them would be wrong.
- The editor is read-only while a draft is translated before its send, as
  during a handoff.
- The step rows under a closed group, their states, paired translations,
  the reply actions, the translation switch, the draft handoff, wrap-up
  replies and whether the model can change all come from Rust's projection
  ([ADR 0010](0010-conversation-view.md)). The shell adds the drawing.
- Opening a transcript picture fetches the original
  ([ADR 0026](0026-original-conversation-images.md)). A page opened from
  the conversation leaves the hidden transcript untouched, so Back returns
  to the same place.
- Recording and playback are effects only Windows provides. The clip and
  the reply's sound stay in process memory. A recording that nobody can see
  any more (another conversation or tab, a closed window, a locked or
  disconnected session) is thrown away. One that has ended goes on. Playback answers Rust once, when sound starts or
  cannot start.

### 7. Files and terminals

- Session files and Git views render in a selectable source preview. Recorded
  changes open by their summary ID and path. Each worktree read is bound to
  its request in Rust. File links are confined in file-URL space, so a
  Windows client can browse a POSIX session. (was 0243)
- Terminals select their device through projected service devices and
  `OpenTerminals`. `TerminalGrid` draws Rust's rows, styles and cursor,
  reports size only for a resizable session, and sends keys, text and
  pastes as typed intents; Ctrl+Tab leaves the grid
  ([ADR 0015](0015-terminals.md)). (was 0244, 0245)
- A conversation can open its terminal pane through `SessionTerminalAction`
  and keeps its draft when the pane changes. A Windows host supplies a
  PowerShell attach command using its bundled MSYS2 tmux, and advertises
  its ConPTY capabilities instead of answering device-attribute probes.
  The user runs the copied command. (was 0247, 0255)

### 8. Settings, network and browser

- Settings shows the local endpoint, relay state, address and tunnel, and
  edits the relay in an owned dialog through `SetRelay`; blank or unchanged
  input changes nothing. (was 0251)
- The Network shortcut opens Settings at the member list. A member opens
  by ID and shows only that member. (was 0252)
- An invite shows as a QR code drawn locally with ZXing.Net from the exact
  `InviteView` text. `ScanQr` on Windows is a paste dialog; Rust validates
  and joins. (was 0253)
- Settings lists its pages by identity, and follows a section that Rust
  asks for once per request. It covers how each message type and merged
  group shows, the group headings with their preview, the translation
  languages, the LLM API gateways, voice input and problem reports
  ([ADR 0022](0022-diagnostics.md)). The Agent page is always listed: its
  languages belong to this viewer and need no gateway here. An edited gateway draft never moves to
  a revision it did not start from, and a typed key is sent with one save
  and then forgotten.
- The browser panel renders `BrowserView`, checks status, and offers the
  same request presets as the Apple app. For Chrome it copies the
  `chrome://extensions/` address and shows the extension folder; Chrome owns
  navigation and approval. (was 0260, 0261)
- The API keys of the LLM gateways and voice input
  ([ADR 0010](0010-conversation-view.md) §5a, §6) are files in the daemon's
  own directory, `secrets\<item>.dpapi`, sealed with the signed-in user's
  DPAPI key and bound to the item's name. The folder admits that user
  alone, and a link in its place is refused. Another account, a
  copied disk or a backup cannot open them; another program of the same
  user can, unlike a Mac Keychain item. Credential Manager was not used: it
  caps an entry at 2,560 bytes, less than a full gateway record, and gives
  the same protection.

### 9. Power and language

- A Power menu offers Keep Awake (on by default) and Keep Screen On. The
  shell calls `SetThreadExecutionState` on the GUI thread and releases it on
  exit. The choice is stored in
  `HKCU\Software\Muster\Desktop\KeepAwakeFlags` (1 system, 2 display).
  Development launches leave it alone. (was 0274)
- Display strings follow [ADR 0018](0018-mac-app.md) §8. The shell's own
  text is in `Strings.resx` and `Strings.zh-Hans.resx`, shown with `L.T`
  and `L.F`; the choice is `HKCU\Software\Muster\Desktop\Language`.

## Alternatives

- **Launch Chrome's extensions page from the app.** Replaced by copying the
  address: Chrome opened a new tab instead of the page, both on a fresh
  start and when sent to a running profile. (was 0260, 0261)
- **Run development builds elevated, or against the production identity
  with a test signer.** Rejected: the production daemon keeps its TPM
  identity and exclusive lock; development uses a fixture. (was 0236)
- **Let the provider key sign silently and ask for confirmation in the
  app.** Rejected: presence must come from the key's own protection.
  (was 0234)
- **Answer terminal device-attribute probes in the client.** Rejected: the
  replies landed inside unfinished shell commands. The host advertises
  static ConPTY capabilities instead. (was 0255)

## Consequences

- Window labels from `Strings.resx` change language only after the app
  reopens; text from Rust changes at once. (was 0412)
- The shell starts `musterd.exe` itself; there is no Windows service for the
  daemon yet, and device acceptance needs the interactive Windows account.
  (was 0235, 0236)
- A computer that runs the network-only node must close it before the full
  desktop starts for the same account, because both hold the identity's
  exclusive lock. (was 0232, 0236)
- The Codex title-menu selector depends on the provider's toolbar shape and
  must be checked when ChatGPT changes. (was 0488)
- Local development MSI installs need explicit administrator approval.

## Verification

- .NET test projects under `src/native/tests`, run together by
  `windows-shell-tests.ps1` and by CI: `windows-agent-catalog`
  (settings pages, message display, merge groups, translation languages,
  gateways, reports, composer layout, recording, playback,
  sidebar, browser panel, chat options, desktop chats sidebar, device
  picker, invites, language, Locked Use status, new session, Power menu,
  presence prompt, queued messages, voice input, workspace layout),
  `windows-composer`, `windows-terminal` (button menus, conversation
  terminal, run history), `windows-window`, and `windows-worktree`
  (images, previews, clicks, related sessions, traces, links, steps,
  viewport).
- Scripts: `src/native/tests/windows-uia-fixture.ps1`,
  `windows-installer-command.ps1`, `windows-node-upgrade.ps1`.
- Rust: every crate's tests run on Windows, in CI too, except
  `muster-fileguard-ffi`, which is Unix code. Among them are the
  `muster-agent` `local_path` tests,
  `musterd/tests/windows_managed_terminal.rs` and the shared intent tests in
  `muster-app-core`.
- Open acceptance: TPM presence registration on real hardware, desktop chat
  control against signed Claude and ChatGPT apps, a real microphone and one
  that Windows withholds, and the high-DPI and high-contrast checks in
  [WINDOWS_AGENT_DEVELOPMENT.md](../WINDOWS_AGENT_DEVELOPMENT.md). These
  need an interactive Windows session.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0232](archive/0232-windows-vnet-node.md) | Run a network-only node on Windows | In force: §1 (network details: ADR 0002) |
| [0234](archive/0234-windows-desktop-control.md) | Windows desktop chat control and presence | In force: §1 |
| [0235](archive/0235-integrate-windows-desktop.md) | Integrate the Windows desktop with the current shared runtime | In force: §1; the history merge is a release record with no lasting decision |
| [0236](archive/0236-unprivileged-windows-development.md) | Run Windows development builds as the signed-in user | In force: §1, §3 |
| [0237](archive/0237-windows-composer-draft-revisions.md) | Bind Windows chat actions to the active editor revision | In force: §6 |
| [0238](archive/0238-windows-composer-attachments-and-return.md) | Adapt desktop chat attachments and Return to Windows | In force: §6 |
| [0239](archive/0239-windows-single-maximized-desktop.md) | Open one maximized Windows desktop per user session | In force: §2 |
| [0241](archive/0241-windows-agent-session-actions.md) | Expose session creation and catalog actions on Windows | In force: §5 |
| [0243](archive/0243-windows-session-file-previews.md) | Show session files and recorded changes on Windows | In force: §7 |
| [0244](archive/0244-windows-terminal-catalog.md) | Select the terminal host on Windows | In force: §7 |
| [0245](archive/0245-windows-interactive-terminal-grid.md) | Render and operate the shared terminal grid on Windows | In force: §7 |
| [0247](archive/0247-windows-conversation-terminal.md) | Open the session terminal from a Windows conversation | In force: §7 |
| [0248](archive/0248-windows-transcript-work-steps.md) | Inspect conversation work steps on Windows | In force: §6 |
| [0249](archive/0249-windows-desktop-chat-sidebar.md) | Keep the desktop chat directory beside the Windows conversation | Amended by 0273: §5 |
| [0250](archive/0250-windows-isolated-gui-development.md) | Run the Windows development GUI with its own local daemon | In force: §2, §3 |
| [0251](archive/0251-windows-local-relay-settings.md) | Show and configure the local relay on Windows | In force: §8 |
| [0252](archive/0252-windows-network-member-details.md) | Display the selected network member on Windows | In force: §8 |
| [0253](archive/0253-windows-network-invitations.md) | Display and paste network invitations on Windows | In force: §8 |
| [0254](archive/0254-windows-conversation-options.md) | Show conversation model and reasoning options in a Windows dialog | In force: §6 |
| [0255](archive/0255-windows-managed-terminal-handoff.md) | Attach a Windows desktop client to the conversation shell | In force: §7 |
| [0256](archive/0256-windows-button-menu-lifetime.md) | Bind Windows action menus to their anchor control | In force: §4 |
| [0258](archive/0258-windows-transcript-file-diffs.md) | Inspect file diffs in Windows conversations | In force: §6 |
| [0259](archive/0259-windows-jump-to-latest.md) | Jump to the latest conversation messages on Windows | In force: §6 |
| [0260](archive/0260-windows-chrome-extension-setup.md) | Expose Chrome extension setup and connection checks on Windows | Amended by 0261: §8 |
| [0261](archive/0261-windows-chrome-management-address.md) | Copy the Chrome extension management address on Windows | In force: §8 |
| [0263](archive/0263-windows-back-and-settings-shortcuts.md) | Use shared Back availability and desktop navigation shortcuts on Windows | Amended by 0530: §4 |
| [0264](archive/0264-windows-agent-directory.md) | Keep the Agents directory visible beside Windows session details | In force: §4 |
| [0265](archive/0265-windows-queued-messages.md) | Show the provider message queue beside the Windows composer | In force: §6 |
| [0266](archive/0266-windows-conversation-locked-use-status.md) | Show pending Locked Use in Windows conversations | In force: §6 |
| [0268](archive/0268-windows-turn-summary.md) | Display turn accounting in Windows conversations | In force: §6 |
| [0269](archive/0269-windows-transcript-links.md) | Open Markdown links from Windows conversations | In force: §6 |
| [0270](archive/0270-windows-reader-accessibility.md) | Name Windows transcript and preview readers for accessibility | In force: §6 |
| [0272](archive/0272-windows-side-chat-end-confirmation.md) | Confirm ending a side chat on Windows | In force: §5 |
| [0273](archive/0273-desktop-chat-cached-host.md) | Verify the host before enabling a restored desktop chat directory | In force: §5 |
| [0274](archive/0274-windows-keep-awake.md) | Keep the Windows desktop awake while Muster is running | In force: §9 |
| [0275](archive/0275-windows-workspace-layout.md) | Give the Windows directory and conversation separate panes | Amended by 0530: §4 |
| [0276](archive/0276-windows-chat-markdown-and-composer.md) | Render conversation Markdown and distinguish user input on Windows | Amended by 0531 and 0532: §6 |
| [0358](archive/0358-windows-reasoning-disclosure.md) | Honor reasoning disclosure in the Windows transcript | In force: §6 |
| [0443](archive/0443-plain-windows-folder-paths.md) | Write Windows folders without the verbatim prefix | In force: §5 (shared Rust rule for CLI sessions; belongs with ADR 0008) |
| [0488](archive/0488-windows-codex-title-menu.md) | Resolve the Windows Codex title menu before 1.8.0 | In force: §1 (selector; belongs with ADR 0005); the release milestone has no lasting decision |
| [0530](archive/0530-windows-desktop-workspace.md) | Align the Windows workspace with the Mac desktop | In force: §4 |
| [0531](archive/0531-windows-session-refresh.md) | Keep the Windows conversation stable during streaming | In force: §6 |
| [0532](archive/0532-windows-prompt-bubbles.md) | Group Windows prompt text in rounded bubbles | In force: §6 |
| [0545](archive/0545-windows-conversation-paint.md) | Paint the Windows session list and conversation after layout | In force: §6 (merged from main as an amendment, 2026-12-18) |

## Amendments

- 2026-12-27 — Support minimized Claude Chat and stale UIA editors.
  Verify a single matching turn from each paired viewer and check the
  original foreground and minimized state afterward.

Later changes to this decision rewrite the sections above and add a dated
entry here: what changed, why, and how it was verified.

- 2026-12-28: §6 and §8 follow the shared conversation of 26.12.27: message
  display, merged steps, group headings with a live example, translated
  tables, translation only, the translation languages and the Agent page.
  Without them Windows drew directly shown reasoning as a closed row and
  translations as Markdown source, lost translated tables, and never asked
  for older prose on screen. The shell validates nothing: Rust owns the
  heading syntax and drops an incomplete set of preferences, so whole records
  are sent. Verified with the five .NET suites at 192 DPI on synthetic views
  and by screenshots. 20 corrections from the reviews were taken back one at
  a time, and a test failed each time. The installed app, a real gateway and
  a real screen reader were not used.

- 2026-12-27: §6 and §8 bring the conversation, the composer and Settings
  level with the Mac app of the same date: step rows and translations in the
  transcript, reply actions, originals of pictures, the microphone,
  playback, the draft handoff, the Working and Worked styles, gateways and
  problem reports. Clicks were kept out of RichEdit's link ranges because
  links break a selection and cannot tell a drag from a click. Recording
  uses `winmm` and playback the WinRT player, so no package is added.
  Verified with the five .NET suites at 192 and 96 DPI on synthetic views,
  by screenshots, and with the window and the core against the isolated
  development daemon: gateways saved, refused and cleared, a voice service
  on loopback tested, the styles and a report opened. No microphone was
  attached, and the installed app was not run. A review of the whole change
  then found, and tests now hold, the rules on pressed lines, the reading
  position, unprintable characters and the read-only editor.

- 2026-12-27: §8 stores API keys on Windows, which the gateways and voice
  input need. Verified with `muster-platform` `secret::` tests: sealed
  bytes, item binding, damage, the folder's access list and a junction in
  its place.

- 2026-12-18: §6 paints the session list and the conversation after
  layout. A refresh in the installed viewer exposed a partly cleared list,
  and a long thread could show a prompt without its bubble until the next
  scroll. Delaying the refresh would risk stale actions, and separate bubble
  windows would break continuous selection. WindowsAgentCatalog and
  WindowsWorktree passed at 192 DPI; the installed paired check of refresh,
  history, disclosure and return to latest is reported separately. (Written
  as archived ADR 0545 on main the same day, then folded in here.)

- 2026-12-20. Use the same WiX machine installation for both profiles to
  exercise service registration during development. Both local packages
  compiled and passed MSI table checks. Live service installation remains open.
- 2026-12-20. The unoptimized Windows CLI exhausted its default stack
  before printing its version. Scope the linker setting to that binary
  and profile to keep the normal command parser and runtime path.

- 2026-12-20. A changing elapsed time caused a full RichEdit reload on
  each tick. Replace only the changing digits of an unchanged work heading.
  Keep a stable reading position across tail changes, including long histories,
  while following the bottom only for a reader already there. Avoid freezing
  the clock or suppressing history updates. Check native document writes,
  scroll position and selection in Windows tests and separately on a paired node.

- 2026-12-20. A managed update stops the current user's daemon. Treat
  the first verified post-update launch as recovery through the normal
  preparation ABI. Other launches still ask before starting a stopped
  daemon. Attach-only and isolated viewers cannot claim recovery. Test
  both ordinary startup and a real service upgrade with a running node.
