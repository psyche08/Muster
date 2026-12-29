# Desktop session writers

Decisions: [ADR 0005](adr/0005-desktop-writers.md).

How a prompt from a paired viewer reaches a Codex (ChatGPT app) or Claude
desktop session, how the host learns that it arrived, and how an uncertain
send is kept from arriving twice. A session listing alone confers no write
access. Provider observations below are specific to the tested desktop
builds.

## Code map

| Part | Path |
|---|---|
| Route decisions | `src/muster/crates/muster-agent/src/route.rs` (`send_takes_accessibility_first`, `accessibility_send_falls_back`, `closed_app_route`, `creation_needs_running_app`, `SEND_ONLY`, `SEND_AND_QUESTIONS`) |
| Route selection and fallback | `src/muster/crates/musterd/src/handler.rs` (`native_operation`, `send_without_accessibility`, `claude_ax_fallback`) |
| Codex app-server writer | `muster-agent/src/codex_writer.rs` (`desktop_writer`, `DesktopWriter::send`) |
| Codex approvals over IPC | `muster-agent/src/codex_approvals.rs` |
| Muster's own app-server child | `muster-agent/src/codex_resume.rs`; `musterd/src/agent_bridge.rs` (`closed_app_thread`) |
| Claude history and worker inspection | `muster-agent/src/claude_peer.rs`, `claude_peer/registry.rs` |
| AX send (macOS) | `muster-agent/src/native_send.rs`, `native_code_send.rs`; [AGENT_CONTROL_DESIGN.md](AGENT_CONTROL_DESIGN.md) |
| UI Automation send (Windows) | `muster-agent/src/native_code_send.rs` (the steps, for both apps); `muster-platform/src/windows/code.rs` and `link_clipboard.rs` (Codex), `claude_code.rs` (Claude) |
| Question cards (Windows) | `muster-agent/src/native_code_answer.rs`; `muster-platform/src/windows/code.rs` (`Cards for Surface`) |
| Receipts and the unconfirmed latch | `muster-agent/src/receipt.rs`, `unconfirmed.rs`, `control_guard.rs` |
| Ledger RPCs | `handler.rs` (`AgentSendStatus`, `AgentConfirmDelivered`); `muster-store` ledger |
| Viewer state | `muster-app-core/src/update/send_recovery.rs`, `admitted.rs` |

## Route order

Use `muster send SESSION --stdin < prompt.txt` for literal UTF-8 up to
64 KiB. The CLI passes the text unchanged to AgentSend over Protobuf RPC.
The provider may serialize it differently in its own transcript.

Every route runs inside the provider's FIFO queue and one operation ledger
entry, under the desktop write guard. Locked Use applies to every route on a
locked Mac ([LOCKED_USE.md](LOCKED_USE.md)).

| Session | First route | Then |
|---|---|---|
| Claude Desktop on a Mac | Accessibility (AX) | Scoped AX Agent recovery for the same controls, then stop if unresolved |
| Codex on a Mac, app running, Accessibility granted | Accessibility (AX) | Only if AX could not reach the conversation and typed nothing: the Codex app-server writer |
| Codex on a Mac, app closed or no Accessibility | Codex app-server writer (looked up only while Accessibility is granted) | Muster's own app-server child for a closed Codex app's thread, then AX |
| Codex on Windows | Codex app-server writer | UI Automation |
| Claude Desktop on Windows | UI Automation | Nothing else |
| App plugin (DeepSeek Harness) | The plugin | Nothing else ([DEEPSEEK_HARNESS.md](DEEPSEEK_HARNESS.md)) |
| A CLI in an Orca terminal | Orca's runtime | AX once, only when the runtime did not answer before anything was dispatched ([ORCA_ADAPTER.md](ORCA_ADAPTER.md)) |

Rules that hold across the table:

- **Codex IPC only before typing.** On a running app, AX
  preparation that fails with Unavailable, NotFound, Busy, Timeout or
  Conflict, while `control_guard` reports the delivery not started and the
  console authorization still holds, hands the prompt to the app's own
  channel. The result then says "Accessibility could not reach the
  conversation. Muster used IPC." A failed AX submission, an unconfirmed
  earlier write or an unknown outcome is never resent by another route.
