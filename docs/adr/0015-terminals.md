# ADR 0015: Terminals

- Date: 2026-12-18
- Status: Accepted
- Domain: terminals
- Fact document: [TERMINAL_DEV.md](../TERMINAL_DEV.md)
- Related: [ADR 0003](0003-identity-and-access.md) (terminal grants and the
  Linux service account), [ADR 0004](0004-locked-use.md) (Ghostty leases
  and locked creation), [ADR 0010](0010-conversation-view.md) (conversation
  destinations), [ADR 0019](0019-windows-app.md) (the Windows app),
  [ADR 0024](0024-add-ons.md) (the browser extension)

## Context

Muster lets a paired device see and type into terminals on another device.
On macOS the terminals are the user's own iTerm2 and Ghostty windows. On
Linux and Windows they are PTY shells, tmux shells, Windows Terminal consoles
and WSL. A conversation also has its own managed shell, and a shell block in
a conversation can run as a confirmed command.

The forces: several terminal hosts on one device must not hide each other's
failures; native windows must stay the user's own, never typed into by
guesswork; input over a network must keep its order and never replay; frames
must be cheap to send and faithful to the source's look; a locked Mac must
not open a window without an explicit unlock; and a root or service daemon
must not hand out root shells.

Terminal behavior lives in Shared Rust (`muster-terminal`, `musterd`,
`muster-app-core`). Apps render projected frames and forward intents.

This record consolidates the archived records listed under "Records it
replaces". The fact document describes the current state; this record holds
the decisions in force and why.

## Decision

### 1. Sources and identities

- In automatic mode a macOS daemon registers iTerm2 and Ghostty when each is
  installed, and a local tmux host for standalone shells. Linux registers a
  PTY host and local tmux. Windows registers a PTY host and a separate
  Windows Terminal adapter. (was 0035, 0472, 0473)
- Every session ID is qualified by its source (`iterm2:`, `ghostty:`,
  `tmux:`, `pty:`, `windows-terminal:`). The daemon aggregates inventories
  and reports a failed source as an error without hiding the others. Legacy
  unqualified IDs address only the primary adapter. (was 0035)
- Shared Rust projects device-bound creation choices from each host's last
  successful inventory. The source field is an opaque menu selection: it is
  matched to the current host and only its native source is forwarded. Tab
  sources (`iterm2/tab`, `ghostty/tab`) open a tab in iTerm2's current window
  or Ghostty's front window; an unavailable tab fails and is never replaced by
  a new window or a simulated keystroke. (was 0473)
- Agent terminals stay out of the terminal directory. An explicit
  terminal-off setting disables directory creation. Sharing decisions and
  signed roles are unchanged by creation. (was 0473)

### 2. Native windows

- Native creation opens a real window. A managed shell can open in a new
  window only as that window's generation-checked initial command, never by
  typing into an existing shell. Native windows stay independent views;
  closing one does not end a managed shell. Initial commands and host
  selection are Rust-owned. (was 0035, 0033)
- Live iTerm2 connections report transport closure directly. Input sends
  without a session-list preflight. A disconnect ends idle watchers without
  replay. (was 0035)
- Termination is preserved during coalescing, cursor-only changes are sent,
  and a lost notification triggers a resync. Request queueing and response
  wait share one bound; a cancelled request leaves no pending entry and
  submitted input is not replayed. Ghostty cannot be resized and says so with
  an explicit error. (was 0036)
- Ghostty output is read through Accessibility, so it needs an unlocked
  console or a Ghostty terminal lease (see [ADR 0004](0004-locked-use.md)).
  The lease checks resolve the source from the exact ID, also for secondary
  adapters. (was 0035)
- iTerm2 is addressed for Apple Events by its bundle identifier
  (`com.googlecode.iterm2`), so its installed scripting dictionary resolves.
  Muster takes the authenticated iTerm2 connection before it marks window
  creation attempted and submits through that same connection; an
  ambiguous failure after submission stays in the operation ledger.
  (was 0291)

### 3. Creating a Ghostty window on a locked Mac

- Ordinary Ghostty creation is refused while the Mac is locked, before any
  window or ledger change. The requester instead opens a one-shot Locked Use
  operation bound to the target, the requester, the operation ID and the
  digest of the complete creation request. The target requires Terminal
  control, `locked.control` and its local policy, creates only that Ghostty
  window after a confirmed unlock under cover, drains in-flight work and
  confirms relock before it returns the session ID. The operation carries no
  Presence signature (see [ADR 0004](0004-locked-use.md)). (was 0044)
