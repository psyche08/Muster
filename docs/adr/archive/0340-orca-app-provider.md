# ADR 0340: Adapt Orca.app as an App provider over its own runtime interface

- Date: 2026-11-27
- Status: Superseded by [ADR 0011](../0011-orca.md) on 2026-12-18 (was: Accepted for implementation (design approved at the checkpoint;
  remote chat creation, one follow-up send, its status and history readback
  verified on device; see Verification); section 14 (the owner's switch) and
  decision 10.2 superseded by [ADR 0502](0502-orca-control-always-on.md))
- Domain: orca
- Related: `docs/AGENT_CONTROL_DESIGN.md` section 4, ADR 0322 (the `orca`
  name), ADR 0341 (provider registry and session routes), ADR 0073/0074
  (DeepSeek: read-only source plus an app-owned control channel),
  `docs/APP_PROFILES.md`

## Context

Muster controls agent sessions in desktop apps. Orca.app
(`com.stablyai.orca`, team `6CX3WHS9HZ`, observed version 1.4.278, an
Electron app) is a new target, and the owner asked for every agent
operation to be supported. In this repository `orca`, `orca:` and
`agents:orca` already name Muster's own CLI sessions, so Orca.app needs a
separate identity (ADR 0322).

The initial design drew on read-only observations on one Mac on 2026-11-27: the
application bundle's compiled JavaScript, its bundled CLI and skill
documentation, copies of its SQLite stores opened read-only, read-only
CLI queries, and one accessibility dump. Nothing was clicked, typed or
sent in the app. The instance had no project, no workspace and no open
agent; it held one stored chat created by a bot.

### What Orca is

Orca hosts agent CLIs (Claude Code, Codex, OpenCode, Pi, Cursor and
others; `preflight.installedAgents` lists the installed ones) on two
surfaces:

- **Chat**: a structured agent session that Orca owns. Orca runs the
  agent, journals every item, and renders its own transcript, approval
  and question cards, queue and composer.
- **Terminal agent**: the agent CLI's own TUI inside a PTY pane kept by a
  daemon. Orca learns the state from agent hooks and an OSC sequence and
  mints an Orca session id only after the first hook report.

Sessions belong to a workspace: a Git worktree of a registered project,
or a folder workspace.

### Stores (read-only sources)

Under `~/Library/Application Support/orca/`:

| Store | Content |
|---|---|
| `agent-session-domain.db` (SQLite, WAL) | Chat sessions. `agent_session_records(session_id, record_json, adopted_native_id)`; `journal_items(session_id, epoch, item_id, ordinal, sequence, kind, message_role, turn_id, lifecycle_state, payload_json, hidden, …)`; `journal_chat_state`; `journal_queue_cards`; `journal_submission_attempts`; `journal_send_receipts`; `agent_session_command_receipts(operation_id, session_id, caller_key, method, status, result_json, …)` |
| `agent-identities.db` | Links from a terminal agent's provider session to an Orca session id |
| `orca-runtime.json` | The running instance: `runtimeId`, `pid`, `transports[{kind:"unix", endpoint}]`, `authToken`, `startedAt` |
| `agent-model-catalog.db`, `orchestration.db`, `last-status.db` | Model lists, inter-agent messages, last hook status |

A session record (schema version 2) carries `sessionId` (a UUID),
`location{executionHostId, workspaceId, workspaceKind}`, `provider`,
`options{model, effort}`, `permissionMode`, `createdAt`, `updatedAt`,
`providerHandleChain[]` (the agent's own session or thread id),
`lease{claimStatus, ownerProcess, deathEvidence, …}`, `conversationName`,
`lastTurn{state, outcome, prompt, reply, at}` and `sleptAt`.

The stores answer "which chats exist, what they said and how the last
turn ended" while the app is closed. They cannot answer "is a turn
running now" or "is an approval still pending" with certainty: a lease
that still says `live` after a crash looks the same as a running one.
Those states need the live interface.

### Interfaces Orca offers

1. **The `orca` CLI** (bundled, documented by `orca agent-context --json`
   and a bundled skill; 419 commands, `--json` output). This is the
   interface Orca documents for outside callers. It covers
   `agent list/show/read/launch`, `terminal list/read/send/wait/stop`,
   `worktree` and `orchestration send`. It has no command for cancelling
   a chat turn, answering an approval or a question, or editing a chat
   queue.
2. **The runtime RPC** the CLI itself speaks: newline-delimited JSON over
   a `0600` Unix socket named in `orca-runtime.json`. Request
   `{id, authToken, method, params}`; reply
   `{id, ok:true, result, _meta:{runtimeId}}` or
   `{id, ok:false, error:{code, message, data}}`. One reply per request
   on this transport, so the streaming `agentSession.subscribe*` methods
   are not usable here and a reader polls. `status.get` returns a
   protocol version (3, minimum compatible 2) and capability strings
   such as `agent.launch.v2` and `agent-session.*`. The `agentSession.*`
   family is what Orca's own window uses and covers every operation in
   the table below. **Orca does not document this RPC as a public
   interface.**
3. **Agent hooks** (a loopback HTTP endpoint with a per-launch token) are
   for the agents Orca launches. An outside controller must not post to
   them.
4. **Accessibility**. The window is one `AXWebArea` titled `Orca` whose
   URL is the bundled `app.asar` renderer page; it carries no session id.
   Only the empty home state could be recorded
   (`muster-agent/tests/fixtures/ax/orca-home-empty.dump`).

### The mutation contract of `agentSession.*`

Every mutation carries
`envelope{sessionId, clientOperationId, expectedRuntimeFence, payloadFingerprint}`.
The fingerprint is SHA-256 over canonical JSON (sorted keys, no
whitespace) of `{method, sessionId, fields}` and the host verifies it.
The host keeps a command ledger keyed by caller and operation id, so a
repeated operation id returns the first result instead of acting twice;
it refuses ids more than five minutes ahead or a day old. Approval and
question answers name `itemId` and `expectedRevision`, and the host
refuses a stale revision (`agent_session_item_revision_stale`) or an
item someone else answered (`agent_session_already_resolved`). This is
the contract `AGENT_CONTROL_DESIGN.md` asks an app interface to have:
operation id, request digest, expected revision, and a queryable
original result.

## Decision

### 1. Identity

| Item | Value |
|---|---|
| Provider id | `orca-ide` |
| Authorization scope | `agents:orca-ide`; a grant of `agents:orca` (CLI sessions) never covers it, and the reverse |
| Display name | `Orca` (`agent_label = "Orca"`); the registry holds it, shells do not hard-code it |
| Bundle id, team | `com.stablyai.orca`, `6CX3WHS9HZ` |
| Session id | Orca's session UUID, unprefixed, like every App session; the provider comes from the catalog. Muster never emits or accepts `orca:<uuid>` for these |
| Chat mode | None (`chat = false`). Orca's "chat" is an agent session with a workspace, which is Muster's Code mode |
| Session's agent | The record's `provider` (claude, codex, …) is shown as session detail, not as the Muster provider |

`orca-ide` is chosen over `orca-app` because "app" already means the
App session domain in this repository, and over `stably-orca` because
other provider ids name the product, not the vendor. The main session
owns the final choice; nothing else in this ADR depends on the spelling.

### 2. Scope of the first implementation

Chat sessions are in scope for every operation. Terminal agents are not
implemented: section 15 is their design. Their approvals and questions
live inside the agent's own TUI, and Orca exposes no structured answer
for them. Bot group rooms (`bot-group-…`
session ids) and sessions that never started are left out of the catalog.
A sub-agent's rows are left out of its session's transcript and shown as
that sub-agent's own read-only history (section 13). A user-role message
that no person typed (it carries `from` or `origin`, for example an
automation run) stays in the transcript as a system row, so the turn it
started is not left without a cause.

### 3. Session source

A driver module `muster-agent/src/orca_ide.rs` implements `AppDriver`:

- `default_home`: `~/Library/Application Support/orca`. `watch_roots`:
  that directory (the database, its `-wal`, and `orca-runtime.json`).
- `scan`: open `agent-session-domain.db` read-only (`mode=ro`,
  `query_only`, never `immutable`, never a checkpoint), read
  `agent_session_records`, and produce one discovered session per
  record: id, title (`conversationName`), workspace path from
  `location.workspaceId`, agent, created and updated times, last-turn
  outcome. The CatDesk source is the precedent for reading an app's
  SQLite store.
- `open`: a viewer over `journal_items` for one session, ordered by
  `(epoch, sequence)`, deduplicated by `itemId` and `revision`, mapped
  to Muster's history items (message, tool call and result, diff,
  approval, question, status, turn boundary). Hidden rows, sub-agent
  rows and reasoning or lifecycle status rows are filtered as Orca's own
  window filters them. A sub-agent's rows are read by a viewer of their
  own (section 13).
- `observe_runtime`: when `orca-runtime.json` names a live, verified
  instance (section 5), poll `agent.list` and, for open sessions,
  `agentSession.history` with the `(epoch, sequence)` cursor, to learn
  running, waiting-for-approval and waiting-for-answer states and to
  list terminal agents, which have no row in the session database.

State mapping: a chat is **running**, **waiting for approval** or
**waiting for an answer** only on live evidence; **idle**, **closed**,
**failed** and **interrupted** come from `lastTurn` and the lease in the
record; anything else is **unknown**. A live lease without a live
runtime is unknown, not running.

### 4. Capability list

Route names: **RPC** is Orca's runtime RPC (section 5); **source** is the
read-only store; **Rust** is Muster's own workspace service. No
capability uses accessibility. Identity binding for every RPC row is
section 5 plus the session UUID in the envelope. The Device column records the part of each operation observed on a real
Mac. A dash means no result is recorded in that column.

| Group | Operation | Chat | Terminal agent | Completion evidence | Impl. | Fixture / unit | Device |
|---|---|---|---|---|---|---|---|
| Session catalog | list, watch | source, merged with RPC `agent.list` | RPC `agent.list` (open panes only) | rows read | – | – | – |
| | open in the app | RPC `agentSession.reveal` | unsupported: no reveal for a pane was found | reply `ok` | – | – | – |
| | create | RPC `agent.launch` with `surface:"chat"`, an existing workspace target and Orca's default agent (section 11) | not offered (a remote caller should not start a TUI it cannot answer) | `outcome.sessionId` and `prompt.outcome = journaled`; an ambiguous result is queried with `agent.launchReplay` under the same operation id, never retried under a new one | chat creation | creation and replay | chat creation returned `Applied` |
| | project association | source: `location.workspaceId` to a path | RPC row's `worktreeId` | – | – | – | – |
| | sub-agents | read-only: the rows attributed to one producer (`producer_agent_id`) are a hidden child session of the chat | unsupported | – | – | – | – |
| History and output | paging, updates, tool calls, diffs | source `journal_items`; RPC `agentSession.history` (`before`/`after`, limit 200) while live | RPC `agent.read` (last 100 entries, lossy; marked partial) | item id and revision | chat history | journal projection | readback of initial and follow-up turns |
| | usage | unsupported until a persisted usage field is confirmed | unsupported | – | – | – | – |
| Lifecycle | running, waiting, idle, unknown, exited | section 3 state mapping | `agent.list` `state` | – | – | – | – |
| | close | RPC `agentSession.close` (stops the runtime, keeps the record) | RPC `terminal.stop` | lease `released` in a later read | – | – | – |
| | delete, archive | delete is not exposed: it is permanent. Orca has no archive; Muster's own archive hides a chat in Muster only (section 13) | not exposed | – | – | – | – |
| | rename | RPC `agentSession.rename` | unsupported | `conversationName` in a later read | – | – | – |
| Send | text | RPC `agentSession.send`, `delivery:"queue-if-active"` | RPC `terminal.send` | chat: `agentSession.sendRecorded{clientMessageId}` is true, then the user item appears in the journal; turn completion is a separate observation. Terminal: not implemented; the prompt receipt of section 15 | chat send | send and queue | one follow-up returned `Applied` |
| | queue while a turn runs | same call; the reply says queued | unsupported | queued item id in `history.queuedMessages` | – | – | – |
| | steer | RPC `agentSession.send` without `delivery`, only when the caller asked for steer and the agent declares `steering` | unsupported | as text | – | – | – |
| Queue | list | RPC `history.queuedMessages`; source `journal_queue_cards` when closed | unsupported | – | – | – | – |
| | send now, delete, edit, move, resume | RPC `agentSession.queuedMessageSend/Delete/Update/Move`, `queuedMessagesResume`, by queued-message id | unsupported | the item leaves or changes in the next `queuedMessages` read | – | – | – |
| Interrupt | cancel a turn | RPC `agentSession.cancel{turnId}`; the turn id is the one Muster last read, so a newer turn is not hit | RPC `terminal.send` of the interrupt key | reply `cancelled` is "accepted"; "stopped" is the turn item reaching a settled state | – | – | – |
| Approval | read options, choose | RPC `agentSession.respondToApproval{itemId, expectedRevision, optionId}`; only the option ids the item lists | unsupported (TUI prompt; shown as "waiting in Orca") | item `resolution.state = resolved`; stale revision and already-resolved are reported as such, not as failure to deliver | – | – | – |
| Questions | single, multiple, free text, multi-question, submit | RPC `agentSession.respondToQuestion{itemId, expectedRevision, answers[{questionId, optionIds, other}]}` | unsupported | as approval | – | – | – |
| Input assistance | completions, suggestions | unsupported in phase B: the skill and file suggestion methods' result shapes are unconfirmed | unsupported | – | – | – | – |
| | compact, clear | RPC `agentSession.conversationCommand`, compact only, when the agent declares `compact`; clear is not exposed | unsupported | a compaction status item | – | – | – |
| Attachments | file-reference | text path in the prompt (no separate capability claimed) | same | – | – | – | – |
| | structured-image | RPC `agentSessionAttachment.uploadStart/Append/Commit` then an `image-ref` block, when the agent declares `imagePrompts`; 50 MiB per file, 384 KiB chunks | unsupported | the user item lists the image | – | – | – |
| | native-attachment | unsupported: Orca has no non-image attachment | unsupported | – | – | – | – |
| Settings and modes | read options | RPC `agentSession.options`, `agentSession.modelCatalog` | unsupported | – | – | – | – |
| | set model, effort, permission mode, plan mode | RPC `agentSession.setOption{key, value}`; exact model and effort keys are read from `options` at run time | unsupported | the value in a later `options` read | – | – | – |
| | Chat/Code switch | not applicable | not applicable | – | – | – | – |
| Workspace | files, Git history, diffs | Rust, on the workspace path from the record | Rust | – | – | – | – |
| Operation recovery | status query, late receipt, explicit resend | Muster's ledger records the Orca `clientOperationId`; a retry reuses it and Orca's ledger returns the first result; `sendRecorded` answers an unknown send | terminal send is not implemented. Its receipt and the rule that an unknown outcome is never resent are in section 15 | – | send status | same-id lookup | same-id status returned `Applied` |
| Safety and diagnostics | authorization | `agents:orca-ide`, checked in Rust before any route | same | – | – | – | – |
| | lock screen | the RPC needs no desktop turn; whether a locked Mac may be controlled stays the owner's Locked Use decision and is not relaxed by this route | same | – | – | – | – |
| | version gate | `status.get`: protocol version in `[2, 3]` and the needed capability string, else that capability is unsupported with the reason "this Orca version is not verified" | same | – | – | – | – |

**Remote creation: yes.** Orca can create a chat session from a remote
request, in an existing workspace, through `agent.launch`. The new-session
picker therefore has to show "Orca" and, within it, the agent to launch.
Creating a workspace or adding a project remotely is not offered.

Messages sent this way are attributed by Orca to an agent caller
(`typedBy.by = "agent"`), not to the person at the keyboard. No way to
change that for a local caller was found.

### 5. The control route and its identity binding

Muster speaks Orca's runtime RPC directly from Rust: a small client
(`muster-agent/src/orca_ide/rpc.rs`) that connects to the Unix socket,
writes one JSON line and reads one. No Node process and no `orca` binary
are spawned. Only an allowlist of methods from the table above can be
sent; the client has no generic "call this method" entry reachable from
an RPC peer.

Before any request, and again after a reconnect:

1. `orca-runtime.json` is owned by the current user and not writable by
   others, and its socket path is inside the Orca data directory.
2. The socket's peer process id equals the `pid` in the file, and that
   process is a GUI app whose code signature satisfies
   `identifier "com.stablyai.orca"` with team `6CX3WHS9HZ`
   (`Platform::signed_app_child`'s check, generalised to a bundle the
   profile names).
3. `status.get` answers with the same `runtimeId` and an accepted
   protocol version.

A session is bound by its UUID plus `runtimeId`. A changed `runtimeId`
(the app restarted) drops every live binding; history stays readable.

**The token needs the owner's explicit approval.** The RPC requires
`authToken` from `orca-runtime.json`. The file is the user's own, mode
`0600`, and the bundled CLI reads it the same way, but it is a
credential of another app. The design reads it at connect time, keeps it
in memory only, never logs it, never sends it off the Mac, and never
copies it into Muster's store. If the owner declines, every RPC row
above becomes unsupported and Orca is a read-only provider.

**Route variant.** This route is neither accessibility nor a Muster
plug-in inside the app. It behaves like `Plugin` for scheduling (no
desktop turn, no accessibility permission, app must be running). The
request to the provider-architecture session is either a `Route::AppRpc`
variant or a statement that `Plugin` means "app-owned local interface";
the Orca branch does not add the variant itself.

### 6. Profile

`profiles/orca-ide.toml`, in the schema of `docs/APP_PROFILES.md`:

```toml
[app]
provider = "orca-ide"
executable = "Orca.app/Contents/MacOS/Orca"
source = "sqlite"
lock = "Orca"

[capabilities]
send = false
respond = false
interrupt = false
files = false

[runtime]
descriptor = "orca-runtime.json"
questions = false
queue = false
```

`[runtime]` is a table of its own, not DeepSeek Harness's `[plugin]`:
nothing of Muster's runs inside Orca, there is no socket path or protocol
number to record, and the rules of `[plugin]` stay as they are. It names
the descriptor file under the app's home. A profile has at most one of
`[controls]`, `[plugin]` and `[runtime]`; `questions` and `queue` are
declared inside `[runtime]`; the generated `App` carries
`runtime: Option<&'static Runtime>`. An app with `[plugin]` or `[runtime]`
is on `Route::Plugin`, which now reads "a local interface the app serves".

Bundle id and signing team are in `muster_core::apps::ORCA_IDE`, as for
every app. The profile has no key for a minimum version, creation or
attachments: the version gate is the runtime's protocol range and
capability strings (section 5), creation is the driver's `creation_rank`,
and attachments have no profile key in any app.

Each capability is declared only in the commit that carries it out, so the
values above are false until the controller lands. Per-session narrowing (a
terminal agent, an unverified Orca version) is applied by the driver on top
of the profile.

### 7. Accessibility selectors

None are used for control. The fixture records what identifies the app
and its empty state, as evidence and for a future read-only check:

| Anchor | Selector |
|---|---|
| App window | `AXWebArea` with title `Orca` and a URL ending in `app.asar/out/renderer/index.htm…` |
| Root | `AXGroup id="root"` |
| Workspace list | `AXGroup id="workspace-list-region"` |
| Entry points | `AXButton desc="New workspace"`, `AXButton desc="Agents"`, `AXButton desc="Settings"` |
| Empty state | `AXStaticText value="No workspaces found"` |

Gaps, not recordable without operating the app: a workspace with
sessions, an open chat, a running turn, an approval card, a question
card, the queue, the composer and the model picker.

### 8. What `AppDriver` and the engine cannot express today

Requests to the provider-architecture session:

1. A control route for an app-owned local interface (section 5), and a
   driver method that returns the controller for it, as DeepSeek's
   plug-in controller is returned today.
2. A driver-owned live link with a refresh loop: connect, verify,
   poll, drop on `runtimeId` change. DeepSeek's `refresh` is the
   precedent; `observe_runtime` may be enough if it can hold state and
   be driven on a timer.
3. Per-session capability narrowing: the set depends on the surface
   (chat or terminal), the agent's declared capabilities and the Orca
   version, not only on the profile.
4. Operations addressed by app-given ids: queue actions by
   queued-message id; approval and question answers by `itemId` and
   `expectedRevision`; interrupt by `turnId`.
5. Create through the driver, with a workspace and an agent chosen from
   lists the driver supplies.
6. Options through the driver: read the model, effort and permission
   lists and set one.
7. A provider display label reachable by clients for the create picker
   (the main session decides on the `app.proto` field).
8. `AgentConfig::home("orca-ide")` through the new `homes` map.

Requests to the accessibility session: none for control. If a read-only
"Orca is showing session X" check is wanted later, it needs the missing
recordings first.

### 9. Files the implementation touches

- `muster-core/src/apps.rs`: one `DesktopApp` constant and its registry
  entry.
- `muster-agent/profiles/orca-ide.toml`.
- `muster-agent/src/orca_ide.rs` and `orca_ide/{store,journal,rpc,control}.rs`,
  and one line in `provider/drivers.rs`.
- `muster-agent/tests/fixtures/orca-ide/` (a synthetic database built by
  the test from SQL text, synthetic RPC transcripts) and the
  capability-matrix row.
- This ADR and the accessibility fixture.

No edit to `service/*`, `musterd::handler` or `muster-app-core` is
planned. Anything from section 8 that turns out to need one is raised
with the main session first. The registry entry and the profile are
added only after the registry and `Provider` handle have merged into the
integration branch.

### 10. Checkpoint decisions

The main session reviewed sections 1 to 9 and decided:

1. **Identity.** Provider id `orca-ide`, scope `agents:orca-ide`, display
   name `Orca`.
   A newly joined device is offered `agents:orca-ide` by default, as it
   is every other app's scope (ADR 0073 did the same for
   `agents:deepseek`). The scope does not turn the control route on:
   that stays behind the Mac owner's switch of point 2.