- **Never open the Codex app.** No send route starts ChatGPT.app, and
  native creation refuses a Codex session when no Codex app process runs.
  Claude.app may still be opened to create a Claude Code session
  ([NATIVE_SESSIONS.md](NATIVE_SESSIONS.md)).
- **Foreground window only for AX.** The foreground-window check runs once
  the send is known to drive the app through AX. A Codex IPC or app-server
  child delivery needs none.
- **Signature checks.** A passed code-signature check of a desktop app
  launch is reused for 60 s, keyed by pid and launch time.
- **The owning host writes.** A send to a session on another host continues
  on the host that owns it. Paired viewers keep a single writer and hand off
  only the selected draft and reading position.
- **Refusals say how to recover.** A renderer that is not ready, or a
  composer holding a different draft, refuses the send with the safe next
  step. A different draft is never overwritten, and the refusal never turns
  into an automatic press, a retry or a longer deadline.

## Composer text

For macOS Code and native Chat, `native_send::composer_text` checks the
original UTF-8 byte count (1 through 65,536), then folds CRLF to LF in
ordinary prompts before comparing a draft, writing or matching receipts.
A lone carriage return and controls other than tabs and line feeds are
rejected. Structured answers receive no line-ending conversion.

When macOS Codex exposes an inline URL as a separate Accessibility run,
its readback adds a line feed between a space and the HTTP or HTTPS URL.
Only after Muster writes a plain draft does it accept this extra line
feed during readiness and the final comparison before pressing Send.
Existing drafts, structured answers and provider receipts retain their
ordinary comparisons. No draft write or press is repeated.

## Delivery ledger and receipts

- **Pending before dispatch.** The ledger row opens before preparation. A
  preparation failure is a durable rejection; a send whose submission may
  have happened stays unknown and is never replayed, on the same route or
  another.
- **Status without a console.** `AgentSendStatus` validates the exact ledger
  row and the original request body, then reads the outcome without a
  console, a controller or a replay, also after a daemon restart. For an
  unknown send it looks the send up again, read-only (`lookup_send`).
- **Native send checkpoints.** A Mac records a content-free read position
  for a text-only Codex or Claude prompt before submission when it can
  identify its source. An unresolved checkpoint blocks a different send
  to that session, including after a restart. Only an exact status request
  can reconcile restarted work. Reopen the registered session, verify the
  file identity and boundary, and match the first appended prompt. For
  Codex, also support the first new SQLite user item beyond the pre-press
  ordinal in the same thread. Require an intact anchor, a fresh timestamp
  and matching text. Never infer success from time, a reply or a click.
  Clear the checkpoint on settlement or explicit release. Older operations
  without a checkpoint cannot be reconstructed from nearby history.
- **Receipts.** Only newly appended provider records of matching text in the
  registered session confirm a send: a user record, a Claude prompt-queue
  acceptance or delivery, or a queued item absent from the baseline taken
  before the press. Codex equal-label URL wrappers, hard breaks and Markdown
  escapes count as formatting; other edits do not. A working composer that
  returns to Stop accepts a queued send; a disabled submit control is
  ignored. Turn-end records, tool results and sidechains never confirm or
  disprove a send. Codex receipts follow each thread's paginated rollout.
- **After relock.** A receipt that arrives after Locked Use relocked still
  settles the send, read-only. After native cleanup, Claude and Codex sends poll the
  existing guard and ledger every 500 ms for up to 30 seconds. Other native
  sends keep their 18-second ledger wait. Neither path extends console use.
- **Windows Claude Chat.** Wait up to 20 seconds within the available
  console budget. An independent read-only observer follows the same
  window for up to 120 seconds from submission, including the initial
  wait. After that, an exact status query wakes the original observer
  for another read while the daemon and provider are still running.
  The original request and resolved conversation id settle together.
  An unresolved press stays unknown and blocks another send. After a
  restart only a persisted result is available.
