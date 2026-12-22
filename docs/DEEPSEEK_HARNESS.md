# DeepSeek Harness

Decisions: [ADR 0012](adr/0012-deepseek-harness.md).

DeepSeek Harness (DSH, bundle `com.deepseek.dsh`, provider `deepseek`) is a
desktop agent app. Muster lists, reads and drives its sessions through
`muster-dsh-bridge`, a plugin that runs inside the app. Accessibility is never
used for DSH. This document describes how that works for a developer. The
plugin's install, removal and acceptance steps are in its
[README](../src/muster/deploy/deepseek-harness/README.md).

## Components

| Component | Where | Role |
|---|---|---|
| Plugin `muster-dsh-bridge` | `src/muster/deploy/deepseek-harness/` (`index.js`, `cordis.patch.yml`) | A Cordis plugin in the app's `desktop` profile. Adapts the app's Host services on one socket; decides nothing |
| App identity | `muster-core/src/apps.rs` (`DEEPSEEK`) | Labels, bundle id and the code-signing requirement musterd verifies |
| App profile | `muster-agent/profiles/deepseek.toml` | Capabilities, the `[plugin]` table and the record grammar; schema in [APP_PROFILES.md](APP_PROFILES.md) |
| Client and controller | `muster-agent/src/deepseek_app.rs` | `Link` to the socket, `PluginController`, catalog `publish`, history `transcript`, task methods and `create` |
| Grammar hooks and offline reader | `muster-agent/src/deepseek.rs` | Titles, ids, subagent links and turn outcomes; file discovery only for offline fixtures |
| Workspace sections | `muster-agent/src/sections.rs` (`workspace`) | Turns the app's workspace state into `deepseek` sections and pins |
| Daemon loop | `musterd/src/agent_bridge.rs` (`app_links`, `deepseek_desktop`) | Verifies the serving App, refreshes the link on its period and binds controllers |
| Native creation | `musterd/src/native_create.rs` (`through_deepseek`) | `agent_native_create` for `deepseek` |
| Multica task sessions | `musterd/src/multica/task_session.rs` | Attended create and reopen from the Multica workbench ([multica.md](architecture/multica.md)) |
| Apple presentation | `MusterUI/DeepSeekConversation.swift`, `ChatStyle.swift`, `SessionChrome.swift`, `TraceScreen.swift` | The `deepseek` conversation style, session header and trace page ([CONVERSATION_WORKBENCH.md](CONVERSATION_WORKBENCH.md)) |

## The socket and its protocol

The plugin serves `$DSH_HOME/muster/bridge.sock` (by default under `~/.dsh`).
The directory is mode 0700 and the socket 0600. Each request and each reply is
one JSON line.

| Request | What it does in the app |
|---|---|
| `hello`, `state` | Protocol, pid, the contract, the live agent registry, and the approvals and question cards waiting for a person |
| `session.list.v1` | Lists existing sessions with their title projections and the app's workspace state |
| `session.history.v1` | Reads bounded pages of a session's events without resuming it |
| `prompt` | Sends through `sessionController.prompt`, the path the app's window uses |
| `cancel` | Stops the running turn and keeps queued prompts |
| `approve`, `answer` | Answers a waiting approval or question card |
| `prompt.lookup` | Reads an existing receipt by session and native request id, without sending |
| `task.create.v1`, `task.inspect.v1`, `task.resume.v1` | Creates a session with a given id, directory and store; inspects or reopens it |

`hello` and `state` advertise a contract: version, domain `app`, provider
`deepseek`, a random per-instance epoch and the operation names. Each request
is bound to that epoch, the session and the ledger operation, and the reply
echoes the binding. The contract and receipt recovery are shared with other
desktop writers; see [DESKTOP_WRITERS.md](DESKTOP_WRITERS.md).

Catalog, history and task methods need plugin 0.4.0
(`src/muster/deploy/deepseek-harness/package.json`).