2. **Control route.** Orca's runtime RPC, no accessibility. Reading the
   instance's local credential needs the owner's explicit agreement.
   Until it is given, the client and its unit tests exist, and nothing in
   Muster sends a request to a real Orca instance. The route has one
   switch, off by default (`rpc::Config::enabled`); while it is off the
   runtime file is not read. If the owner declines, every RPC row of
   section 4 is unsupported and Orca is a read-only provider. The store
   readers do not depend on the switch.
3. **Route variant.** The provider architecture adds one `Route` variant
   meaning "an interface the app itself offers locally", shared with the
   DeepSeek plugin; the driver returns the controller. This ADR adds no
   variant.
4. **Display name and creation.** The display name comes from the
   `muster_core::apps` registry, with no protocol field. Whether the
   existing creation request can name an Orca workspace and agent is
   checked before any protocol change is proposed (see Verification).
5. **Platforms.** macOS only in the first version. The code compiles on
   every target; elsewhere the route reports itself unavailable. Peer
   process and code-signature checks are `muster-platform` code
   (`macos::codesign`, `macos::local_socket`); `muster-agent` asks them of
   the one host interface every app link uses (`app_link::Host`: `verify`,
   `private_file`, `socket_peer`). The runtime file is then opened once,
   without following a link, and the open handle is checked again (regular
   file, owned by this user, no access for anyone else) before its content
   is read, so the path cannot be exchanged between the check and the
   read. What remains is a file the same user rewrites after the check:
   that is Orca's own right, and a process running as the user can read
   the credential anyway. The socket's peer must be the pid the file
   names and must satisfy Orca's signing requirement before anything is
   written.
   The host repeats the signature and launch-time check on every
   refresh of the link (every two seconds). A controller call between two
   refreshes is checked inside `muster-agent` instead: the socket's peer
   must be the pid of the launch the last refresh verified, and the
   signature is not asked again. A refresh that finds the process ended,
   or no longer satisfying the requirement, drops the link, and every
   later call is refused before it writes. The residual window is
   therefore one refresh period, in which a process that took over the
   same pid and the same socket would be written to; taking the pid
   needs the verified process to end first, which the next refresh sees.