- **Late acknowledgements.** The app journals the complete request before
  sending. An unknown result remains pending across navigation. While in
  the foreground the app checks the original request with `AgentSendStatus`
  until settlement or loss of access. The CLI also checks an unknown or
  remotely timed-out send for up to 30 more seconds. JSON RPC sends
  default to 60 seconds total, including confirmation. An explicit
  `--timeout` remains a hard limit. A pending result authorizes only a
  status lookup with the same request body and operation ID.
- **The unconfirmed latch.** An unconfirmed native write blocks every later
  write to the same session until a matching record settles it. The viewer
  offers three ways out: the person confirms delivery
  (`AgentConfirmDelivered`, recorded separately as `user_confirmed`), retries
  with a fresh `op_id`, or ignores the notice with a dismissal token kept
  with the pending send (`pending-send-v1`).
- **Admitted sends.** A sent prompt stays as an `admitted_send` block at the
  conversation's tail, at most 8 per conversation. Match the sent text
  against newly appended records, including Codex user_message events.
  For bilingual sends this is the English request. The Chinese draft
  remains available for recovery. The viewer remembers the preceding user
  record and hides an unconfirmed placeholder and notice once another
  user turn follows it. This never confirms delivery or releases the host
  latch. A new explicit attempt can surface the original controls again.
- **Plugins.** A plugin operation binds the plugin's epoch, and its receipt
  is looked up read-only by `source.rpcId`.

## ChatGPT Code on macOS and Windows

A loaded Codex thread can be written by another client of its existing
[app-server](https://learn.chatgpt.com/docs/app-server). The host reads the
exact ID, checks the provider's direct-input flag and idle or active state,
then sends one turn/start or one turn/steer with the observed turn ID.
It checks the result on that same connection. A send makes no thread/resume,
desktop subscription change, model override or retry. A changed target or a
successor turn stops it. A missed receipt continues to block a second write
even if the next controller uses native controls. Normal ChatGPT Chat and
Dots have different identities and transports.

A desktop already connected to a compatible managed local daemon needs no
launcher. Some desktop builds use a private stdio child even when a managed
daemon is running. The optional Muster relay forwards the desktop arguments
to the bundled CLI and shares that exact child over a private local Unix
socket (AF_UNIX with a peer process check on Windows too). Only compatible
Code runtime commands qualify. Other commands and policy probes pass through.
There is no TCP listener.

On macOS, a launch requesting bundled Codex app tools (including the compact
command) or explicit Remote control keeps native stdio. The helper replaces
itself with the bundled CLI before touching desktop input. Replacing stdio
with a private listener can leave Remote offline and the desktop can reject
the tools connection. Muster never changes Remote settings or signature
checks. For these launches use the desktop's existing verified managed
socket if it serves the loaded thread, or the ordinary Accessibility route.
A stdio-only desktop exposes no second IPC writer or IPC approval channel.

### Approvals over the same socket (macOS)

On a Mac, with the relay or the managed daemon, the host answers command and
file-change approvals through the same app-server. One verified connection
watches thread status and subscribes to no thread. When a writable desktop
thread waits for an approval, it joins that thread with `thread/resume`
(`threadId` and `excludeTurns` only, no override), receives the pending
request and shows it as an approval card: Allow once, Deny or Cancel turn.
It leaves the thread with `thread/unsubscribe` once nothing is pending.

The first answer wins, from the desktop or from Muster. Both clients see
`serverRequest/resolved`, which withdraws the other card. The host writes
an answer once and reports it only when that notification (or the thread
leaving `waitingOnApproval`) confirms it; otherwise the outcome is unknown.
No foreground window or Accessibility is needed, and the AX card steps
aside while IPC answers. Locked Use still applies to a remote answer on a
locked Mac.

The host never replies to permission requests, terminal-input or managed
human approvals, questions, MCP elicitations, tool calls, sign-in refreshes
or unknown requests. While one is pending in a thread, that thread's
approvals stay with the desktop window (AX). In the host log, look for
`Codex desktop approvals listening` and, after an answer,
`desktop app-server resolved an approval`.

A Windows host answers no approvals: it takes prompts and answers to
question cards only, and runs no approval watcher. Answer approvals in the
Codex app there.

### A closed Codex app's thread

When no Codex app process runs on the Mac and no other process holds the
thread's writer lock, `.jsonl` or `.jsonl.zst` (checked with `lsof`, 3 s
limit), Muster continues the thread in its own child:
`codex app-server --listen stdio://`, `thread/resume` (`threadId`,
`excludeTurns`), then `turn/start`. The child declines every approval and
stops after `turn/completed`. A thread another process holds, or a turn of
Muster's own child still running, refuses the prompt before anything is
sent, with words that say why. Holders that cannot be read, and Orca
threads, leave the route unchanged. A lost or refused turn is unknown and
never resent. macOS only.