## Verifying the serving process

musterd talks to the socket only when DSH serves it:

1. The link (`deepseek_app::Link`) reads the socket's peer pid
   (`LOCAL_PEERPID` on macOS, `SO_PEERCRED` on Linux).
2. musterd's loop (`agent_bridge::app_links`) checks that pid against the
   code-signing requirement in `muster_core::apps` and reads the process's
   launch time before and after the check.
3. Every later exchange must come from that pid and launch. When another
   process serves the socket, a write is refused before it is sent.
4. Task methods and creation also require the plugin's process to be a child
   of the signed DSH desktop App (`Platform::signed_app_child`).

A request takes effect only when its line is complete, so a failed write
means "not sent". A lost reply leaves the outcome unknown; it is never
replayed.

## Catalog and history

The link refreshes every second. On each refresh `publish` asks
`session.list.v1` for the sessions and the app's workspace state, and keys
the rows to the serving launch (`pid:start:epoch`).

- With no verified live plugin, or a plugin without `session.history.v1`, the
  DSH list is cleared. Muster never falls back to the app's files.
- A session id is `session-<uuid>`. A subagent may have a bare `<uuid>` id
  when its header says `origin: "subagent"`; it is hidden from lists and shown
  under its parent's Subagents tab. A person's session with a
  `parentSession` is a fork in its parent's family.
- Workspaces in `global.workspaceIds` order become sections `workspace:<id>`.
  The first workspace that claims a session keeps it. `pinnedSessionIds`
  become pins, and archived sessions are not listed. Section behaviour in
  general is in [CHAT_CATALOG.md](CHAT_CATALOG.md).

History is read with `session.history.v1` in at most 128 bounded pages. Each
reply must echo the session, the offset and a stable total, or the read
fails. The events are parsed by the shared JSONL engine with the grammar in
`deepseek.toml`:

- A person's message is the event's `data`; an assistant's is
  `data.message`. User messages the person did not write (runtime context,
  skill reminders, messages between agents) are skipped.
- Timestamps are epoch milliseconds.
- `reasoning` blocks become assistant text with `phase = "reasoning"`. They
  are never the final answer, never streamed as reply text over ACP and never
  searched. The timeline shows them as collapsed Reasoning rows.
- The text of an assistant message that calls no tool is the final answer
  (`final_without_calls`).
- A tool result is `failed` when `isError` is true, otherwise `completed`.
- A `turn/end` reason other than `completed` adds a `turn_status` message:
  `error` reads `Turn: failed`, `aborted` and `max-tokens` read
  `Turn: interrupted`, and an unknown reason reads `Turn: ended (<kind>)`.
- Usage sums a turn's requests and counts cache reads and writes as input.
  No price is shown.

Content search reads prompts and replies only.

### Offline fixtures

`deepseek.rs` can also read the app's own files: Zstandard-framed event logs
under `~/.dsh/sessions` (format 4), the title cache and `workspace.json`. That
reader runs only when `AgentConfig.offline_app_fixtures` is true, which only
tests set. Nothing in Muster writes to `~/.dsh`.

## Live state and control

`PluginController` (controller kind `plugin`) is attached to each session of
the verified launch and detached when that launch exits or another replaces
it.

| App's live registry | Session state |
|---|---|
| Lists the session as running | `running` |
| Lists a waiting approval or question card | `waiting_approval` |
| Read in full, session absent | `idle` |
| Entry unreadable, or launch unread or exited | `unknown` |

Transcript events never become live activity.

Approvals and question cards:

- The plugin registers the first global listener for each. It offers the
  request to Muster and passes it to the app's window at once.
- Whichever side answers first wins. An answer from Muster withdraws the
  window's prompt.
- With no window open, the plugin waits only while a Muster daemon has polled
  within the last 10 seconds. Otherwise the request fails closed.