6. **Order of work.** B1: the store reader, the history projection and
   the RPC client, each with unit tests, none of it wired. B2, after the
   `AppDriver` and capability steps of ADR 0341 merge: the registry
   entry, `orca-ide.toml`, the driver, the host's two socket answers and
   the capability-matrix row.
7. **Scope.** As section 2. Usage, input assistance and delete are not
   built; archive was added later as Muster's own (section 13).
8. **Store reads.** `mode=ro` and `query_only`, no checkpoint, no
   transaction held across calls, and a store version above the verified
   one is refused.
9. **Device acceptance** of the writing operations uses a scratch
   workspace and is arranged by the main session with the owner.

### 11. Creation in B2: Orca's default agent

The creation request has no agent field, and B2 adds none. The Mac:

1. resolves `directory` with `worktree.show` (`path:` selector, folder
   workspaces included). A directory that is not an Orca workspace
   refuses the creation; nothing is created or added to Orca.
2. reads `preflight.installedAgents` for that workspace and takes the
   agent Orca itself would start with none chosen. Orca has a default:
   the setting `defaultTuiAgent`. If it names an installed agent that is
   not turned off, that agent is used. Otherwise Orca takes the first
   installed, enabled agent in its fixed catalog order (`claude` first,
   then `claude-agent-teams`, `openclaude`, `codex`, …). The value
   `blank` means "start no agent"; Muster then refuses the creation with
   that reason, as it does when no agent is installed.
3. sends `agent.launch` with `surface: "chat"`, `presentation:
   "background"`, the first message, and an operation id recorded in
   Muster's ledger before the request is written. A default agent that
   has no chat is refused by Orca before anything is created, and Muster
   reports that refusal; it does not fall back to another agent or to a
   terminal.
4. reads the result: the session id, and whether the first message was
   journaled. An ambiguous result repeats the same request (as
   `agent.launchReplay` where the host requires it), never a new one.

`model` and `effort` of the request are not applied in B2: the option
keys are unconfirmed, and a request that names either is refused rather
than created with a different model than asked.

In the daemon (`musterd::native_create`):

- The scheduler and Locked Use never create through a local interface;
  the refusal names the app from the registry.
- A direct request is well formed for every provider on `Route::Plugin`.
  Which interface creates is decided by the concrete type of the link the
  app's driver built (`deepseek_app::Link`, `orca_ide::live::Bridge`); a
  link of another type creates nothing.
- Orca's path asks nothing of Orca and writes no ledger entry until the
  link shows a verified launch, so "Orca is not running" and "control is
  turned off" stay retryable. The Mac must be unlocked, and the app's
  bundle id must be in the target's local allowlist, as for every app.
- The launch's own answer is the receipt. `journaled` completes the
  operation with the session Orca named. `not-delivered` and an answer
  that is lost twice are unknown outcomes that name the chat when it is
  known: something was created, so the creation is never asked for again.
  `unconfirmed` waits for the first message to show in that session's
  journal, then is an unknown outcome too.
- Orca is not in `route::creatable()` in B2, so no client lists it; the
  listing and the agent choice are section 12.

### 12. Proposal (B3, not implemented): choosing the agent and listing choices

This changes the wire protocol and all four native clients. It is a
proposal for the main session to decide after B2 merges.

**Request field.** `AgentNativeCreateRequest` gains

```proto
// The agent to start inside an app that hosts several (Orca). Empty
// means the app's own default. An app with a single agent refuses a
// non-empty value it does not recognise.
string agent = 7;
```

The Mac's side of this exists since B2 (`Bridge::create_as`,
`Bridge::agents`); what is proposed here is the wire and the clients.
The list of an Orca's workspaces has no confirmed request yet, so the
first version of the read may leave `workspaces` empty and keep the
directory field.

**Listing the choices.** A new read, answered on the Mac that would
create the session:

```proto
message AgentNativeCreateChoicesRequest {
  string provider = 1;
  // Optional: narrows agents to those installed for this workspace.
  string directory = 2;
}
message AgentNativeCreateChoices {
  string provider = 1;
  message Agent {
    string id = 1;            // "claude"
    string name = 2;          // the app's display name
    bool is_default = 3;      // what an empty `agent` would start
  }
  repeated Agent agents = 2;
  message Workspace {
    string directory = 1;     // absolute path on that Mac
    string name = 2;
  }
  // Workspaces the app already knows; creation is offered only in these.
  repeated Workspace workspaces = 3;
  // True when `directory` may be any path (Claude, Codex); false when it
  // must be one of `workspaces` (Orca).
  bool free_directory = 4;
  // Why nothing can be created now (app not running, route turned off).
  string unavailable = 5;
}
```

Service name `agent.native_create.choices.v1`, advertised by a Mac that
answers it. Authorization is the provider's Agent control scope, the same
as creation. For Orca the agents come from `preflight.installedAgents`
(minus the disabled ones) and the workspaces from Orca's workspace list;
for Claude and Codex the answer is one implicit agent, no workspace list
and `free_directory = true`, so one picker serves every provider.

**View model.** `app::NativeCreate` gains `agent`; the creation form's
state gains the choices of the selected Mac and provider, loaded when
either changes. The shared core decides what is shown; the native clients
render an agent row only when more than one agent is listed, and a
workspace list instead of the directory field when `free_directory` is
false.

**Defaults on each client** (Apple, Windows, Android, HarmonyOS): no
agent row and the directory field as today until choices arrive; with
choices, the default agent preselected. A client that never asks for
choices keeps working: it sends an empty `agent` and a typed directory,
which is exactly B2.

**Compatibility.**

- Old client, new Mac: `agent` is absent, so the Mac starts the default
  agent (B2 behaviour). No break.
- New client, old Mac: the Mac does not advertise the service, so the
  client shows no agent row and sends no `agent`. A client must not send
  a non-empty `agent` to a Mac without the service, because an old Mac
  would ignore the field and start a different agent than the one shown.
