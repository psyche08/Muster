# Desktop session writers

See [ADR 0476](adr/0476-desktop-writer.md), [ADR 0477](adr/0477-claude-desktop-peer.md) and [ADR 0517](adr/0517-answer-codex-desktop-approvals-over-ipc.md).
Results below are specific to the tested desktop builds. A session listing alone confers no write access.

## Route order on a Mac

Since [ADR 0543](adr/0543-accessibility-first-for-desktop-prompts.md), a
prompt to a ChatGPT (Codex) or Claude desktop session takes Accessibility
first whenever the app runs and Muster holds the Accessibility permission.
The writers below carry it only when Accessibility could not reach the
conversation before typing anything (a busy foreground window, local input
that did not go quiet, a conversation it could not find or select); the
result then says "Muster used IPC". A failed Accessibility submission is
never resent by another route. When the app is not running, the order is
the app-server writer, the Claude peer, then Muster's own app-server child
for a closed app's thread ([ADR 0515](adr/0515-continue-a-codex-thread-while-the-app-is-closed.md)).
Muster never opens the Codex app, for a prompt or to create a session.
Windows keeps the writer first, then UI Automation.

## ChatGPT Code on macOS and Windows

A loaded Codex thread can be written by another client of its existing
[app-server](https://learn.chatgpt.com/docs/app-server). The host reads the
exact ID, checks the provider's direct-input flag and idle or active state,
then sends one turn/start or one turn/steer with the observed turn ID.
It checks the result on that same connection. A send makes no thread/resume,
desktop subscription change, model override or retry. A missed receipt
continues to block a second write even if the next controller uses native controls.
Normal ChatGPT Chat and Dots have different identities and transports.

A desktop already connected to a compatible managed local daemon needs no
launcher. Some desktop builds use a private stdio child even when a managed
daemon is running. The optional Muster relay forwards the desktop arguments
to the bundled CLI and shares that exact child over a private local Unix
socket. It recognizes only the observed Code runtime command. Other commands
and policy probes pass through. The desktop handles permissions and questions
as before. There is no TCP listener.

### Approvals over the same socket

With the relay or the managed daemon, the host answers command and
file-change approvals through the same app-server ([ADR 0517](adr/0517-answer-codex-desktop-approvals-over-ipc.md)).
One verified connection watches thread status. When a writable desktop
thread waits for an approval, it joins that thread with `thread/resume`
(`threadId` and `excludeTurns` only, no override), receives the pending
request and shows it as an approval card: Allow once, Deny or Cancel turn.
It leaves the thread with `thread/unsubscribe` once nothing is pending.

The first answer wins, from the desktop or from Muster. Both clients see
`serverRequest/resolved`, which withdraws the other card. The host writes
an answer once and reports it only when that notification (or the thread
leaving `waitingOnApproval`) confirms it; otherwise the outcome is unknown.
No foreground window or Accessibility is needed. Locked Use still applies
to a remote answer on a locked Mac.

The host never replies to permission requests, terminal-input or managed
human approvals, questions, MCP elicitations, tool calls, sign-in refreshes
or unknown requests. While one is pending in a thread, that thread's
approvals stay with the desktop window (AX on macOS). In the host log,
look for `Codex desktop approvals listening` and, after an answer,
`desktop app-server resolved an approval`.

### Persistent setup on the host

The macOS 1.8.1 bundle lacks the persistent launcher. Check for the
helper in the installed build before enabling it. An app-server that only
speaks to the desktop over stdio has no socket that Muster can join.

Use the helper shipped with the installed host build ([ADR 0491](adr/0491-persistent-desktop-ipc.md)).
It is built with `cargo build --locked --release -p musterd --bins`. Enable
once from the final install location, under the ordinary desktop user.
On macOS this requires ChatGPT in Applications. On Windows it requires
the registered Codex Store package and its signed bundled CLI.

On macOS run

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

No command restarts ChatGPT or changes a running conversation. Quit the
desktop normally when idle and reopen it from the Dock or Start menu.
If its parent still has the previous environment, sign out and back in.
After Muster itself is updated, reopen ChatGPT the same way: the running
relay's file was replaced, so on a Mac the host no longer recognizes the
Codex worker it started (ADR 0536).
On a Mac a one-time alternative remains available with no persistent change.

```sh
open -n --env "CODEX_CLI_PATH=/Applications/Muster.app/Contents/Helpers/muster-codex-desktop" /Applications/ChatGPT.app
```

### Verify the route

Each recognized macOS launch checks the current bundled CLI before
reading desktop input. A separate, verified connection must initialize
and return a loaded-thread list. An empty list is healthy. A failed
startup check restores the ordinary stdio launch before any desktop input
is read. Once forwarding begins, a disconnect ends that connection without
retry. The helper's `--muster-ipc status` reports the last recorded launch
and separately probes the live private listener. The private diagnostic
file holds a reason code or a successful check, with no arguments, thread
IDs or messages. Check this command after a desktop update. If the bundled
executable moved, disable the override before relaunching and update the
helper. See [ADR 0496](adr/0496-desktop-ipc-health.md).

The host logs the endpoint and reason when discovery selects native controls.
`NoSocket`, `Connection`, `Identity`, `Handshake`, `Initialize` and `Timeout`
describe the listener check. On a Mac, the first time an identity check
refuses a peer (usually the approvals watcher, soon after the host starts)
the host logs once per process the pid and executable of that peer, or
`gone` when the file was deleted after it started, as for a daemon an
upgrade left behind; quit that process to free the socket (ADR 0536).
`Thread` and `NotLoaded` concern the exact destination. The viewer shows
one informational notice for consecutive successful fallbacks with the same
reason in the open conversation. A fresh native failure preserves its
recovery guidance. Reading an older ledger receipt does not repeat a route
notice. A missing receipt remains unknown. See
[ADR 0494](adr/0494-desktop-send-preparation.md).

Startup configuration does not prove a write. With an approved test thread,
check the host log for `selected desktop app-server IPC`, then
`desktop app-server acknowledged`. Verify the matching user turn and
provider reply on the original ID. Missing owners and unloaded threads
use native controls (AX on macOS, UI Automation on Windows). A changed
target or unconfirmed submission stops delivery. Verify this again after
desktop updates. Never expose the local socket over the network.

## Claude Desktop on macOS

### Continue a live local Code conversation

Muster can send a prompt to the original, idle Claude Desktop Code worker
from a paired viewer. This uses an unofficial local peer protocol
([ADR 0477](adr/0477-claude-desktop-peer.md)). Select the existing session
and send normally. No new Claude login, session resume, hook or global
Claude setting is required. Keep Claude Desktop and the session open.

The worker receives a peer message from **Muster**. Claude can decline
an instruction or ask for confirmation. Existing device permissions and
Claude approvals still apply. A transcript receipt confirms delivery of
the prompt. A model reply is a separate event. Check the original session
if delivery remains unknown. Never repeat an uncertain send by another
route.

This path requires a unique current Desktop binding and a signed, idle
worker with a private local messaging endpoint. While Claude Desktop runs,
Muster uses its native controls first and this peer only when they cannot
reach the conversation ([ADR 0543](adr/0543-accessibility-first-for-desktop-prompts.md)).
With no advertised endpoint, Muster uses the existing native controls. If
the socket disappears, refuses the connection or times out before
submission, Muster automatically tries Accessibility once for the same
send ([ADR 0480](adr/0480-claude-peer-ax-fallback.md)), unless
Accessibility already failed for it.
This may temporarily select the conversation. The Mac must grant Accessibility
access for this step. Busy or unverified workers block submission. A missing
receipt after a possible write never triggers automatic resending.
Regular Chat, Cowork and remote sessions have no new writer here.

### Approvals and question cards

Muster requires no Claude hooks and does not edit Claude settings
([ADR 0479](adr/0479-claude-without-hook-configuration.md)). Peer receipts
cover conversation messages. Permission requests and answers follow the
channel that owns the pending request.

- For an existing **Desktop Code** conversation, the desktop host owns
  the worker's stdio control channel. Muster can read structured questions
  from the transcript. Approvals and question responses always use
  Accessibility on the original desktop card, even when peer messaging
  works. Muster follows single-choice checkboxes to the next page and
  waits for the final Send all command. A peer prompt cannot confirm a
  decision on a tool.
- For a **Claude Code CLI** conversation started in Muster, Shared Rust
  reads the live control request and sends its answer on that worker's
  stdio connection. This does not need Accessibility. Opening a new CLI
  session cannot take over a pending Desktop request.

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