- That operation authorizes no other session, provider queue, renewal or
  device access, and it cannot name a provider queue. Opening the new
  session uses a separate terminal lease. Cancelling, backgrounding or
  leaving withdraws it; ambiguous creation is not retried. Terminal creation
  does not run in the desktop task queue. iTerm2 creation works without
  unlocking. (was 0044)

### 4. Ordered input

- `muster-app-core` keeps one ordered input queue per attached remote view.
  Keyboard, text and paste share it. One input RPC is in flight at a time;
  bytes typed meanwhile are batched. Only an Applied or Duplicate
  acknowledgement releases the next batch. (was 0043)
- Failed, unknown or rejected input, or more than 64 KiB pending, stops the
  queue and discards the rest; the user reopens the view. Nothing is replayed.
  Device, session and operation identity fence late acknowledgements.
  Leaving the view or going to the background discards queued input;
  returning to the foreground reattaches. Server authorization and leases are
  checked again on reattach. (was 0043)
- The VT grid reports the current application cursor (DECCKM) and bracketed
  paste (DECSET 2004) modes on every frame, including snapshots and deltas
  with no changed rows. They affect how Shared Rust encodes a user's input.
  A mode report cannot generate input, authorize a write or supply bytes.
  Drop frames from a cancelled subscription even when the same session is
  reopened. The SSH grid is local. Old hosts and adapters without mode
  information retain normal cursor keys, plain paste and local selection.
- Report VT mouse tracking and coordinate encoding with the same frames.
  A program can request mouse input only inside its terminal grid. GPUI
  sends typed button and wheel events with display cells. AppCore checks
  the current attachment, mode, bounds and gesture before encoding reports
  onto the same ordered queue as keys. Rotate the revision on resize, mode
  change, local override or loss of input eligibility. Ordinary screen
  updates retain it so an application can repaint during a drag.
- Use SS3 for unmodified application cursor keys, Home and End. Keep
  modifiers explicit. Strip unsafe control characters before adding
  paste delimiters. Count delimiters toward the remote input limit and
  never split a paste to fit the queue.
- The focused GPUI grid registers a native text handler. Keep its editable
  text limited to the pending composition. Neither the terminal buffer nor
  previously sent keys are available for replacement. Discard the marked
  text and invalidate the handler on blur, backgrounding, attachment change
  or review. Anchor composition and candidate geometry to the projected
  cursor cell even when the cursor is hidden.
- Send committed text through the local `TerminalCommit` intent, using the
  live attachment revision already projected for history and paste. AppCore
  checks that the attachment still accepts input. Plain text joins the
  ordered queue without paste delimiters. Tabs and line breaks require the
  same review as clipboard input. A control-only edit cannot synthesize a
  terminal key. Keep the existing direct text intent for older viewers.
- GPUI sends a clipboard snapshot for AppCore to prepare on the visible
  attachment. A tab can trigger completion and a line break can run a
  command. For either, display a plain-text review before writing. Keep
  the normalized text only in memory. The user may cancel, paste as shown
  or remove trailing returns. Bind the decision to one review revision.
  If bracketed mode changes, rotate the revision before accepting a decision.
  Hide the grid and suppress typing, history and resizing during review.
  Backgrounding, detaching or losing the ability to send discards review.
  Existing direct paste intents retain their interaction model.

### 5. Frames and appearance

- PTY frame publication is coalesced over 8 ms while bytes are still parsed
  and terminal queries answered. Snapshots do not consume pending deltas; a
  lagged subscriber resumes from a fresh snapshot. Cursor-only changes and
  monotonic end revisions are reported. A terminal reset clears the modes
  while preserving the subscription revision. PTY writes are serialized.
  (was 0033)
- Full frames carry an optional `TerminalTheme` (colors, ANSI 0–15, font,
  cursor shape and blink, bold-is-bright) and `cursor_hidden`. The theme is
  display only. iTerm2 reads its session profile and styled screen contents;
  Ghostty reads its configuration files and named theme; the VT grid
  publishes cursor visibility. (was 0376)
- Line text, style runs and the cursor count characters. `cell_widths`
  gives each character 0, 1 or 2 cells, computed in Rust from the
  `unicode-width` tables, with the program's `wcwidth` winning where they
  differ. `cols` counts cells. Renderers place rows from these widths and keep
  no tables of their own. (was 0376)
- The VT grid keeps a wide character in two cells, never split across rows,
  and blanks the whole character when either half is overwritten or erased.
  Up to two combining marks stay on their character. (was 0376)