- The field number and the two messages are additive; no existing field
  changes meaning.

Not proposed: creating an Orca workspace or adding a project remotely,
and choosing model or effort for an Orca chat (until the option keys are
confirmed).

**Three more surfaces, to decide with the above.** None is implemented.
Each names what Orca offers (from the 1.4.278 bundle, not from a running
instance), the field or request it needs, and which clients change.

1. **Permission mode and plan mode.**
   - Orca: `agentSession.setOption{key, value}` with the keys
     `permissionMode` (per agent; for Claude Code `ask`, `accept-edits`,
     `auto`, `full-access`) and `interactionMode` (`default`, `plan`;
     applied to the next turn). `agentSession.options` lists each as a
     descriptor with its choices, its current value and `settable`.
   - Wire: `AgentChatOptions` gains `repeated Mode modes`, where `Mode`
     is `{string id; string label; repeated AgentChatOption choices;
     string note}`; `AgentChatSetOptionsRequest` gains
     `map<string, string> modes` (descriptor id to choice name). Both
     additive. The daemon passes only ids and values it has just read
     from `options`.
   - Engine: the choices request carries a model and an effort only; it
     gains the same list. No change to `Controller`'s signature is
     needed if the list travels inside the existing options value; that
     is to be checked with the main session before any code.
   - Clients: all four (Apple, Windows, Android, HarmonyOS) render one
     more picker per mode in the options sheet, from the shared view
     model. An old client ignores the field; a new client shows nothing
     for a Mac that sends none.
   - To decide: whether a remote client may raise the permission mode
     (to `full-access`) at all, or only lower it. The proposal is to
     list every choice but refuse a raise from a locked Mac.
2. **Orca's image attachments.**
   - Orca: a send's `blocks` may hold `{type: "image-ref", path}` when
     the agent declares `imagePrompts`; at most 20 images and 64 MiB a
     message. A controller on the same Mac may give a local absolute
     path; the `agentSessionAttachment.upload*` requests exist for
     remote clients.
   - Wire: nothing. `AgentAttachment` already carries the bytes and the
     media type, and the daemon already stores the file on the Mac.
   - Engine: today every provider gets the stored paths appended to the
     prompt text. The driver's send would instead receive the stored
     attachments and decide: for Orca, an image becomes an `image-ref`
     block and anything else stays a path in the text. That changes the
     send surface between the engine and a driver, so it goes to the
     main session first.
   - Clients: none change.
   - To confirm on a running instance: that a path outside Orca's own
     attachment directory is accepted; if not, the upload requests are
     used and the 384 KiB chunking applies.
3. **Opening the chat in Orca.**
   - Orca: `agentSession.reveal` (capability `agent-session.reveal.v1`);
     its parameters are not confirmed.
   - Wire: the protocol has no request that only shows a session in its
     app. A new `AgentRevealRequest{string session; string op_id}`,
     service `agent.reveal.v1`, advertised by a Mac that answers it,
     under the provider's Agent control scope and the owner's switch.
     Refused on a locked Mac: it changes what the screen shows and
     nobody is there to see it.
   - Engine: one more `Controller` request, or a method on the bridge
     beside `create`; to be chosen with the main session.
   - Clients: one menu item on a session row, on all four, shown only
     for a Mac that advertises the service.
   - The least useful of the three; it can be dropped without loss to
     the others.

### 13. Operation coverage

What "all agent operations" comes to for an Orca chat session: every
operation Muster offers on an agent session, and where Orca stands on it.
The words used:

- **Read**: done, from Orca's store, with the owner's switch on or off.
- **Switch**: done, through the control route, only while the owner's
  switch is on (section 14). Scripted socket and store tests cover this
  route. The Device column in section 4 identifies the operations also
  observed on an acceptance Mac.
- **Open**: possible with Orca 1.4.278 and not done.
- **No**: not possible with Orca 1.4.278, or not a thing Orca has.
- **Blocked**: waits for a decision named in the row.

Reading and listing:

| Operation | Status | How, or why not |
|---|---|---|
| List sessions, watch for changes | Read | `agent_session_records`; `agent.list`, `agent.watch` |
| History, earlier pages, live updates | Read | The chat's journal; works while Orca is closed |
| State: idle, running, waiting | Read, finer under Switch | From the record alone; the turn and its prompts while the link is on |
| Prompt cards shown to clients | Switch | Read from the store, shown only while a controller is attached |
| Queued-message rows | Read | Listed from the store; their two actions are Switch |
| Sub-agent rows under a parent | Read | A hidden, read-only child per sub-agent, from the journal rows Orca attributes to it; see below |
| Usage (tokens, cost) | No | No persisted usage field was found in the store |
| Terminal agents (Orca's terminal panes) | Open | Not chat sessions: listing and reading need the control route (`agent.list`, `agent.read`), so they would be Switch. Designed in section 15 |

Driving a chat:

| Operation | Status | How, or why not |
|---|---|---|
| Send text | Switch | `agentSession.send`, queued by Orca while a turn runs |
| Send status, lookup of an unknown send | Switch | `sendRecorded`; unknown stays unknown, never resent |
| Attachments on a send | Switch, as paths | The daemon stores the files and adds their paths to the prompt text, as for every provider; the agent reads them on that Mac. Orca's own image attachments: Open |
| Approval | Switch | `agentSession.respond` with the option id Orca listed |
| Question cards | Switch | The same request, with answers |
| Interrupt | Switch | `agentSession.cancel` on the turn last read |
| Queue: send now, delete | Switch | `queuedMessageSend`, `queuedMessageDelete` |
| Queue: edit, reorder, resume a paused queue | No | Orca's results for edit and move confirm nothing, and the engine has no row for a paused queue |
| Model and effort | Switch | `agentSession.options`, `setOption` |
| Permission mode, plan mode | Open | Orca sets them with `setOption`, like the model; the engine's choices request and the clients carry a model and an effort only |
| Slash-command and file completion | No | A window feature of Claude and Codex; Orca's result shapes are unconfirmed and clients offer it for those two only |
| Compact | No | As completion |
| Sending on a locked Mac | Switch | Through Locked Use, as for every app session. The Mac is unlocked for it although Orca does not need its window: Open, to skip the unlock for an app with a local interface |
| Scheduled and dispatched sends | Switch | The scheduler's jobs take the same path as a send. Its preflight asks that Accessibility is granted to the daemon only for an app driven through its windows, so not for Orca; the allowlist entry and the Locked Use setting are asked as for any app. Dispatch sends only to sessions it created, and it cannot create Orca's |

Creating and organising:

| Operation | Status | How, or why not |
|---|---|---|
| Create, Orca's default agent | Switch | `Bridge::create`: a direct request to an unlocked Mac |
| Create with a chosen agent; list the agents | Blocked | Done in the link (`create_as`, `agents`). No request carries an agent: section 12's protocol change waits for the owner |
| Orca in the new-session picker | Blocked | `creation_rank` stays none until the same decision: the list is the same for every Mac and cannot say one Mac's switch is off |
| Create with a model or an effort | No | Refused by name; they are set on the chat afterwards |
| Create from the scheduler, dispatch or Locked Use | No | Refused by name: creation is a direct request to an unlocked Mac |
| Pin, move, sections | No | Orca's sidebar has none of them |
| Archive | Read | Orca has no archive; Muster keeps its own (ADR 0212), which hides the chat in Muster only. See below |
| Rename, delete | No | Muster has no such request for any app; Orca's delete is permanent |
| Open the chat in Orca's window | Open | Orca has `agentSession.reveal`; Muster has no such request for any app |

Around the session:

| Operation | Status | How, or why not |
|---|---|---|
| Files and Git of the working directory | Read | Read by the daemon from the session's directory, with the switch on or off (`route::APART_FROM_CONTROL`). A session whose record gives no directory (a folder workspace without a launch directory) has no tab in the clients, and the daemon answers "the session has no working directory" |
| Terminal in the working directory | Read | Not the app's: a Muster terminal in the session's directory, offered where the record gives one. For a session without a directory the daemon refuses to start or restart one ("Session working directory is missing or unavailable") and nothing is created |
| Chat mode (list, open) | No | Orca has no chat mode beside its agent sessions |
| Side chat | No | Forks a Claude Code or Codex CLI session; an Orca chat is neither |
| Inspect the window, question diagnostics | No | Accessibility tools; Orca is never read through Accessibility (decision 10.2). The owner's own diagnostics follow the same rule; see section 14 |
| The look after a failed send (vision) | No | As inspect; a send's outcome comes from Orca's record |
| Cloud sessions | No | Orca has none |

What "Open" would take, in the order proposed:

1. **Files and Git.** Done: see the row above.
2. **Sub-agent rows**, read-only, from the store. Done. Orca keeps no
   session for a sub-agent: its rows are in the parent's journal, each
   with the producer's id in `journal_items.producer_agent_id`. Every
   producer with a visible row in the current epoch of a listed chat
   becomes one catalog row, `orca-subagent:<session>:<sub-agent>`, hidden,
   read-only, with the chat as its parent and relation `subagent`, so the
   clients' existing Subagents section lists it and opens its history. The
   history is the producer's visible rows in journal order, read and
   re-checked like the chat's own (count and revision sum). The chat's
   own history is unchanged. A child has no controller, no prompt cards
   and no queue; its title is `Subagent <id>`, its directory is the
   parent's, and its state is unknown, because the record says nothing
   about a sub-agent's work. A producer id that is not plain (letters,
   digits, `-`, `_`, `.`, at most 128 bytes) gets no row. The row shapes
   are from the 1.4.278 bundle and schema only; no store with sub-agent
   rows has been read (see "To confirm on a running instance").
3. **Muster's own archive** for Orca's sessions. Done. A listed chat is
   offered Archive, and the request is kept in Muster's own archive file
   (ADR 0212): nothing is written to Orca's store and nothing is asked
   of its runtime, so it needs neither the owner's switch, Accessibility
   nor Locked Use, and the chat stays as it was in Orca's own window.
   The chat leaves Muster's list until the `updatedAt` of its record is
   later than the archive, when it is listed again; Muster has no
   unarchive of its own. A sub-agent's row is not offered it. A
   controller already attached to the chat is not detached by it, and a
   prompt the chat is waiting on stays in Orca.
