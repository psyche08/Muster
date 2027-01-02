# Terminals

Decisions: [ADR 0015](adr/0015-terminals.md).

Muster lets a paired device see and type into terminals on another device.
This document describes how that works today and how to develop and accept
it in isolation. Adapter internals are in
[the service layer, §3.6.3](architecture/services.md). Who may use a terminal
is decided by the grants in [Identity and Trust](architecture/identity-and-trust.md).

## How terminals work

Terminal behavior lives in Shared Rust: `muster-terminal` (adapters, tmux,
PTY, VT grid, themes, runs), `musterd` (routing, creation, access checks) and
`muster-app-core` (directory, input queue, frame projection). Apps draw the
projected frames and forward intents.

### Experimental GPUI viewer

In the [desktop experiment](CONVERSATION_WORKBENCH.md#experimental-gpui-desktop-client),
open Terminals and choose a device and session or a new shell source.
Click the grid to type, including with an input method. The underlined
composition stays at the cursor until you select a candidate or cancel.
Only the committed text goes to the terminal. Moving focus away discards
unfinished input. You can also compose in the editor below the grid
and choose **Type**. Enter in that editor types the text. Use the separate Enter
button to send a return. Use **Paste**, Command+V or Ctrl+Shift+V on the grid.
AppCore filters controls and treats CRLF as one Return. Single-line text
without a tab goes straight to the terminal. Otherwise check the destination,
the text and the number of Returns and tabs. **Cancel** discards the paste.
**Omit trailing returns** keeps internal line breaks, which can still execute
commands. **Paste as shown** includes every displayed Return. Changing the
clipboard during review cannot change the pending input. If the program
switches paste mode, check the new warning before confirming again.

The toolbar indicates when a VT source reports application cursor keys
or bracketed paste. The matching musterd is needed for remote mode
reporting. Older daemons and sources without a VT grid keep normal keys
and plain paste. A program can still act on bracketed input.
Typing a candidate does not add paste delimiters. A text service that
commits tabs or line breaks goes through paste review. The handler reports
only the active composition to the operating system and uses UTF-16
offsets for it. It cannot replace text previously sent to the terminal.
Fit window requests a resize only on demand for a resizable source.
Changing the attached terminal resets the editor, focus and confirmation.

When a program requests mouse input, click or drag in the grid and use the
wheel as the program allows. Hold Shift while dragging to select text for
copying. Choose **Select text** to keep mouse actions local for this
attachment. **Send mouse** restores program control. Older hosts that
omit mouse modes always use local selection.

In conversations that offer a managed shell, return to the conversation
to leave the shell running. Restart and End require confirmation.
The canvas uses the projected cell widths, theme, cursor and the shared
`muster-terminal` style decoder. The isolated window fixture exercises
mixed-width text and color. Drag across visible cells to select or double-click
a row. Use Copy, Command+C or Ctrl+Shift+C. Ctrl+C stays a terminal key.
A changed screen or resize clears the selection. The cursor follows the
projected blink setting while the window is active.

After the first full frame, choose **History** in a live terminal or an
attached conversation shell. The grid keeps receiving output while the
reader is open. Enter searches the snapshot, ignoring case. Page through
matches by their original line numbers. **Clear** restores the newest page.
**Refresh** reads again with the current filter. Select text to copy a
fragment, or use **Copy page** for the visible page without line numbers.
**Back to live** restores the latest grid and the unsent draft.

AppCore requests the latest 2,001 rows through the existing
`TerminalHistory` RPC or reads the in-app SSH grid. It keeps at most 2,000
rows and 1 MiB of text. Each page holds at most 64 rows and 32 KiB. An
oversized line is shortened at a UTF-8 boundary. Control characters except
tabs are removed. The reader indicates truncation detected locally. A
source can provide less history. The snapshot is discarded on close,
backgrounding or leaving the attachment. A failed read offers an explicit
refresh. The desktop test `musterd_pty_scrollback_through_desktop_socket`
uses a private socket, a software identity and a PTY running only
`/bin/cat`. The daemon handles the terminal RPCs. A fixture answers other
startup calls so this test never needs a user's credentials or shell.

For a focused window check, run the ignored GPUI `isolated_window` test
with `MUSTER_GPUI_TEST_APP` pointing to the viewer and
`MUSTER_GPUI_TEST_IME=1`. In the synthetic Workshop terminal, focus the
grid, type `Rust`, compose and commit `输入`, insert `🙂`, then press Up
and close the window. The fixture checks the exact ordered UTF-8 bytes
and cursor sequence without logging the input. It has no shell or echo.
The real PTY test above covers echoed text separately.

Choose **Review command** on a shell block offered by AppCore. Check the
device, directory and full command. **Run only** leaves delivery manual.
**Run and return result** requests delivery to this conversation when
the provider is ready. Open **Runs** for the host's records, exit status
and output. Return a result manually only when AppCore offers it. An unknown
delivery offers no retry. Exercise actual system input methods and installed
terminal adapters separately from the synthetic window and PTY checks.

### Sources

| Source | Platforms | Session IDs | Notes |
|---|---|---|---|
| iTerm2 | macOS, when installed | `iterm2:` | Python API connection; styled screen contents and profile |
| Ghostty | macOS, when installed | `ghostty:` | Accessibility text; cannot be resized; output needs an unlocked console or a terminal lease ([LOCKED_USE.md](LOCKED_USE.md)) |
| tmux | macOS, Linux | `tmux:` | Standalone shells on their own socket (`shell.sock`); not offered when the daemon runs as root. Conversation shells use tmux on every desktop, from MSYS2 on Windows |
| PTY | Linux, Windows | `pty:` | VT grid; Windows also offers registered WSL distributions (`wsl/<id>`) |
| Windows Terminal | Windows | `windows-terminal:` | Consoles of the current user's packaged Windows Terminal in the same logon session, read through console buffers without moving focus |

`musterd --terminal auto` (the default) registers every source that applies.
The daemon merges their inventories; a failed source shows an error without
hiding the others. An unqualified legacy ID addresses only the primary source.

### Creating sessions

The app's New menu lists choices projected in Shared Rust from each device's
last inventory: new windows, tabs (`iterm2/tab` in iTerm2's current window,
`ghostty/tab` in Ghostty's front window), standalone tmux shells and WSL
distributions. An unavailable tab fails; it is never replaced by a new window
or a simulated keystroke. Every creation has an operation ID in the daemon's
ledger, so a replay never opens a second window. A terminal-off setting
disables creation.

On a locked Mac, Ghostty creation is refused unless the requester opens a
one-shot Locked Use operation for exactly that request. iTerm2 creation needs
no unlock. iTerm2 is addressed by its bundle identifier
(`com.googlecode.iterm2`); creation takes the authenticated connection
first and submits through it, and an ambiguous failure after submission
stays in the operation ledger.

### Input

Use `muster term-input SESSION --stdin < input.txt` for literal UTF-8
up to 64 KiB. This preserves every newline, including a final Return
that may execute a command. The RPC carries bytes. iTerm2 receives a
Protobuf SendText request and Ghostty receives a single encoded action.

Each open view has one ordered queue in `muster-app-core`: one input RPC in
flight, later keystrokes batched, and the next batch sent only after an
Applied or Duplicate acknowledgement. A failure, an unknown outcome or more
than 64 KiB pending stops the queue and drops the rest; reopen the view to
continue. Nothing is replayed. Going to the background discards queued input.

The optional `TerminalFrame.input_modes` accompanies both full frames and
deltas. A change to DECCKM, DECSET 2004 or mouse mode can produce a delta without any
row changes. AppCore uses the current modes from this attachment or the
local SSH grid. Unmodified application arrows and Home/End use SS3.
Modified keys keep the CSI modifier. A bracketed paste includes the opening
and closing delimiters in the remote 64 KiB limit. A single paste too large
for the limit is rejected before touching the queue.

VT mouse tracking supports press only (9), buttons (1000), drag (1002)
and motion (1003). Classic coordinates reach cell 223 and UTF-8 (1005)
reaches 2015 on each axis. SGR (1006) and urxvt (1015) use decimal
coordinates. Highlight tracking (1001) and pixel coordinates (1016)
stay local. GPUI converts trackpad pixels to rows, carries fractional
ticks and limits a wheel event to eight ticks. AppCore drops duplicate
motion in the same cell and dismisses a gesture on resize, review,
backgrounding, mode change or detach.

### Frames and appearance

PTY output is coalesced over 8 ms. Full frames carry the source's theme
(`TerminalTheme`) and cursor visibility. Line text, style runs and the cursor
count characters; `cell_widths` says how many cells each character takes,
computed in Rust. Apple and Windows draw the theme; Android and HarmonyOS lay
out rows by cell widths but do not yet apply the theme or cursor visibility.
When a view shrinks, the VT grid first drops blank rows below the cursor, so
history is kept.

### Conversation shells and runs

A conversation's managed shell is a tmux session on a dedicated socket,
identified by a generation handle. Reattach finds that exact handle or fails.
Closing a view detaches; only End or Restart ends the shell. A native window
can show it by running the generated, handle-checked attach command as its
initial command, with `ignore-size`.

A shell block in a conversation can run after confirmation that shows the
command, device and directory. Each run gets its own tmux window and a
bounded record (`terminal.runs.v1`, 32 KiB of output). The result returns to
the originating conversation only when its provider is idle, and is not
replayed. Windows lists run history but does not start runs.

### Windows and Linux hosts

- Windows tmux comes from MSYS2 (`MUSTER_MSYS2_ROOT`), hosted in ConPTY. A
  command that creates a shell may take up to 15 seconds, since tmux may
  restart its server.
- A new Windows Terminal window starts a fixed shell and proves its identity
  over a one-use local connection.
- A Linux server offers standalone shells as its service account, with a clean
  environment. `muster tui` (or a bare `muster` in a terminal) opens a
  read-only dashboard of the device and its members over the local socket.

### Browser identity probe

`muster browser '{"op":"jumperWhoami"}'` checks who you are on one
operator-configured terminal host reached through Chrome. The site and host
come from a local `browser/jumper.json`; the extension sends only fixed
connect, whoami and exit actions and returns bounded evidence. See
[the extension README](../src/browser/agenthalo-extension/README.md).

## Isolated development

Run `scripts/dev-terminal.sh` from a session worktree. `--build-only` builds
without launching. The output is `build/dev/MusterDev.app`, with a distinct
bundle ID. It uses ad-hoc signing; no certificate, notarization, installation,
launch-agent registration or release publication is performed.

Every app launch creates a private `/tmp/muster-dev-<UUID>` directory, printed
in the window. Its software identity, database, socket and logs stay there.
The app starts its bundled daemon with loopback bind, no virtual interface,
no agent/cloud discovery and no relay configuration. Quitting stops only that
child daemon. Shared Rust checks daemon readiness through the existing ABI.
Logs and state remain for diagnosis. The installed Muster app remains separate.

## Native host acceptance

1. Start iTerm2 and/or Ghostty. Automatic mode registers both installed apps.
2. For iTerm2, enable Python API under Settings → General → Magic. Use the local
   setup action to authorize Automation and the iTerm2 API connection.
3. For Ghostty, authorize this dev app's Automation and Accessibility access.
   Output reading still requires the unlocked console or an authorized Locked
   Use lease. Development does not install or replace the system helper/plugin.
4. Select this device in Terminals. Each existing native session has its own
   source-qualified identity. A failed source appears as an error without
   hiding sessions from the other source.
5. Choose New window → Open in iTerm2/Ghostty. Confirm a real new native window
   appears and its input/output corresponds to the selected Muster view. Use
   newly created test windows for input tests, never another live program.
6. In a normal conversation workspace, Connect starts/resumes its managed tmux
   shell. The terminal menu's Open in action opens a native view of that same
   shell. Disconnect preserves it; End/Restart are explicit shell lifecycle
   actions. The minimal isolated dev app disables agent discovery, so this
   conversation path is covered by shared-core/tmux fixtures separately.

The native view uses the existing managed viewport policy (`ignore-size`).
Ordinary native sessions keep their native adapters and are not converted to
tmux. Ghostty output remains accessibility text with its refresh/cursor/style
limitations; it is not a full VT stream. Multipane mapping, desktop ownership
and physical-device latency are separate acceptance work.

## Automated checks

Run `scripts/test-terminal-simulation.sh` from the repository root for the full
acceptance set below. It requires an existing tmux installation and uses only
synthetic hosts, private sockets, temporary directories and PTYs. It also runs
strict Clippy, formatting, architecture-layer and public-content checks.
Before landing a development branch, also run `scripts/check-adr.sh origin/main`:
it passes when the branch amends a decision record, or when every commit carries
an `ADR: none — <reason>` trailer ([ADR 0001](adr/0001-repository-process.md)).
The dev bundle is built separately with `scripts/dev-terminal.sh --build-only`.

| Capability / failure boundary | Executable coverage |
| --- | --- |
| iTerm2 existing inventory, exact opaque IDs, ordinary/new managed window request | `iterm2::native_protocol_tests`, `creation_tests` |
| Input connection reuse with no inventory preflight; reconnect without replay | `existing_sessions_and_new_windows_share_connection_without_input_rescans`, `a_new_operation_reconnects_after_socket_loss_without_replaying_input` |
| Output burst coalescing, cursor-only update, changed rows, shrinking screen, unchanged output | `screen_bursts_cursor_only_changes_and_shrinking_screens_are_delivered` |
| Termination within a burst; unrelated sessions; notification overflow resync | `termination_during_coalescing_is_not_swallowed_or_refetched`, `lost_screen_notifications_resync_even_when_only_unrelated_events_remain` |
| Inventory subscription, changes, overflow and cancellation during a fetch | `inventory_notifications_and_lag_refresh_and_cancel_during_fetch` |
| Backpressure, timeouts, late/out-of-order replies, cancellation cleanup, disconnect versus receipt | `iterm2::simulation_tests` request lifecycle cases |
| Exact input/resize/history target, broadcast suppression, protocol failure and close refusal | `input_resize_and_history_use_exact_target_and_surface_protocol_failures`, `native_close_refusal_missing_and_malformed_receipts_never_report_success` |
| Ghostty text escaping, snapshot/delta/end, scrollback trimming | `ghostty::tests` |
| Both sources, partial inventory errors, opaque IDs, legacy primary IDs, bounded slow inventory | `musterd/tests/native_terminals.rs` |
| Native create concurrency/replay, conflicting operation bodies, missing receipt and stale managed handle | `ambiguous_creation_and_conflicting_replay_never_open_a_second_window`, `native_managed_window_uses_exact_handle_and_replay_opens_only_once` |
| Input deduplication, invalid IDs, unsupported resize, attach cancellation without closing window | `input_replay_id_conflicts_and_invalid_routes_have_no_extra_side_effects`, `native_attach_qualifies_frames_and_cancellation_does_not_close_the_window` |
| Simulated OS denial/recovery, remote permission rejection, secondary Ghostty console lease routing | `simulated_permission_denials_are_visible_and_never_synthesize_success`, `musterd/tests/access.rs`, `secondary_ghostty_ids_still_require_the_console_lease` |
| UI frame projection, cursor deltas, shrinking rows, ended state, wrong-device/session rejection, advertised-host creation guards | `muster-app-core::update::tests` native frame/creation cases |
| Managed shell reconnect/service recreation, detach, restart/end, stale generation, cwd and code runs | Three opt-in `tmux::tests::real_*` tests and the native managed-window RPC test |
| PTY output scheduling, lag recovery, resize, VT alternate screen, styles, terminal query replies | `pty::tests`, `grid::tests`; SSH transport fixture in `muster-terminal/tests/ssh.rs` |
| Input modes, cancelled subscriptions, single-use paste review, bracketed paste and normal arrows after reset | `grid::tests::vt_input_modes_publish_without_rows_and_survive_subscription_resync`, `muster-app-core::update::terminal_paste::tests`, GPUI `musterd_pty_scrollback_through_desktop_socket` |
| Native composition, UTF-16 selection, cancellation, stale callbacks, review and UTF-8 on a PTY | GPUI `terminal_ime_*`, `musterd_pty_scrollback_through_desktop_socket`, AppCore `native_commits_are_typed_once_on_the_same_attachment_and_review_returns` |
| Mouse tracking, encodings, stale gestures, Shift selection, local override and wheel | `muster-terminal::mouse::tests`, `muster-app-core::update::terminal_mouse::tests`, GPUI `terminal_mouse_keeps_shift_and_override_local` and `musterd_pty_scrollback_through_desktop_socket` |

This matrix covers the implemented simulated behavior, not every possible OS
behavior. Native GUI opening/focus, macOS grants, actual iTerm2/Ghostty rendering,
physical iOS input and end-to-end latency remain manual acceptance. Ghostty's
existing accessibility limits, native pane mapping and desktop viewport ownership
remain as described above. No simulated pass authorizes a production release.

From `src/muster`:

```
cargo test -p muster-terminal -p musterd -p muster-app-core
cargo test -p muster-terminal tmux::tests -- --ignored
cargo test -p musterd native_managed_window_uses_exact_handle_and_replay_opens_only_once -- --ignored
cargo clippy -p muster-terminal -p musterd -p muster-app-core --tests -- -D warnings
```

The native fixtures simulate existing windows, initial-command creation, IDs,
connection loss and RPC replay. Real tmux tests use dedicated temporary sockets.
For ordinary and native attaches the test reads the VT grid. A tmux
`-CC` client carries control notifications inside a device control string,
so the test checks the shared marker in its PTY's `%output` stream instead.
Working directory checks run `pwd` regardless of the shell's prompt.
These do not establish successful native GUI permission grants or iOS acceptance.
Do not publish an update until the remaining device acceptance is complete.