- When a viewport shrinks, the grid first consumes default blank rows below
  the cursor, then moves rows off the top in order with their original cells.
  Alternate-screen content never enters normal scrollback, and the cursor
  stays valid. (was 0484)
- The GPUI live grid copies only selected visible text, using the same width
  projection as the renderer. Clear selection when the grid changes. Keep
  Ctrl+C available as terminal input. Blink a visible cursor only while the
  window is active and the source requests it.
- Preserve Shift+drag and a per-attachment local selection override even
  when a program requests mouse input. Only a focused grid in the active
  window can send hover motion. Keep unknown and unsupported modes local.
- Review scrollback through the current attachment. AppCore binds each read
  to a foreground viewer and a short-lived revision. It chooses the device
  and session from the attachment and uses the existing authorized history
  RPC or the in-app SSH grid. The revision only rejects stale actions and
  replies. It grants no access. A hidden, busy, ended or replaced attachment
  releases its reader and cancels any pending request.
- Keep a bounded, transient plain-text snapshot in AppCore. Searching and
  paging project only the current page. This bounds view updates and keeps
  search terms local. The live grid still accepts frames. Suppress user input
  and resizing until review closes so navigation cannot type into the PTY.
  Copy selected text or a page only on request.

### 6. Managed conversation shells and runs

- A conversation's managed shell is a tmux session on a dedicated socket. A
  generation-specific handle is stored as a tmux session option. Reattach
  resolves that exact handle; a missing handle fails rather than creating or
  switching shells. Only an explicit restart replaces it. Closing a view
  detaches; only End or Restart kills the shell. (was 0033)
- Desktop attach commands are generated in Rust, shell-quoted, check the
  handle inside tmux, and use `ignore-size`, so viewing from a desktop does
  not change the managed viewport. The Muster viewport sets the size. The
  same commands remain available to copy. (was 0033, 0035)
- A complete, explicit shell fence in a conversation can run on the
  conversation's host. Shared Rust identifies the fence and gives the client
  an opaque handle. Confirmation shows the command, device and directory;
  client and daemon reject stale input. Each run owns a separate tmux window
  and never types into a busy pane. (was 0003)
- Runs are durable, bounded records (`terminal.runs.v1`, 32 KiB of output)
  with exit status, the initiating device's consent and a stable return
  operation ID. The result returns to the originating conversation only
  when its provider is idle, never to wherever the UI has navigated. An
  unknown delivery is not replayed, and another device cannot inherit the
  consent. Read-only and chat-mode sessions refuse runs. Windows lists run
  history but does not start runs. (was 0003)
- The GPUI preview separates running from consent to return output. Only
  the reviewed original command handle can be submitted once per preview.
  The result history follows AppCore's return capability.

### 7. Standalone shells and service accounts