4. **Sending on a locked Mac without unlocking it.** Open; a proposal,
   no code. Today a send to an Orca chat on a locked Mac takes the Locked
   Use path of every app session: the phone's signed authorization, the
   cover, the temporary unlock, the send, the relock. Orca's send is a
   request on a local socket and needs none of the last four. The
   proposal is that an operation on a provider whose route does not need
   Accessibility (`Route::of_app(provider).needs_accessibility()` is
   false: Orca and DeepSeek Harness) runs on a locked console without
   the cover, without the watchdog, without the temporary unlock and
   without waiting for the unlock and the relock to be observed. What
   still gates the send, unchanged: the provider's Agent control scope;
   the owner's switch for the control route (section 14); the owner's
   Locked Use setting on that Mac, so a Mac whose owner has not allowed
   control while locked still refuses; the signed, short-lived
   authorization bound to the request's hash, so a person still approves
   each operation from the phone; the operation ledger and the rule that
   an unknown outcome is not resent. Creation stays refused on a locked
   Mac (section 11). It is not decided here because it is shared with
   DeepSeek Harness, changes `LOCKED_USE.md`, and lets an agent work on
   a Mac whose screen never showed that anything was asked of it.
5. **Terminal agents.** Open; designed in section 15, no code.
6. **Permission and plan mode, Orca's image attachments, opening the
   chat in Orca.** Open; no code. What each needs is one list at the end
   of section 12, so the protocol is decided once.

Send, approval, question cards, interrupt, the queue's actions and the
model choices are implemented in `orca_ide::live` and tested against a
scripted peer. The profile declares them, and they hold on a Mac only
while its owner has the control route's switch on (section 14). The
switch is off unless the owner turns it on: until then an Orca chat is
listed and read, and every control request is refused by name. The live
acceptance run exercised a follow-up send and its status query. The
remaining runtime checks are listed under "To confirm on a running instance".

How the controller works:

- **State and prompts** come from the store, read again only when the
  store's file stamp changes, and only for chats whose record shows an
  unsettled turn or a live lease. A chat is waiting when an approval or
  question item is `pending`, running when its turn is unsettled under a
  live lease, and otherwise what the record alone supports.
- **An answer** names the item and the revision that was read
  (`orca-prompt:<item id>@<revision>` is the interaction id), and for an
  approval the id of the one option that carries the chosen label. A
  refusal for a stale revision or an already-answered prompt is reported
  as a conflict.
- **An interrupt** names the turn last read and is refused locally unless
  that turn is `running`.
- **A send** uses `delivery: "queue-if-active"`. On an Orca that does not
  offer its queue, a message is sent only to an idle chat, never into a
  running turn (it would steer it). The Orca operation id is the send
  time and the first sixteen bytes of SHA-256 over the session and
  Muster's operation id, so a daemon that restarted finds the id again in
  `agent_session_command_receipts` by its last thirty-two digits and asks
  `sendRecorded`. A reply that never came is asked about once; a send
  Orca does not confirm stays unconfirmed, blocks the chat's next send
  until it is confirmed or explicitly released, and is never written
  again.
- **The queue** is read from `journal_queue_cards` of the chat's current
  epoch (`waiting` and `returned` cards, in queue order) and shown as the
  engine's queued-message rows, built by `queue::QueuedMessage::held`. A
  row's id follows from the session, Orca's message id and the card's
  revision, so an edited message is another row and an action rendered
  for the old one finds nothing. A row offers "Send now" and "Delete"
  only while the control route's switch is on; the action reads the
  queue again and names Orca's message id in `queuedMessageSend` or
  `queuedMessageDelete`. A delete is done only on `deleted: true`. The
  engine refuses an action on a row whose text another row repeats; that
  rule comes from the desktop apps and is stricter than Orca needs.
- **Model and effort** are read from `agentSession.options` on every
  request (`orca_ide/options.rs`) and never cached: a choice is offered
  under Orca's label, or under its id where two labels are the same, and
  set with `agentSession.setOption` under the key `model` or `effort`
  with the id Orca listed. A name Orca did not list writes nothing. When
  both are asked for, the model is set first and the efforts are read
  again, since they belong to the model; if the effort then cannot be
  set, the answer says that the model was changed and the effort was
  not; where the effort's own outcome is unknown, it stays unknown and
  still names the model. Only a failure of the first read says that
  nothing was changed: a read that fails after a change says what was
  changed. An answer whose shape this build does not read offers
  nothing, and so does one in which two choices share an id or, after
  shared labels gave way to ids, a name.
  The daemon's chat-options request asks for Accessibility and an
  unlocked desktop and opens the app's window only for an app driven
  through its windows; for a session on `Route::Plugin` it asks the
  controller directly, under the provider's queue.
- **A chosen agent.** `Bridge::create_as` starts the chat under a named
  agent only when `preflight.installedAgents` lists it for the workspace
  and it is not turned off; otherwise nothing is created, and no other
  agent is started in its place. It may name an agent where Orca's own
  setting is "start no agent". `Bridge::agents` is the read a picker
  needs: the offered agents in Orca's order, with the one a creation
  without a choice would start. Nothing calls either with a choice yet:
  the creation request has no agent field (section 12).
- **Listing Orca for creation** is the driver's `creation_rank`, which
  stays none. The list of creatable apps is the same on every client and
  for every Mac; it cannot say that one Mac's Orca control route is on.
  Orca joins it when section 12's choices read can say, per Mac, why
  nothing can be created there.
- **Between two reads of the link** a controller's call accepts the
  runtime socket only when the kernel names the pid of the launch the
  daemon's host verified at the last read (`live::Launch`); the code
  signature is checked again at the next read, as for DeepSeek Harness's
  plugin.

What the write path holds to (B2 step 5):

- **What counts as an answer.** A session mutation's result is read only
  in the two shapes Orca's code writes: `{ok: true, value: {...}}` and
  `{ok: false, refusal: {...}}`. Any other result leaves the outcome
  unknown. A cancel is done only on `cancelled: true`, a message is
  recorded only on `recorded: true`, and a launch only when its result
  names the chat.
- **What a refusal proves.** A refusal says "nothing was changed" only
  for a code Orca gives before it starts the operation: the dispatcher's
  `method_not_found`, `method_not_supported`, `forbidden`,
  `invalid_argument`, `bad_request`, `runtime_source_mismatch` and
  `runtime_source_unverifiable`, and the admission codes
  `structured_agent_session_unsupported`,
  `agent_session_operation_conflict` (Orca's own comment: it proves no
  outcome was produced), `agent_session_operation_capacity`,
  `agent_session_identity_required`, and
  `agent_session_operation_invalid` with the reason `operationIdInvalid`.
  The list was read from Orca 1.4.278's installed code (admission order:
  fingerprint, ledger, lease). Every other refusal, the generic
  `runtime_error` and `agent_launch_surface_unavailable` included, leaves
  the outcome unknown: a send then keeps its hold on the chat and Orca is
  asked once whether it has the message. A code or reason that is not a
  short identifier is not kept, and a refusal's message is bounded. A
  read that fails (`worktree.show`, `preflight.installedAgents`) changed
  nothing and is reported that way.
- **One unconfirmed send per chat.** Whether a chat holds an unconfirmed
  send and taking that hold are one step under one lock, so two sends
  that arrive together write one message. The hold is given back only on
  a way out that provably wrote nothing. A send Orca confirmed whose
  record Muster cannot write stays held and is reported as an unknown
  outcome; it is never reported as not sent. This lock lives in the
  daemon's memory and covers one daemon lifetime. Across a restart the
  guards are the daemon's operation ledger and Orca's own record: before
  a send is written, `agent_session_command_receipts` is read for the
  operation's mark, in every status. A row there is the send, nothing is
  written again, and `sendRecorded` is asked for each id found (at most
  four). A receipts table that cannot be read stops the send before it
  is written.
  An explicit release may take the hold away while the same operation's
  write is still in flight; that send then ends as an unknown outcome
  even when Orca confirmed it. This is the intended, conservative
  reading: a release never turns into a delivery report.
- **Authority.** `rpc::Link::call` marks the delivery attempt, then asks
  `control_guard` whether the caller still has authority, then writes;
  nothing above it checks earlier.
- **One call, one bound.** The limit of a call covers connecting, writing
  and reading, keepalive lines included; keepalives are counted and a
  reply is bounded in size. The read wait is set once per call, in
  short slices, because macOS refuses to set it on a socket whose peer
  has already closed; the limit therefore holds to within one read
  slice. A request cut off after its first byte has an unknown outcome. The name in the runtime file must itself be a
  socket inside Orca's data directory, with no `..` on the way, and a
  runtime file larger than Orca writes is not read.
- **What a chat is bound to.** A controller is bound to the launch and to
  the `runtimeId` the link was read on. When the same launch serves
  another runtime, the controller reports itself ended, drives nothing,
  and the next read replaces it; what was read under the old runtime is
  not carried over.
- **A chat that cannot be read is not idle.** When a chat's waiting
  prompts cannot be read, its own state is unknown (the chats the
  session records show at rest stay idle), no turn is named for an
  interrupt, and the store is read again at the next refresh whether or
  not its stamp changed. On an Orca without its queue such a chat takes
  no send.
- **A launch that ends.** The launch that served the runtime is
  remembered while the runtime cannot be read, so its exit still
  detaches its controllers. What a launch showed is reported resolved
  before its controllers are detached, and both before the next launch's
  controllers are attached.

Not testable without root: the refusal of a runtime file owned by another
user. On a system that is not Unix the link has no transport
(`rpc::exchange` answers "not sent"), `live::Launch` names no socket peer,
and the tests of `live` and of the link are compiled for Unix only.

Follow-up for DeepSeek Harness's bridge (`deepseek_app.rs`, not changed
on this branch), which has the same patterns: resolving a launch's
interactions before its controllers detach; confirming a send's record
outside the lock and keeping the send held when that fails; consulting a
record that outlives the daemon before a send is written; the order mark,
check, write; and logging a refresh that panicked.