### Persistent setup on the host

Check that the installed host build ships the helper before enabling it.
An app-server that only speaks to the desktop over stdio has no socket that
Muster can join.

Use the helper shipped with the installed host build. It is built with
`cargo build --locked --release -p musterd --bins`. Enable once from the
final install location, under the ordinary desktop user. On macOS this
requires ChatGPT in Applications. On Windows it requires the registered
Codex Store package and its signed bundled CLI.

On macOS run from a Terminal in the graphical login session

```sh
/Applications/Muster.app/Contents/Helpers/muster-codex-desktop --muster-ipc enable
```

On Windows run from the installed directory containing Muster.exe

```powershell
.\muster-codex-desktop.exe --muster-ipc enable
```

Substitute `status` to inspect the startup configuration or `disable` to
remove it before moving or uninstalling the helper. This is opt-in. It sets
the user's `CODEX_CLI_PATH`, which other applications launched in the same
environment can also see. A different user override is left alone. macOS
applies the setting to the login session and restores it with a user
LaunchAgent at login. Windows stores a user environment variable and
notifies the shell. Its ZIP updater follows an existing override only when
it points to the helper beside the previous version's shortcut target.

On macOS the installed daemon with the default profile retires the exact
legacy login job pointing into the user's Application Support/Muster/Helpers
directory and clears only that legacy override. This restores native startup.
To opt in again, run `enable` explicitly. It can replace a recognized legacy
job directly. `disable` recognizes both locations. Unknown jobs and unrelated
overrides are preserved. A background SSH session has a different launch
environment, so `status` identifies its domain and mutations require Aqua.

No command restarts ChatGPT or changes a running conversation. Quit the
desktop normally when idle and reopen it from the Dock or Start menu.
If its parent still has the previous environment, sign out and back in.
After Muster itself is updated, reopen ChatGPT the same way: the running
relay's file was replaced, so on a Mac the host no longer recognizes the
Codex worker it started ([ADR 0007](adr/0007-native-desktop-sessions.md)).
On a Mac a one-time alternative remains available with no persistent change.

```sh
open -n --env "CODEX_CLI_PATH=/Applications/Muster.app/Contents/Helpers/muster-codex-desktop" /Applications/ChatGPT.app
```

### Verify the route

Each eligible macOS relay launch checks the current bundled CLI before
reading desktop input. A separate, verified connection must initialize
and return a loaded-thread list. An empty list is healthy. A failed
startup check restores the ordinary stdio launch before any desktop input
is read. Once forwarding begins, a disconnect ends that connection without
retry. The helper's `--muster-ipc status` reports the last recorded launch
and separately probes the relay or managed endpoint used for discovery.
Neither a past check nor a live listener proves Remote availability. Verify
Remote by reading the original thread from another device and check the
desktop tool startup separately. The private diagnostic
file holds a reason code or a successful check, with no arguments, thread
IDs or messages. Check this command after a desktop update. If the bundled
executable moved, disable the override before relaunching and update the
helper.