- Standalone shells on macOS and Linux use their own tmux socket
  (`shell.sock` in the daemon's directory) and qualified identities, apart
  from conversation shells. A daemon whose effective user is root offers no
  standalone tmux. A Linux service daemon runs tmux as its own account and
  gives shells a clean environment (fixed `PATH`, `LANG`, and the account's
  `HOME`, `USER`, `LOGNAME` and `SHELL`), never daemon or systemd variables.
  (was 0473, as amended by 0474)

### 8. Windows hosts

- On Windows, tmux runs from an MSYS2 installation under a ConPTY host,
  with long socket paths shortened through `cygpath`. A command that creates
  a shell in the validated working directory may take up to 15 seconds,
  since tmux may restart its server; it is issued once. (was 0033, 0257)
- The Windows Terminal adapter lists console roots of the current user's
  packaged Windows Terminal in the same logon session. Every observation and
  write is bound to a verified process lifetime and console. Console
  attachment is isolated in a private worker and uses console buffers and
  input records without moving focus. A new window starts a fixed shell and
  proves its exact identity through a one-use local connection. (was 0472)
- Registered WSL distributions are creation choices (`wsl/<id>`) on the PTY
  adapter. The host resolves the registration again and launches the system
  WSL executable with separate arguments. Open WSL tabs appear through the
  Windows Terminal adapter. (was 0472)
- Grants are checked again before publishing watched lists or frames and
  while idle, so withdrawing access ends an existing stream. (was 0472)

### 9. Linux dashboard

- On Linux, the Rust CLI has a read-only terminal dashboard: `muster tui`,
  or a bare `muster` with a terminal on input and output. It reads typed
  device and network responses from the local system socket, unless the
  operator names a socket or state directory, and never elevates. Run it as
  the service account (see [ADR 0003](0003-identity-and-access.md)). It
  shows a scrollable member list and a device view, redraws on resize,
  clears stale data on disconnect, and bounds and sanitizes everything it
  draws. Pairing, policy and signing stay in the daemon. (was 0470, as
  amended by 0474)

### 10. Browser terminal identity probe

- One argument-free local browser operation (`jumperWhoami`) checks the
  identity of one operator-configured terminal host reached through Chrome.
  The Rust native host reads the site and host from the local
  `browser/jumper.json`, opens an independent terminal, sends the fixed
  connect, whoami and exit actions and checks receipts in order. Chrome owns
  all requests and the terminal transport; only bounded evidence crosses
  Native Messaging. Fresh output after the command is required, the first-hop
  prompt must return after exit, the adapter is released on every outcome,
  and input is never replayed. (was 0193)

### 11. Local development

- `scripts/dev-terminal.sh` builds a separate, ad-hoc signed bundle with its
  own bundle ID. Each launch uses a fresh private data and socket directory
  and a software identity. It never installs over Muster, starts a
  production launch agent or publishes an update. Native permissions and the
  iTerm2 API setup stay explicit user steps. (was 0035, 0036)

## Alternatives

- Converting ordinary native sessions to tmux, or merging native windows by
  title or directory, would take over the user's terminals and guess
  identities. (was 0033, 0035)
- Typing an attach command into an existing shell could run it in the wrong
  program. (was 0033, 0035)
- Unbounded input, or replaying after an unknown outcome, can run a partial
  or duplicate command. (was 0043)
- Letting a general Locked Use lease or the agent queue create Ghostty
  windows would authorize more than one window. (was 0044)
- Per-platform width tables drift from each other and from the program's
  layout. (was 0376)
- Reaching consoles by moving focus or sending keystrokes to Windows
  Terminal would disturb the user and lose identity. (was 0472)
- A longer general tmux timeout would hide hung commands everywhere.
  (was 0257)
- A root service that runs shells for any user, or a CLI that elevates
  itself, gives remote users root. (was 0473, 0474, 0470)

## Consequences

- One host's failure is visible but does not hide sessions from another.
  Unqualified legacy IDs keep working only for the primary adapter.
  (was 0035)
- Ghostty output stays Accessibility text with its refresh, cursor and style
  limits; it is not a VT stream and cannot be resized. (was 0035, 0036)
- A dispatched input may already have reached the host and cannot be
  undone; after a failure the user reopens the view. (was 0043)
- Full tmux pane topology, automatic deduplication of native windows and
  exclusive multi-client resize or input ownership are not built. Desktop
  attachment uses `ignore-size` as an interim viewport policy. (was 0033)
- Apple and Windows draw the source theme and honor cursor visibility.
  Android and HarmonyOS place rows by `cell_widths` but do not yet apply
  `TerminalTheme` or `cursor_hidden`. (was 0376, 0472)
- A Linux server offers standalone shells only to the service account; a
  root daemon offers none. (was 0473, 0474)
- The Chat, Activity and Terminal destinations recorded with terminal runs
  gave way to the session tabs of [ADR 0010](0010-conversation-view.md) §7.
  (was 0003, 0103)
- The Windows Chats navigation entry was hidden when the terminal workspace
  landed; its current state belongs to [ADR 0019](0019-windows-app.md).
  (was 0472)

## Verification

- `scripts/test-terminal-simulation.sh` runs the matrix in
  [TERMINAL_DEV.md](../TERMINAL_DEV.md): iTerm2 protocol, simulation and
  creation tests; `ghostty::tests`; `musterd/tests/native_terminals.rs`;
  `muster-app-core::update::tests`; the opt-in `tmux::tests::real_*` tests;
  `pty::tests`, `grid::tests` and `muster-terminal/tests/ssh.rs`.
- Input order: `remote_terminal_bursts_wait_for_ack_and_preserve_input_order`,
  `terminal_input_failure_overflow_and_background_discard_queued_return`.
- Locked creation: `locked_creation_is_one_shot_and_drains_before_releasing_cover`,
  `desktop_creation_is_refused_before_any_unlock_unless_it_can_run`
  (`musterd/src/locked_use/tests.rs`).
- Appearance: `muster-terminal/src/theme.rs` tests
  (`reads_an_iterm2_profile`, `reads_a_ghostty_configuration_over_its_theme`);
  `swift test --filter TerminalSelectionTests`; Android
  `TerminalRowLayoutTest`; HarmonyOS
  `src/native/harmonyos/muster/tests/terminal-row-layout.test.cjs`.
- Resize history: `shrink_scrolls_only_the_overflow_and_keeps_original_cells`,
  `shrink_does_not_add_alternate_screen_rows_to_shell_history`
  (`muster-terminal/src/grid.rs`).
- Directory and access: `paired_standalone_tmux_uses_terminal_grants_and_one_creation_per_operation`,
  `paired_windows_terminal_existing_tab` (`musterd/tests/access.rs`).
- Windows: `musterd/tests/windows_terminal.rs`,
  `musterd/tests/windows_managed_terminal.rs`,
  `muster-terminal/src/tmux_windows_tests.rs`.
- Linux dashboard: `muster-cli/src/tui.rs` tests
  (`escapes_controls_and_respects_cell_width`,
  `selection_tracks_identity_after_refresh_and_clears_on_disconnect`).
- Browser probe: `local_identity_probe_sequences_receipts_and_releases_its_tab`
  (`muster-browser/tests/bridge.rs`) and the Jumper cases in
  `src/browser/agenthalo-extension/adapter.test.cjs`.
- Open acceptance: native GUI opening and focus, macOS grants, real iTerm2
  and Ghostty rendering, physical iOS input and end-to-end latency; a Ghostty
  window created on a physically locked Mac; installed Windows Terminal and
  WSL use; the Linux dashboard against an installed service.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0003](archive/0003-confirmed-conversation-workbench.md) | Confirm terminal commands and return results to their originating conversation | In force: §6. Its three destinations gave way to the session tabs of [ADR 0010](0010-conversation-view.md) §7 |