### 14. The owner's switch

The control route uses a credential Orca wrote for its own clients, so
it is used only where the Mac's owner said so. This section is how the
owner says it, and what follows from it.

**The switch is the owner's list of apps Muster may drive.** The control
route is on exactly while Orca's bundle id (`com.stablyai.orca`) is in
this Mac's `LocalPolicy::ax_allowlist`. That list is the repository's
existing per-app, per-Mac consent: it is stored with the local policy,
is not part of the roster, starts with Claude and Codex only, and is
changed by `policy.set`, which the daemon accepts from the local socket
alone (`muster policy --ax-allow com.stablyai.orca`, or the Mac app's
policy screen). No request from another device changes it. The daemon
already required the entry for every operation on an app's sessions and
for creation; for Orca the entry is now also what lets the daemon read
the runtime file at all. Nothing in the repository or the installer adds
it.

**The entry gives no Accessibility on Orca.** Decision 10.2 stands.
What reads an app through Accessibility is chosen by the profile, never
by the list: the list only refuses.

- The window scan, discovery and the controllers go over
  `native_app::profiles()`, the apps whose profile records controls
  (`App::driven`). Orca's records none.
- Every other path that finds an app's windows starts from
  `native_app::app_pids`, which is empty for a profile without `gui`:
  the foreground and idle checks of `agent_bridge`, the vision capture,
  the platform's creation and navigation restoration, and the lock
  screen's process match (which goes over `profiles()` first).
- Creation and every session operation of an app with a local interface
  leave the Accessibility path before it starts
  (`native_create::run` at `local_interface()`, the handler's
  `plugin_session`), as for DeepSeek Harness.
- The list's other readers (`scheduler::preflight`, the unattended
  Locked Use lease, the navigation return) only refuse an app that is
  not on it. With the entry they let a request for Orca continue to the
  same route as above.
- `scheduler::preflight`, and the check that runs while a scheduled job
  is at work on an unlocked console, ask for the daemon's Accessibility
  grant only where `Route::of_app` says the app is driven through
  Accessibility. For Orca (and DeepSeek Harness) the grant is not asked:
  a Mac that never granted it can still serve Orca's sessions once the
  entry is there.

- The diagnostics of the Mac's own user (`muster debug`). Three of them
  read the windows of whatever process they are given, by pid or by
  app name: `ax-dump`, `ax-windows` and `ax-sessions`. They would have
  read Orca, which no profile rule stops, so the daemon refuses them by
  name before the platform is asked: "Orca is never read through
  Accessibility (ADR 0340); nothing was read". A pid counts as Orca's
  when its executable is inside `Orca.app`, helper processes included.
  The others start no read of Orca: `ax-select-session` on an Orca
  session takes the app's queue and then finds no driven profile for
  it (`native_app::profiles()` holds driven apps only) and ends with
  "this session is not visible in its native app"; `ax-question` and
  the remote `locked-inspect` reach a controller that has no window
  diagnostic; `ax-chat`, `ax-chat-options` and `ax-chat-mode` take
  Claude or ChatGPT only.

The profile test `an_app_with_an_owners_switch_is_never_found_by_its_windows`
holds the first two: an app with a `[runtime]` switch records no `gui`,
no controls and no session key.

**An entry that is already there.** A Mac whose list has
`com.stablyai.orca` before it runs this build has the route on from the
first start of this build. That is accepted: no build before this one
gave the entry any effect, so nobody added it for another purpose. No
released build knows Orca as an app at all, and on the integration
branch the control route was built only in tests until this step
(`Settings::rpc` was set nowhere in the daemon). The entry can only have
been typed by the owner, by bundle id, on that Mac. `muster policy
--ax-allow` now says what the entry means for Orca.

**Off is nothing.** `orca_ide::Settings::control` is a question the
daemon answers from the policy it holds in memory (no file is read), so
a change takes effect without a restart. While the answer is no:

- the link reads no runtime file, asks the host nothing and opens no
  socket; a link that was live gives up its launch at the next read, and
  its controllers detach as when Orca exits;
- a controller that is still attached sends nothing: every request
  checks the switch before the socket;
- the daemon refuses every request on an Orca session, and an Orca
  creation, with "Orca's control through Muster is turned off on this
  Mac", before the desktop queue, the console lock, Locked Use or the
  ledger;
- reading Orca's sessions and history from its store is unchanged.

**One answer per request.** The handler's checks all come before the
request is handed to the controller. The link then reads the switch once,
when the operation starts (`Bridge::leave`), and everything the
operation does goes by that answer: the write, the question about a lost
reply, the repeat of a launch, both changes of a model-and-effort
request. A switch turned off between the handler and the link refuses
with nothing written. A switch turned off after the link started is not
seen by that operation, so nothing is refused for the switch after a
write went out.

**Turned off while a send is unconfirmed.** The send ends as it would
have: confirmed if Orca's record shows the message, "unknown outcome"
if not. After that, while the switch is off:

- the daemon keeps the hold on that chat, and Orca is not asked;
- a question about the send answers "not shown", never "not sent", and
  the hold cannot be released (releasing needs Orca's answer);
- a client sees the unknown-outcome report of that send, and every new
  request on the chat is refused by name as turned off;
- the owner sees in Orca itself whether the message arrived.

Turned on again, the next question or send on that chat first asks Orca
for its record and settles the hold from it. Nothing is sent twice.

**What a Mac offers is the profile under a condition.** The profile now
declares what the control route offers (send, respond, questions,
interrupt, queue, model options), and its `[runtime]` table names a
`switch`: the service a Mac advertises while its owner has the route
on, `agent.orca-ide.control.v1`. The declaration is true of the app; the
service says whether it holds on a given Mac.

- A Mac lists the service in its device info only while the switch is
  on, as it lists its other services.
- `route::capabilities_on(provider, domain, services)` is the profile's
  set for a Mac that advertises the app's switch. For one that does not
  it is that set cut down to `route::APART_FROM_CONTROL`: what the
  daemon does itself, never through an app's control route (the working
  tree, its files and Git history). The shared core asks it with the
  services of the session's Mac, so a client offers Orca's control
  operations only there.
- No message changes. An old client has a profile that declares nothing
  for Orca and shows what it shows today. An old Mac, and a Mac with the
  switch off, advertise no such service, so a new client shows the same.
- The daemon decides every call whatever a client shows.

**Creation is not listed.** `creation_rank` stays none (section 13).

**Not chosen.** A switch of its own in `LocalPolicy` would need a way to
set it: a new request (a protocol change) or a verb under the local
debug request, which is not where settings live. The allowlist already
has a local-only request, a CLI and a screen. Its cost is its name: the
list was introduced for apps driven through Accessibility, and for Orca
an entry now also means "Muster may use the credential Orca keeps on
this Mac". The Mac app explains the credential at the point where the owner enables control.

**Mac local policy editor.** Application access presents “Control Orca
sessions” when Launch Services locates the profiled bundle on this Mac.
The caption explains sending, prompt responses, the local access key,
and which chats remain readable when control is off. The bundle id
remains visible in the ordinary list. Both controls edit one app-core
allowlist draft. Rust projects that list, the switch position and whether
it differs from the saved list. Save policy sends the edited list with
the rest of the form to the existing local policy setter. Editing the
form never opens Orca or reads its key.

Verification covers editing from either control, repeated edits, removal
of duplicate entries and saving to the local daemon after viewing a
peer. Device acceptance requires checking the row with Orca installed
and absent, saving, and reopening Settings on a Mac.

### 15. Terminal agents (design, not implemented)

[ADR 0446](0446-send-to-a-cli-in-an-orca-terminal-through-orca.md) answers
decision 1 below (yes) and implements the send for the Codex and Claude
Code sessions Muster already lists, instead of the rows designed here.
The rest of this section stays a design.

Nothing in this section is code. Every shape is read from the 1.4.278
bundle (`out/cli/specs/agent-conversations.js`,
`out/cli/agents/agent-conversations.js`,
`out/shared/agent-conversations/agent-conversation-contracts.js`,
`out/shared/rpc-contract/terminal/terminal-unary-params.js`,
`out/cli/terminals/terminal-send.js`,
`out/cli/runtime/connection/terminal-prompt-mutation-recovery.js`,
`out/shared/terminal/runtime-policy/terminal-runtime-capabilities.js`
and the host chunk `out/main/chunks/orcad-retained-source-*.js`). No
request was sent to a running Orca.

**What Orca keeps for a terminal agent.** A pane has a key
`<tabId>:<leafUuid>` and a handle `term_<id>`; the handle changes when
Orca restarts. Orca mints an Orca session id for the agent in the pane
only after the agent's first hook report, and a new one after the
agent's `/clear`. The session database has no row for it.

**How a pane becomes an `AgentSession`.**

| Field | Value | Note |
|---|---|---|
| Listed when | the owner's switch is on and the runtime answers | The list is `agent.list`, a control-route request. With the switch off a Mac lists Orca's chats (from the store) and no terminal agent |
| Which rows | `kind: "terminal"` with a non-null `orcaSessionId` | A `chat` row is already listed from the store. A pane whose agent has not reported yet has no id that outlives a restart, so it is not listed |
| `id` | `orca-terminal:<orcaSessionId>` | After `/clear` Orca mints a new id: the old row leaves the list and a new one appears. Muster does not join them |
| Domain, provider | `Domain::App`, `orca-ide` | The same authorization scope as a chat |
| Title | `title`, else the agent's name | |
| Directory | none at first | The row gives `worktreeId`, `workspace` and `repo`; whether any of them is a path is not confirmed, so Files, Git and the terminal tab are not offered |
| State | `working` is Running; `blocked` is WaitingApproval; `waiting` and `done` are Idle; anything else Unknown | `blocked` is shown, but cannot be answered from Muster |
| `modified` | `updatedAt` | |
| Parent, hidden | none, not hidden | |
| Muster's own archive | not offered at first | The row is not from a store Muster reads, so "listed again when it changes" cannot be checked while the switch is off |