The host logs the endpoint and reason when discovery selects native controls.
`NoSocket`, `Connection`, `Identity`, `Handshake`, `Initialize` and `Timeout`
describe the listener check. On a Mac, the first time an identity check
refuses a peer (usually the approvals watcher, soon after the host starts)
the host logs once per process the pid and executable of that peer, or
`gone` when the file was deleted after it started, as for a daemon an
upgrade left behind; quit that process to free the socket
([ADR 0007](adr/0007-native-desktop-sessions.md)).
`Thread` and `NotLoaded` concern the exact destination. A send that used
native controls because the writer was missing carries that reason. The
viewer shows one informational notice for consecutive successful fallbacks
with the same reason in the open conversation. A fresh native failure
preserves its recovery guidance. Reading an older ledger receipt does not
repeat a route notice. A missing receipt remains unknown.

Startup configuration does not prove a write. With an approved test thread,
check the host log for `selected desktop app-server IPC`, then
`desktop app-server acknowledged`. Verify the matching user turn and
provider reply on the original ID. On a Mac with the app running, a prompt
takes AX first; a log line `Accessibility could not reach the conversation,
using desktop app-server IPC` marks the fallback. A changed target or
unconfirmed submission stops delivery. Verify this again after desktop
updates. Never expose the local socket over the network.

## Codex on Windows through UI Automation

When the app-server writer is not available, the Windows adapter sends
through UI Automation. It needs a fresh, exact thread identity before it
types: it reads the conversation's Copy deeplink result from the verified
Codex process, keeping and restoring the clipboard (up to 128 MiB) and
declining before the action when it cannot restore it. It waits up to 4 s
for the selected thread to open, never overwrites an existing draft, and
stops on a changed target or local input. Only ordinary text takes this
path.

On builds with two expandable toolbar actions, the adapter looks for one
enabled, expandable `text-conversation-title` button in the chat toolbar.
If a marked title is unavailable it never substitutes the adjacent action.
Without a marker the legacy Chat actions and unique dynamic menu checks
still apply. If the title menu disappears before Copy appears, the link
read can restart within the existing settling window. Local input or a
changed target stops the operation. This never retries a submission.

Windows offers a prompt for desktop app sessions, and for a Codex thread
also the answers to its question cards. It does not advertise the
`agent.app.control.v1` service; it advertises `agent.app.questions.v1`, which
gives Codex threads `SEND_AND_QUESTIONS` and other desktop app sessions
`SEND_ONLY`. The daemon refuses other operations, so approvals, stop and the
queue stay in the app. Native thread creation on Windows is
unsupported. Each stage of a send is named in the host log; `muster debug
ax-code` reports what the adapter sees, including the question card
controls it counts, and `muster debug ax-code Claude` the same for the
Claude window.

A question card is answered in the thread's window as the user would answer
it. The adapter opens the thread and checks its identity as for a send, then
the question engine that answers cards on a Mac picks the controls: the
choices, Other and its answer field, Next and Submit. Every press needs the
same window, process and input generation and the same pending question.
The composer bounds every card. An answer field that already holds other
text is left as it is. The answer counts only once Codex's rollout records
it; otherwise the outcome is unknown and nothing is pressed again.

## Claude on Windows through UI Automation

A prompt to a Claude Code session goes through the composer of the Claude
desktop app, which must be running. There is no other route: a prompt sent
through a peer would change the speaker.

1. Claude's own list of conversations
   (`%APPDATA%\Claude\claude-code-sessions`) maps the session to the app's
   conversation id. No entry, or more than one, refuses the send.
2. The page's address must name that conversation. When it does already, the
   window stays as it is. Otherwise the app's own link opens the session,
   addressed to the package of the running app only.
3. The composer must be empty. A draft is never overwritten.
4. The prompt is written, and must read back exactly, paragraph by
   paragraph, with one enabled Send beside it. The button is checked once
   more and pressed once.
5. The session's own transcript must record the prompt within the receipt
   budget. While a turn runs, Claude queues the prompt and records that at
   once.

Every look at the window repeats the proof of step 2. Typing or moving the
mouse in Claude's window stops the send; doing so in another app does not,
but the link and the write wait for a moment without either. A
prompt that was written but not sent is taken back. A file attached in the
composer without any text is not noticed, and goes out with the prompt.