- Approval options are `Allow once` and `Reject`. Question options carry the
  app's labels, and free text is allowed. An answer is checked against what
  was asked.

Daemon rules are those of Claude and Codex. Remote sends, approvals and
interrupts pass the member's scopes, the provider queue, the desktop lock,
capability checks and the idempotency ledger. On a locked Mac they also need
the Mac's `allow_locked_control` policy, the app on the allowlist and a signed
Locked Use operation ([LOCKED_USE.md](LOCKED_USE.md)); only the Accessibility
steps are skipped. Without an attached plugin controller a request is refused
with an installation hint.

Not offered: queued-message edits, model or effort choice, continued
questions, images and attachments.

## Creating a session

Choose **DSH** in **New session** on an unlocked Mac advertising
`agent.native_create.deepseek.v1`. The Mac advertises this after finding
the DSH data directory at startup. The standalone choice uses the plugin
and takes no model. For Orca's DSH agent choose `orca-dsh` instead
([ADR 0027](adr/0027-new-session-targets.md)).

The provider is `deepseek` in `agent_native_create` (`through_deepseek`).

1. Before the ledger: the Mac is unlocked and no Locked Use transaction owns
   the console, the app is on the allowlist, the directory exists and its
   canonical path is UTF-8, and the plugin is live, offers the task methods
   and is a child of the signed App. A failure here can be retried.
2. The session name is derived from the ledger operation
   (`plugin_control::created_session`). The first message's request id is
   derived from the session and the operation, so a receipt lookup can confirm
   it exactly.
3. The creation takes the provider queue and the desktop lock, records
   `agent.native_create`, checks the Mac and the App again, and sends
   `task.create.v1`. The App must confirm the session, directory and store.
4. It sends the prompt as the first message and waits up to 15 seconds for the
   history to list the session in that directory with the prompt first.

The outcome is applied (the App acknowledged the first message, or a receipt
shows it), rejected (refused before the session existed, or the first message
was definitely not sent; the reason names the blank session left behind) or
unknown. It is never replayed. The scheduler and Locked Use creation refuse
`deepseek`.

## Multica task sessions

On the unlocked host Mac, the Multica workbench offers "create task session
in DSH App" and "resume original session" for an issue. These are attended
actions:

- One session slot per issue, bound to the authenticated Multica member and
  service. A fresh native id is reserved before the host is touched.
- Create uses `task.create.v1`; reopen uses `task.inspect.v1` and
  `task.resume.v1` on the persisted binding only.
- Neither action sends a prompt, launches a CLI or reports an upstream run. A
  lost create reply is reconciled only when an explicit reopen observes the
  reserved id.

There is no DSH runtime for Multica's scheduler and no task credential
delivery to DSH. See [multica.md](architecture/multica.md#dsh-app-task-sessions).

## Limits

- DSH and the plugin must be running. Otherwise no sessions are listed and
  nothing can be sent.
- A DSH release that breaks the plugin fails closed: requests time out or are
  refused.
- Creation is two plugin calls; a first message refused after the session
  exists leaves a blank session, named in the rejection.
- A step without tool calls followed by another step (for example when a
  message is queued mid-turn) still has its text marked as an answer.

## Testing

- Rust: `cargo test -p muster-agent --test deepseek` and
  `cargo test -p musterd --test deepseek`, plus the unit tests in
  `muster-agent/src/search.rs`, `muster-agent/src/usage.rs` and
  `musterd/src/multica/task_session.rs`.
- Plugin: `node --test test/*.test.js` in `src/muster/deploy/deepseek-harness`
  (Node 22 or newer).
- Installed App: the ignored `installed_app_plugin` test in
  `musterd/tests/deepseek.rs` against an isolated host, as the plugin's
  [README](../src/muster/deploy/deepseek-harness/README.md) describes. It sends
  one synthetic prompt and needs no model credentials.
- Still open: phone acceptance against an installed App, including locked-Mac
  control.