Capabilities: history is `partial`; approvals and question cards are
unsupported with the reason "answered in the agent's own terminal";
model, effort, queue and attachments are unsupported; send and interrupt
are unsupported until the decision below.

**What partial history means.** `agent.read{id, limit}` returns the
newest entries only, at most 100, with `limited: true` when older ones
exist. It takes no cursor, so older entries cannot be asked for. Muster
would show that window and say so: the history is declared partial with
the reason "Orca gives the last 100 entries of a terminal agent". An
entry has no id and no time, so the window has no stable revision: each
read replaces the whole window, and its revision is a digest of the
entries. An entry with `shortened: true` is text Orca cut, and is shown
as cut. `kind: "tool"` becomes a tool row from `tools[{name, state}]`,
`kind: "error"` an error row, `pending: true` an unfinished row.
`agent_no_transcript` is an empty history with that reason. Every read
is a request to Orca's runtime, so it is made only while a client has
the session open and no more often than once in two seconds.
`terminal.read` is not history: it is the pane's screen text.

**Requests and what the bundle confirms.**

| Request | Parameters | Result | Bundle confirms | Left for a running instance |
|---|---|---|---|---|
| `agent.list` | `{worktreeId?, state?}` | rows `{orcaSessionId \| null, kind, agent, state, worktreeId, workspace, repo, hostId, paneKey, title, lastAssistantMessage, updatedAt}`, `truncated`, `hostScope` | the parameter schema in the host chunk; the row fields in the shared contract and the CLI's formatter; states `working`, `blocked`, `waiting`, `done` | what `workspace` holds; how many rows before `truncated`; whether a pane without an id is listed |
| `agent.show` | `{id}` | `{orcaSessionId, kind, places[]}` | parameters; the three result fields | the fields of a place |
| `agent.read` | `{id, limit?}`, `limit` an integer from 1 to 100, 20 when absent | `{entries[{kind, role, text, tools[{name, state}], shortened, pending}], limited, state}` | the parameter schema with its maximum; the entry fields | the order of entries; which `kind` values occur beside `message`, `tool`, `error` |
| refusals of the three | | codes `agent_unknown`, `agent_provider_id`, `agent_terminal_handle`, `agent_invalid_id`, `agent_unavailable`, `agent_no_transcript` | the six codes, as one table in the host chunk | which code a `/clear`ed id gets |
| `terminal.send`, a prompt | `{terminal, text, enter: true, agentPrompt: true, client: {id, type: "desktop"}, requireAgentStatus?: "sendable", waitSubmitMs?}` and, on the frame, `orchestrationRequestId` | `send{accepted, refusedReason?, bytesWritten, handle, prompt{requestId, stages[], provider, observation, processIncarnation, generation, baselineWorkingSequence}}` | the parameters; that exactly this combination is a durable mutation keyed by `orchestrationRequestId`; the result fields; the stages `input_accepted` and `turn_started`; the observations `supported`, `unsupported`, `permission`, `incarnation_replaced`; the error codes `agent_prompt_blocked`, `agent_prompt_stalled`, `terminal_handle_stale`, `terminal_not_writable`, `terminal_exited`, `terminal_gone` | all of it in practice: how long `turn_started` takes, which agents give `supported` |
| `terminal.send`, an interrupt | `{terminal, interrupt: true}` | `send{accepted, bytesWritten, handle}` | the parameter; that it is not a durable mutation | whether the agent stops |
| `terminal.read` | `{terminal, cursor?, limit?, screen?}` | `{status, source, draft, nextCursor, oldestCursor, latestCursor, truncated, limited, tail[]}` | the fields | what `draft` holds for each agent's composer |
| `terminal.wait` | `{terminal, for: "exit" \| "tui-idle", timeoutMs?}` | | the parameters | |
| `status.get` capabilities | | `terminal.prompt-delivery.v1`, `terminal.send-approval-guard.v1` | the two strings and that the CLI checks the first before a prompt send | which hosts advertise them |

**A terminal send has a receipt after all.** Earlier text in this ADR
said it has none. That holds for raw input and for the interrupt, not
for a prompt. In the bundle, a `terminal.send` with `agentPrompt: true`,
non-empty `text`, `enter: true`, no `interrupt`, and
`client.type: "desktop"` is a durable mutation: the client mints a UUID,
sends it as `orchestrationRequestId`, and a host that advertises
`terminal.prompt-delivery.v1` answers with `send.prompt`. Sending the
same request again with the same id does not type again; it observes the
prompt already recorded. The stage `turn_started` is Orca's own
observation that the agent began to work after this input (a later
hook report or working sequence than the baseline in the receipt).

**How a send's outcome would be established.** By that receipt, and by
nothing else:

- **Sent**: `accepted` is true and `stages` contains `turn_started`.
- **Not sent**: `accepted` is false, with `refusedReason`; nothing was
  written (`bytesWritten` is 0).
- **Unknown**: everything else. That includes a reply that was lost; an
  `agent_prompt_blocked` or `agent_prompt_stalled` error raised after
  the input was written; `observation` of `incarnation_replaced` or
  `permission`; and `provider: "unsupported"`, where Orca wrote the
  input but has no way to see the agent take it.
- **Recovering an unknown**: `lookup_send` reissues the same request
  with the same `orchestrationRequestId` and a `waitSubmitMs`, and only
  to a runtime whose `runtimeId` is the one that took the first request.
  A different `runtimeId`, a stale handle or a second unknown leaves the
  outcome unknown. It is never typed again without the user's explicit
  release, as for every provider.
- **Reading the pane back does not establish it.** `terminal.read`'s
  `draft` can show that the text still sits in the agent's composer, and
  the tail can show the agent answering, but neither is tied to this
  request: the same text may have been typed by the person at the Mac.
  It may be shown to the user beside an unknown outcome; it never turns
  unknown into sent or not sent.

So a send is offered only where the receipt exists: the host advertises
`terminal.prompt-delivery.v1`, and the last receipt for that pane did
not say `provider: "unsupported"`. Elsewhere it is unsupported with the
reason "this Orca cannot confirm a prompt typed into a terminal", not
sent and marked unconfirmed.

An interrupt has no receipt. It would be reported as accepted, and
"stopped" would be the state in `agent.list` leaving `working`. It is
proposed only together with send.

**To decide before any code.**

1. Whether Muster may send as `client.type: "desktop"`. The durable
   path requires it. Muster does act for the person at that Mac, but
   the value names Orca's own window, and Orca's own guidance for
   another agent is "use orca orchestration send; never type into its
   input".
   Until the owner answers, this is treated as refused, and no send is
   offered.
2. Decided: only panes with an Orca session id are listed.
3. Decided: no terminal-agent code before the chat side has been
   accepted against a real Orca. Then the read side (list, show, read)
   first, and send only after decision 1.