Claude's window must be drawn to be read. When other windows cover it, or the
display is off, Muster shows it above them until Claude took the prompt and
then puts the window order and the keyboard back. If the window still is not
drawn, such as on another virtual desktop, nothing is written and the message
says so. If a written prompt could not be taken back, the message says that
it may still be in the composer: remove it there before you send again.

## Claude Desktop on macOS

### Continue a live local Code conversation

Muster sends through the original Claude Desktop composer. Keep the application
open and grant Accessibility access. When a native control cannot be located,
the configured AX Agent can help resolve it under the original session,
input and screen checks. A busy window, missing authorization or uncertain
receipt never switches delivery to a peer. Check the original conversation
before retrying an uncertain send. Historical messages attributed to Muster
can still be read. A new send requires fresh evidence of typed or queued input.

### Approvals and question cards

Muster requires no Claude hooks and does not edit Claude settings. Permission requests and answers
follow the channel that owns the pending request.

- For an existing **Desktop Code** conversation, the desktop host owns
  the worker's stdio control channel. Muster can read structured questions
  from the transcript. Approvals and question responses always use
  Accessibility on the original desktop card. Muster follows single-choice checkboxes to the next page and
  waits for the final Send all command.
- For a **Claude Code CLI** conversation started in Muster, Shared Rust
  reads the live control request and sends its answer on that worker's
  stdio connection. This does not need Accessibility. Opening a new CLI
  session cannot take over a pending Desktop request
  ([NATIVE_CLI.md](NATIVE_CLI.md)).

Never post a confirmation phrase as a substitute for a tool response.
If the original request is no longer present, refresh the conversation
before making another decision.

### Earlier read-only observations

Tested Desktop 19.9903.1 with Claude Code 2.1.341. On one machine
[claude agents --json](https://code.claude.com/docs/en/agent-view)
reported two idle interactive sessions. Both processes descended from
Desktop. Both session IDs joined uniquely to the desktop registry's
cliSessionId and to a local transcript. Only counts and identity matches
were collected. Both processes also held a same-user local socket. No
connection was made to those sockets. Their presence alone establishes
neither supported methods nor permission to submit. Interactive also
includes terminal sessions. Match the
exact local ID, unique active desktop mapping and process instance, and
drop stale state on restart. A closed history entry may have no live PID.
Continue using the existing read-only history adapter. Reconcile incremental
records with a bounded live snapshot, never by title or current directory.

### Which client can start a turn

- [Desktop Remote Control](https://code.claude.com/docs/en/desktop)
  can connect a local Code session to Claude's own mobile and web clients.
  The session's switch and organizational policy apply. This is a supported
  path for a person to continue the original session. The documented client
  surfaces do not establish a third-party local input API for Muster.
- [Agent SDK resume](https://code.claude.com/docs/en/agent-sdk/sessions)
  continues a saved session by ID. It cannot prove ownership of the live
  Desktop process. Keep it on Muster's independent CLI path. The CLI attach
  command targets background sessions. Neither operation should be invoked
  on an interactive desktop writer during viewer handoff.
- [Channels](https://code.claude.com/docs/en/channels) can push events and,
  when supported, relay permission requests. They require per-session
  opt-in and may be gated by organizational policy. No equivalent opt-in
  was verified for sessions already created by Desktop. A standard
  [Desktop MCP extension](https://support.claude.com/en/articles/10949351-getting-started-with-local-mcp-servers-on-claude-desktop)
  exposes tools to Claude. Installing it alone gives no guarantee that an
  idle desktop session accepts an inbound message.

## How to test

```sh
cd src/muster
cargo test -p muster-agent --offline --lib -- route codex_writer codex_resume codex_approvals claude_peer
cargo test -p muster-agent --offline --lib -- receipt unconfirmed native_send native_code_send
cargo test -p musterd --offline --test send_status --test unconfirmed --test provider_queue --test session_continuity
cargo test -p muster-app-core --offline --lib -- send_recovery admitted
```

Unit tests use controlled controllers and fake app-servers. They do not
prove a send on an installed, signed build: check the host log lines above
and the provider transcript on a paired Mac, and repeat after each Codex or
Claude Desktop update.
