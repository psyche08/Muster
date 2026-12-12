# Desktop session writers

See [ADR 0476](adr/0476-desktop-writer.md) and [ADR 0477](adr/0477-claude-desktop-peer.md).
Results below are specific to the tested desktop builds. A session listing alone confers no write access.

## ChatGPT Code on macOS

A loaded Codex thread can be written by another client of its existing
[app-server](https://learn.chatgpt.com/docs/app-server). The host reads the
exact ID, checks the provider's direct-input flag and idle or active state,
then sends one turn/start or one turn/steer with the observed turn ID.
It checks the result on that same connection. There is no thread/resume,
desktop subscription change, model override or retry. A missed receipt
continues to block a second write even if the next controller uses AX.
Normal ChatGPT Chat and Dots have different identities and transports.

A desktop already connected to a compatible managed local daemon needs no
launcher. Some desktop builds launch a private stdio child even if a managed
daemon is running. Use an explicit launch for this case. Check the host is
idle, quit ChatGPT normally and use the separately built and signed
muster-codex-desktop helper as CODEX_CLI_PATH for that launch only. The
helper requires the standard ChatGPT application path. It forwards the
desktop's runtime arguments to the bundled binary and bridges the desktop
client to that exact child over a private Unix socket. The desktop keeps its
own permissions and resolves questions and approval requests. Existing
SSH connections and the managed server stay separate. A normal relaunch
restores the original startup path. This option depends on version-specific
desktop behavior and should be tested after an app update.

Build the optional helper from the Rust workspace with
`cargo build --locked --release -p muster-agent --bin muster-codex-desktop`.
Use the signed binary from the host operator. A sample launch after normal
quit, with the helper installed at the chosen absolute path, is

```sh
open -n --env "CODEX_CLI_PATH=$HOME/Library/Application Support/Muster/desktop/muster-codex-desktop" /Applications/ChatGPT.app
```

Only the runtime invocation observed on the tested desktop build opts in.
Policy probes and other CLI commands go directly to the bundled executable.
The launcher does not change startup items. After opening a dedicated test
thread, check the host log for a desktop app-server acknowledgement and
verify the matching user turn and provider reply on the original ID.

Do not use a local launcher to take over a session in an already running app.
An ordinary launch with no reachable owner uses existing native controls.
No cross-device authorization changes. Never expose the local socket over
the network or export account state to a viewer.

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
route. Questions and approvals use native controls unless a live callback is available.

This path requires a unique current Desktop binding and a signed, idle
worker with a private local messaging endpoint. A busy or unverifiable
advertised worker blocks submission. When no endpoint is advertised,
the existing native controls remain available with Accessibility access.
Regular Chat, Cowork and remote sessions have no new writer here.

### Optional local approvals and question cards

[ADR 0478](adr/0478-claude-desktop-callbacks.md) adds a separate path for
[PermissionRequest](https://code.claude.com/docs/en/hooks#permissionrequest).
It requires a signed installation at `/Applications/Muster.app` on the
host. Opt in on that Mac for a single trusted project. The commands below
show the current scope, enable it and remove it respectively.

```sh
python3 scripts/claude-desktop-hook.py --project "$PROJECT" status
python3 scripts/claude-desktop-hook.py --project "$PROJECT" enable
python3 scripts/claude-desktop-hook.py --project "$PROJECT" disable
```

Use `--user` in place of `--project "$PROJECT"` only for an explicit
user-wide installation. Use a single scope. The script merges one hook
into the selected settings file and preserves existing entries. Review
the hook in Claude, then use a newly opened local Code session if the
worker has not loaded it yet. Only a signed Claude Desktop worker can
open a Muster card. Other clients invoking this helper get no decision.

Open the same conversation in a paired viewer. A live callback carries
the original tool input or the complete question list. Allow once or
reject the tool, or answer all pages. There is no permanent allow action.
If another client answers, the callback ends, or four minutes pass, check
Claude for the current decision. On timeout Muster sends no answer. A
callback receipt confirms writing the answer back to Claude. It does
not guarantee that a tool ran or that Claude accepted the answer first.

This route only handles requests emitted through that hook. Plan-mode
changes, special desktop task cards, subagents and prompts with no active
callback retain the native path. Installing the hook cannot take over
a request that has already opened. Do not add it to a shared repository's
tracked settings.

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

### Earlier hook research

[Hooks](https://code.claude.com/docs/en/hooks) provide a narrower experiment.
In a disposable opt-in workspace, start with observation of SessionStart,
UserPromptSubmit, Stop and SessionEnd. Validate the exact session and
tool-use identifiers, disconnect and timeout behavior. For AskUserQuestion,
check whether this desktop version honors a PreToolUse result carrying
the original questions and explicit answers. For PermissionRequest,
require an explicit decision on the current request from an authorized
viewer. A timeout, duplicate, revoked grant or stale response must leave
the provider in control. A hook that runs during tool use cannot start an
idle turn. Do not auto-approve or install global hooks during discovery.

No Claude settings, hooks or permissions were changed. No public
writer was established for regular Claude Chat or Cowork. Keep the existing
native send route for those surfaces. To promote any proposed route, use
two disposable sessions, prove one original user turn and reply, no sibling
delivery, one answer and one approval across a viewer switch, and confirm
the desktop remains usable after disconnect.