| [0033](archive/0033-managed-terminal-compatibility.md) | Recover managed terminals and attach existing desktop clients | In force: §5, §6, §8. Copy-only attach entry replaced by 0035 |
| [0035](archive/0035-native-terminal-dev.md) | Select native terminal hosts and isolate local development | In force: §1, §2, §11 |
| [0036](archive/0036-terminal-simulation-coverage.md) | Preserve native terminal events and bound cancelled requests | In force: §2, §11 |
| [0043](archive/0043-ordered-terminal-input.md) | Preserve terminal input order across RPCs | In force: §4 |
| [0044](archive/0044-ghostty-creation-under-locked-use.md) | Create Ghostty windows after an authorized unlock | In force: §3 |
| [0193](archive/0193-jumper-browser-identity-probe.md) | Verify the identity of one terminal host through Chrome | In force: §10 |
| [0257](archive/0257-windows-tmux-server-start-deadline.md) | Allow MSYS2 tmux to restart its server on Windows | In force: §8 |
| [0376](archive/0376-terminal-source-appearance.md) | Draw terminals with their source application's appearance | In force: §5 |
| [0470](archive/0470-linux-tui.md) | Linux server terminal dashboard | In force: §9. Running it with `sudo` replaced by 0474 |
| [0472](archive/0472-windows-terminal-workspace.md) | Share Windows Terminal consoles and WSL in the terminal workspace | In force: §1, §8 |
| [0473](archive/0473-terminal-session-menu.md) | New terminal sessions across devices | In force: §1, §7. Explicit account for a root service replaced by 0474 |
| [0484](archive/0484-terminal-resize-history.md) | Preserve terminal history when shrinking a viewport | In force: §5 |

## Amendments

- 2026-12-31. Support composition in the GPUI terminal (§4). Sending
  printable key-down events directly could deliver phonetic input before
  the user selected a candidate. Verify UTF-16 ranges, cancellation, focus
  changes, stale commits, review and actual PTY bytes in bracketed mode.

- 2026-12-31. Support VT mouse requests in the GPUI grid (§4–5) so a
  terminal editor can position its cursor without losing local selection.
  Verify mode changes, stale gestures, encoding limits, local overrides
  and the byte stream in a private musterd PTY.

- 2026-12-31. Carry cursor and paste modes from VT sources into AppCore
  (§4–5). A fixed key encoding broke application navigation and a normal
  paste could submit several commands. Add a revision-bound GPUI review
  and verify reset, mode-only deltas, stale decisions, limits and the
  input bytes on a private musterd PTY.

- 2026-12-31. Add read-only history to the GPUI viewer (§5). Keep inspection
  separate from the input path, including while output is arriving. Test
  stale responses, snapshot limits, search, SSH and a private desktop socket
  with a disposable PTY. Installed adapter coverage is still pending.

- 2026-12-30. Bring selection, cursor blinking and managed run controls to
  the GPUI experiment (§5 and §6). Separate copying from terminal signals
  and make returning output an explicit choice. Checked projected widths,
  clipboard and key behavior, command review and delivery affordances in
  synthetic tests. No live command execution or delivery was performed.