**`orchestration.send` is not an alternative to decision 1.** It is
Orca's mail between agents, not a way to give an agent the user's
prompt, and a controller that is neither a pane nor an Orca session has
no sender identity for it. Read from the 1.4.278 bundle
(`out/cli/orchestration/messages/message-send-handler.js`,
`out/cli/orchestration/identity/terminal-identity.js`,
`out/shared/orchestration/orchestration-mutation-request.js`,
`out/shared/orchestration/orchestration-session-caller-codes.js`, the
bundled skill guide's "Messaging agents", and the host chunk):

| Question | What the bundle shows | Left for a running instance |
|---|---|---|
| Method and parameters | `orchestration.send`, permission `workspace`: `{to?, subject, from?, body?, type?, priority?, threadId?, payload?, senderPaneKey?, run?, chat?, item?, files?, on?, onClient?}`. `type` is one of `status` (the default), `dispatch`, `question`, `handoff`, `merge_ready` and the worker lifecycle types | |
| `client.type` | None. The caller is `from`: a terminal handle, checked against that pane's live process, or the Orca session id that Orca injected into the calling agent's environment | Whether the host accepts a request with no `from`; its handler then records the sender as `unknown`, while the CLI refuses before sending ("never guess a worker for an identity-less subprocess") |
| What Muster would need beyond the control route | A sender identity. Naming some pane's handle as `from` makes Muster speak as that pane's agent and, per the CLI's own refusal text, "would consume that pane's mailbox" | |
| Receipt | A message id, and a request id that can be replayed or looked up (`completed`, `pending`, `absent`; "absent is not proof that nothing happened"). The guide: "the receipt means the mail was stored, not that the agent read it or started work" | |
| Reaching a terminal agent | By its terminal handle only (the handle changes when Orca restarts); its Orca session id is refused (`session_caller_terminal_agent`). The mailbox is "live terminal-only": the mail is lost when the terminal closes | |
| Target mid-turn or not ready | Orca never types the message into the agent's input. Once the agent's status shows it takes input (idle or working) Orca types a short note, and the agent reads the mail by running `orca orchestration check` itself; until then the mail waits and the receipt carries a `recipient_delivery_held` warning | Whether an agent that is working acts on the note before its turn ends |

So what arrives is a letter from another agent with a sender header,
which the agent may read when it chooses to; nothing confirms a turn
started. It could carry a note to a terminal agent, but it is not the
user's message in that agent's conversation, and Muster would have to
borrow an agent's identity to post it. It is not proposed.

## Alternatives

- **Drive the window through accessibility.** It could not be recorded
  beyond the empty state, a web view's tree changes with every release,
  it needs the desktop and the unlocked screen, and it gives no
  operation id, revision or receipt. The app already offers all of those
  on its own interface.
- **Shell out to the documented `orca` CLI.** It is the documented
  surface and is kept as the fallback for listing, reading, launching
  and terminal sends. It cannot cancel a chat turn, answer an approval
  or a question, or manage a queue, so it cannot meet "every operation";
  it also costs a Node start per call. The CLI speaks the same socket
  with the same token, so it does not avoid the token question.
- **A Muster plug-in inside Orca** (the DeepSeek shape). Orca has a
  plug-in entry in its UI, but its plug-in API was not investigated and
  the runtime RPC already gives the contract a plug-in would have to
  rebuild.
- **Post to the agent hooks.** They are the agents' channel, with a
  per-launch token; using them would forge agent status.
- **Reuse the `orca` provider id.** Refused by ADR 0322: a grant for
  Muster's CLI sessions must not reach another app.
- **Read-only provider only.** The safe minimum, and the automatic
  fallback when the version gate or the token approval fails.

## Consequences

- The adapter lists sessions, reads history and reports operation outcomes
  without Accessibility. Section 4 records device evidence by operation.
- The control route depends on an interface Orca does not document.
  The version gate turns an unverified Orca release into a read-only
  provider instead of sending requests whose meaning may have changed;
  each new Orca release needs the contract re-checked before its
  version is admitted.
- Muster reads another app's local credential. This is the one decision
  in this ADR that needs the owner's explicit yes.
- Terminal agents are not implemented. As designed in section 15 they
  stay second-class: listed only while the owner's switch is on, the
  last 100 entries of history, no approvals, no questions, and a send
  only where Orca returns a prompt receipt.
- Orca records Muster's messages as sent by an agent.
- The session database schema (record schema version 2) is also
  undocumented; the reader checks the version and refuses a newer one
  rather than guessing.

## Verification

At the B1 checkpoint the following components had fixture coverage before daemon integration:

- `orca_ide/store.rs`: the read-only session catalog, lease adjudication
  and persisted state, with a synthetic store.
- `orca_ide/journal.rs`: paging by `(sequence, index, ordinal)` within an
  epoch, the projection of items to messages, prompts (approval and
  question) and queue cards.
- `orca_ide/rpc.rs`: canonical JSON and the fingerprint (vectors produced
  by Orca's own rule under Node), the envelope, operation and session id
  grammar, the method allowlist, the version and capability gate, the
  runtime file, and a verified connection exercised against a scripted
  Unix-socket peer with a synthetic credential. `agent.launch`, the
  attachment upload, `reveal`, queue edit and move, and the terminal
  methods are not in the allowlist yet: their result shapes are
  unconfirmed.

Creation request: `AgentNativeCreateRequest{provider, directory, prompt,
model, effort}` can name the provider and the workspace (by its
directory, resolved to an Orca workspace on the Mac). It cannot name the
agent to launch inside Orca, and no message lists a provider's creation
choices (agents, known workspaces) for the picker. Both are reported to
the main session; no protocol file is changed here. Decision: B2 adds
no field and starts Orca's own default agent (section 11); naming the
agent and listing the choices is the proposal of section 12.

After B1, `orca_ide/create.rs` and `rpc.rs` added chat creation in an
existing workspace. The adapter resolves the directory with
`worktree.show`, selects the default agent using `preflight.installedAgents`,
and uses `agent.launch` or `agent.launchReplay` to obtain the result.

At the design checkpoint nothing was implemented or built.

Evidence gathered (read-only, one Mac, Orca 1.4.278): the store layout
and record shape; the CLI schema; the RPC framing, single-reply
behaviour, envelope, fingerprint and ledger rules as read from the
compiled bundle; `status.get`, `agent.list`, `agent.show` and
`agent.read` answers from the bundled CLI; the accessibility dump.

### Device acceptance across two Macs

The owner authorized the adapter to create a scratch chat, send a
message, check its receipt and leave “Control Orca sessions” enabled.
Before the update, reading the local policy showed Orca's entry already
present. Muster 1.1.48 reported that it did not support `orca-ide`.
Its advertised `agent.orca.v1` identifies the separate CLI provider.

The acceptance Mac was updated to the signed and notarized build from
`48de3c16`. Signing, notarization, existing policy and device identity
checks passed. The updated daemon advertised `agent.orca-ide.control.v1`.

On a second Mac, the production Muster CLI contacted the target daemon,
which called the running Orca in a dedicated, empty folder workspace.

| Observation | Result |
|---|---|
| Create a chat with a distinctly marked first message | `Applied` |
| Send one distinctly marked follow-up to that chat | `Applied` |
| Query `agent_send_status` with the follow-up's original operation id | `Applied` |
| Read the chat history through Muster | Each exact marker occurred in one user message. Two assistant replies read `OK`. |

The receiver projected a different `message.id` for the follow-up than
the send's `request.op_id`. The receipt was checked with the request id,
and the two user messages were counted by exact text. The relationship
between ids in Orca's raw journal and receipt tables remains unverified.

Separately, all 130 synthetic tests under `orca_ide` passed. These include
creation, queuing and checking a receipt with the same operation id, and
reading back an outcome without resending.

### To confirm on a running instance

The successful operations above establish their observable Muster
outcomes. The following Orca protocol details and scenarios remain open.

- `status.get`: the field names `runtimeId`, `graphStatus`,
  `capabilities`, `runtimeProtocolVersion` (or `protocolVersion`),
  `minCompatibleRuntimeClientVersion`, `appVersion`. They were seen once
  through the bundled CLI and are otherwise taken from the notes.
- Where exactly the host compares the token.
- Every `agentSession.*` mutation against a live session: the envelope is
  accepted, the fingerprint matches, and the inner result is wrapped as
  `{ok, value}` or `{ok, refusal}`.
- `agentSession.options`: `models[]` with `id`, `label`, `isDefault` and
  `efforts[]` (ids, or objects with `id` and `label`), and
  `current.model` / `current.effort`. `agentSession.setOption`: the keys
  `model` and `effort`, an unknown key or value is refused before
  anything changes, and whether a change applies to a running turn or
  the next one. The `modelCatalog` result shape (not used).
- `worktree.show` with a `path:` selector and `matchFolderWorkspaces`:
  the result carries `worktree.id` and `worktree.hostId`, and a directory
  that is not a workspace is refused with `selector_not_found`.
- `preflight.installedAgents`: `agents` is a list of ids and `settings`
  carries `defaultTuiAgent` and `disabledTuiAgents`.
- `agent.launch`: an `id:` selector is accepted as `target.worktree`;
  `surface: "chat"` on an agent without a chat refuses before anything is
  created; `presentation: "background"` leaves the owner's window alone;
  the result shape; a repeated operation id returns the first result.
- The attachment upload, `reveal` for a pane, queue edit and move, and the
  terminal methods (none is in the allowlist).
- The payload of a queue card in `journal_queue_cards`.
- That `queuedMessageSend` and `queuedMessageDelete` answer in the
  wrapped form, the delete with `deleted`, and that a card's `revision`
  changes whenever its text does.
- How a home chat is told from a workspace chat; whether usage is
  persisted.
- Whether a revised journal row keeps its `sequence` or takes a new one.
  The viewer assumes neither: it compares the count and revision sum of
  the rows it has read and starts over when they differ.
- That `journal_items.kind` equals the payload's `body.kind` for approval,
  question and turn rows (the pending-prompt query filters on the column).
- Whether a sub-agent's approval or question is written on a root row or
  only under the sub-agent; only root rows are offered for an answer.
- That Orca moves a record's `updatedAt` forward when the chat is used
  again (a new turn), which is what lists a chat archived in Muster
  again.
- Sub-agent rows in a real store: that a sub-agent's rows are visible
  (`hidden = 0`) rows with `producer_agent_id` set and the same id in the
  payload's `agentId`; what `producer_agent_id` holds for a background
  task as against a spawned agent, and whether `producer_parent_ref`
  nests one under another (children are listed flat under the chat); what
  `subagent_row = 1` marks; and whether a name better than the id is
  recorded for the title.
- How the raw journal's user-message id relates to the Orca
  `clientOperationId` for that send.
- That `agent_session_command_receipts` holds one row per accepted
  `agentSession.send` with the caller's `operation_id`, and that
  `sendRecorded` answers `{recorded}` for that id after a restart of Orca.
- That `agentSession.cancel` answers `cancelled: false` only when nothing
  was stopped.
- That the codes listed in section 13 are all given before the operation
  starts, and that no other refusal of a send or a launch is (in
  particular `agent_launch_surface_unavailable`).
- That `agent.launch` answers with the bare result and not the
  `{ok, value}` wrapper of a session mutation; a wrapped answer is read
  as an unknown outcome.
- That `sendRecorded` answers the bare `{recorded}`; the wrapped form is
  accepted as well.
- That a row in `agent_session_command_receipts` in any status
  (`pending`, `succeeded`, `failed`, `unknown`) means Orca took the
  operation, and that a failed one may still have recorded the message.
- That Orca writes a new `runtimeId` whenever it starts its runtime anew,
  also inside one launch.

Plan:

- **Unit tests (source):** a synthetic `agent-session-domain.db` covering
  idle, failed, interrupted, slept, live-lease-without-runtime, bot
  group, sub-agent and hidden rows; catalog and history projection;
  paging and revision de-duplication; a newer schema version refused.
- **Unit tests (RPC):** canonical JSON and fingerprint vectors; envelope
  and operation-id format; a scripted Unix-socket peer replaying
  synthetic transcripts for send, queued send, cancel, approval (ok,
  stale, already resolved), question, queue actions, options, launch and
  launch replay; keep-alive lines; oversize and timeout; the allowlist
  refusing any other method; the version gate; peer-pid, signature and
  `runtimeId` mismatches refusing to send.
- **Capability tests:** an operation the profile or the narrowing does
  not declare is refused in Rust with its reason and projected as
  unavailable.
- **Builds and test runs** are done by the main session on the
  integration branch; this branch runs only the layer, ADR and
  public-content checks.
- **Remaining device acceptance** in a scratch workspace includes catalog
  and history paging, sending while a turn runs (queued), steering,
  queue send-now, edit and delete; cancel a running
  turn and confirm a later turn is untouched; approve and reject;
  answer single, multiple and free-text questions; answer from Orca's
  window first and confirm Muster reports "already handled"; change
  model and permission mode; attach an image; quit and restart Orca
  mid-turn and confirm bindings drop and history stays; a terminal
  agent's list, read, send and interrupt; all of it again with the
  screen locked, per `LOCKED_USE.md`.

The per-capability implementation, fixture and device columns in
section 4 are the record of status and are updated as each lands.
