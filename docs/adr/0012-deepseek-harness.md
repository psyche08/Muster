# ADR 0012: DeepSeek Harness

- Date: 2026-12-18
- Status: Accepted
- Domain: deepseek-harness
- Fact document: [DEEPSEEK_HARNESS.md](../DEEPSEEK_HARNESS.md)
- Related: [ADR 0004](0004-locked-use.md), [ADR 0005](0005-desktop-writers.md),
  [ADR 0007](0007-native-desktop-sessions.md), [ADR 0009](0009-session-catalog.md),
  [ADR 0010](0010-conversation-view.md), [ADR 0011](0011-orca.md),
  [ADR 0014](0014-multica.md)

## Context

DeepSeek Harness (DSH, bundle `com.deepseek.dsh`, provider `deepseek`) is a
desktop agent app. Its window publishes no web content to Accessibility, so
the Accessibility engine that drives Codex and Claude cannot drive it. The app
does load plugins into its own desktop host, and its Host services already
expose sessions, prompts, cancels, approvals and question cards as typed
calls.

Muster first only viewed DSH sessions by reading the app's files. It then
drove the app through a plugin that the owner installs. Later the catalog and
history also moved to the plugin, so that what Muster lists is what the
serving app would act on.

This record consolidates the archived records listed under "Records it
replaces". Prompt routing across all desktop apps is
[ADR 0005](0005-desktop-writers.md); this record describes the DSH plugin
itself.

## Decision

### 1. An in-app plugin is the only control path

- Muster drives DSH through `muster-dsh-bridge`, a Cordis plugin in
  `src/muster/deploy/deepseek-harness`. The owner installs it in the app's
  `desktop` profile. It decides nothing: it adapts the app's Host services on
  one socket, `$DSH_HOME/muster/bridge.sock`, in a 0700 directory with the
  socket at 0600. The protocol is one JSON request per line. (was 0074)
- The plugin serves `hello`, `state`, `prompt`, `cancel`, `approve`, `answer`,
  `prompt.lookup`, `session.list.v1`, `session.history.v1`, `task.create.v1`,
  `task.inspect.v1` and `task.resume.v1`. `hello` and `state` advertise a
  versioned contract with a per-instance epoch and the operation names. The
  contract, request binding and receipt recovery follow
  [ADR 0005](0005-desktop-writers.md). (was 0074, 0163, 0167)
- Every exchange is bound to the serving process. The socket's peer pid must
  be the pid that musterd verified against DSH's code-signing requirement in
  `muster_core::apps`, with the launch time read on both sides of that check.
  When another process serves the socket, a write is refused before it is
  sent. A request takes effect only when its line is complete, so a failed
  write means "not sent". A lost reply leaves the outcome unknown and is never
  replayed. (was 0074)
- Task methods and session creation also require the plugin's process to be a
  child of the signed DSH desktop App (`Platform::signed_app_child`). A plugin
  hosted elsewhere, such as the bundled CLI runtime, is refused. (was 0163,
  0167)
- The app profile's `[plugin]` table (`socket`, `protocol`, `questions`) is the
  second way a profile drives an app. `build.rs` refuses an app with both
  `[controls]` and `[plugin]`, and accepts send, respond and interrupt only
  with one of them. `deepseek.toml` declares send, respond, interrupt, files
  and plugin questions. `App::driven()` stays false, so the Accessibility
  engine never scans DSH windows. (was 0073, 0074)
- Queued-message edits, model and effort choice, images and attachments stay
  with the app. Muster does not offer them. (was 0074)

### 2. The catalog and history come from the serving app

- DSH sessions are listed from the plugin's `session.list.v1` and read from
  `session.history.v1` in bounded pages, bound to the serving launch and its
  contract epoch. Reading never prompts or resumes a session. Without a live,
  verified plugin that offers these methods, Muster lists no DSH sessions. It
  never falls back to the app's files. The application-RPC rule is
  [ADR 0011](0011-orca.md). (was 0073; replaced by archived
  [0468](archive/0468-app-rpc.md))
- The file readers in `muster-agent/src/deepseek.rs` (the `jsonl-zstd`
  source, session discovery, title cache and `workspace.json`) run only for
  offline format fixtures (`AgentConfig.offline_app_fixtures`). Nothing writes
  to `~/.dsh`. (was 0073, 0106)
- History records use the shared JSONL engine and its general grammar forms:
  an `envelope` list where the first present path wins, a `{ not = … }` match
  condition, and numeric timestamps read as epoch milliseconds. Logs encoded
  as Zstandard frames are decoded by the pure-Rust `ruzstd` decoder; message
  ids are positions in the decoded stream. (was 0073)
- A session id is `session-<uuid>`. A bare `<uuid>` is valid only when the
  header says `origin: "subagent"`. Subagents are hidden children of their
  `parentSession` and appear under the parent's Subagents tab. A person's
  session with a parent is a fork and joins its parent's family in the
  catalog. (was 0073, 0106)
- The app's workspace state becomes `deepseek` sections `workspace:<id>` in
  `global.workspaceIds` order. The first workspace that claims a session keeps
  it, `pinnedSessionIds` become pins, and archived sessions are not listed.
  The section model is [ADR 0009](0009-session-catalog.md). (was 0106)
- Reasoning blocks become assistant text with `phase = "reasoning"` through
  the grammar's `reasoning_blocks` (with `block_ids = "all"`). They are never
  the final answer, never streamed as reply text over ACP and never searched.
  (was 0106)
- The text of an assistant message that calls no tool is the final answer
  (`final_without_calls`), because a DSH turn ends on such a step. (was 0167)
- A tool result is `failed` when its `isError` field is true and `completed`
  otherwise. A `turn/end` reason other than `completed` adds a `turn_status`
  message: `error` is failed, `aborted` and `max-tokens` are interrupted, and
  an unknown reason ends the turn with no status. (was 0106)
- Usage sums a turn's requests and counts cache reads and writes as input. No
  price is guessed, because DeepSeek models are not in the price snapshot.
  Search reads prompts and replies only. (was 0073, 0106)

### 3. Live state and controls

- `PluginController` (controller kind `plugin`) drives DSH sessions. musterd's
  loop (`agent_bridge::app_links`, macOS) refreshes the link every second. It
  attaches controllers to the sessions of the verified launch and detaches
  them when that launch exits or another replaces it. (was 0074)
- A session reports `running`, `waiting_approval` or `idle` from the app's
  live registry. When the registry is read in full, an absent session is
  `idle`. An unreadable entry, or an unread or exited launch, keeps sessions
  `unknown`. Transcript events are never promoted to live activity. (was 0074,
  0106)
- For approvals and question cards the plugin registers the first global
  listener. It offers each request to Muster and passes it to the window at
  once; the first answer wins, and an answer from Muster withdraws the
  window's prompt. With no window open, the plugin waits only while a Muster
  daemon has polled within the last 10 seconds; otherwise the request fails
  closed. An answer is checked against the questions and options asked.
  Approval options are `Allow once` and `Reject`. (was 0074)
- DSH sessions meet the same daemon gates as Claude and Codex. On a locked
  Mac, the Mac's `allow_locked_control` policy comes first, then a signed
  Locked Use operation with the app on the device's allowlist
  ([ADR 0004](0004-locked-use.md)). Locked operations skip only the
  Accessibility steps. The provider queue, the desktop lock, capability checks
  and the idempotency ledger still apply. Without an attached plugin
  controller a request is refused with an installation hint. (was 0074)

### 4. Creating sessions

- `agent_native_create` accepts `deepseek` on a direct request on an unlocked
  Mac. The scheduler's grants and Locked Use creation still accept only Codex
  and Claude and refuse DSH with a named reason. Native creation in general is
  [ADR 0007](0007-native-desktop-sessions.md). (was 0167)
- Preconditions are checked before the ledger, so a refused creation can be
  retried: the Mac is unlocked and no Locked Use transaction owns the console,
  the app is on the allowlist, the directory exists and is UTF-8, and the
  plugin is live, offers the task methods and is a child of the signed App.
  (was 0167)
- Muster names the session. `plugin_control::created_session(op_id)` derives
  `session-<uuid>` from the ledger operation, so a retry can only name the same
  session and no other reservation is stored. The creation takes the provider
  queue and desktop lock, sends `task.create.v1`, which must confirm the
  session, directory and store, and then sends the prompt as the first message.
  It waits up to 15 seconds for the history to show the session with that
  prompt. The outcome is applied, rejected or unknown; it is never replayed.
  (was 0167)
- The Multica workbench can create and reopen one attended DSH session per
  issue through `task.create.v1`, `task.inspect.v1` and `task.resume.v1`
  (`musterd/src/multica/task_session.rs`). It reserves a fresh native id
  before touching the host, never creates on resume, never sends a prompt and
  never launches a runtime. The workbench rules are
  [ADR 0014](0014-multica.md). (was 0163)

### 5. Presentation

- DSH sessions render in the shared conversation view. The `deepseek`
  conversation style, the Mac session header and the trace page follow DSH's
  own design; they are presentation only and belong to
  [ADR 0010](0010-conversation-view.md). (was 0086, 0106)

## Alternatives

- **Accessibility.** The window publishes no web content, and the app already
  offers typed services. (was 0073, 0074)
- **The app's authenticated local web server or remote API.** It would mean
  holding the owner's credentials or registering a peer principal, which also
  needs a plugin. (was 0074)
- **The `dsh` CLI, ACP mode or `dsh --stdio`.** They start their own host and
  sessions rather than the desktop's. (was 0073, 0074, 0163, 0167)
- **Treating plugin sessions as independent, like cloud sessions.** Sends
  would work on a locked Mac without presence. The owner chose parity with
  Claude and Codex. (was 0074)
- **Reading `~/.dsh` when the plugin is absent.** It would list sessions with
  stale authority and tie compatibility to the app's private format. (was
  0073; replaced by archived [0468](archive/0468-app-rpc.md))
- **A plugin call that creates and prompts at once, or an id the App mints.**
  The first duplicated the task contract with weaker checks. With the second,
  Muster could not prove which session was its own after a lost reply. (was
  0167)

## Consequences

- The owner installs the plugin into the app's desktop profile and restarts
  the app. Catalog, history and task methods need plugin 0.4.0. An older
  plugin is refused before the ledger with a request to update it. (was 0074,
  0167)
- While DSH or the plugin is not running, no DSH sessions are listed and
  nothing can be sent. A DSH release that breaks the plugin fails closed:
  requests time out or are refused, and nothing is replayed. (was 0074)
- Driving sessions on a locked Mac needs `allow_locked_control` and the app
  on that Mac's allowlist, and each operation asks for presence on the phone.
  (was 0074)
- Creation is two plugin calls. If the first message is refused after the
  session exists, a blank session stays behind and the rejection names it. A
  lost create reply stays unknown. (was 0167)
- A step without tool calls that is followed by another step, for example
  when a message is queued mid-turn, still has its text marked as an answer.
  (was 0167)
- A DSH runtime for Multica's scheduler, task credential delivery and
  unattended DSH runs are not built. (was 0141, 0163)

## Verification

- `muster-agent/tests/deepseek.rs`: `lists_reads_and_follows_deepseek_sessions`
  (offline fixtures) and `drives_a_session_through_the_plugin`.
- `musterd/tests/deepseek.rs`: `a_locked_mac_demands_locked_use_as_for_a_native_app`,
  `nothing_is_sent_while_the_plugin_is_not_running`,
  `unchanged_device_rpc_recovers_plugin_receipt_without_replay`,
  `native_creation_names_the_session_and_creates_it_once`, and the ignored
  `installed_app_plugin_accepts_and_recovers_over_existing_device_rpc`.
- `muster-agent/src/search.rs`:
  `searches_deepseek_frames_but_not_tool_output_or_context`;
  `muster-agent/src/usage.rs`: `deepseek_turns_sum_requests_without_a_price`.
- `musterd/src/multica/task_session.rs` unit tests for the workbench's task
  sessions.
- The plugin's own tests: `node --test test/*.test.js` in
  `src/muster/deploy/deepseek-harness`; `test/host-acceptance.mjs`,
  `test/installed-task-host.mjs` and `test/multica-contract-probe.mjs` run
  against an isolated installed host.
- Open: acceptance from a physical phone against an installed App, including
  locked-Mac control; plugin 0.4.0 catalog and history against an installed
  App.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0073](archive/0073-deepseek-harness-session-viewing.md) | View DeepSeek Harness sessions; do not drive the app yet | Amended: §2 grammar and identity in force; file-based viewing replaced by plugin RPC (archived 0468); "do not drive" reversed by 0074; reasoning rule revised by 0106 |
| [0074](archive/0074-deepseek-harness-plugin-control.md) | Drive DeepSeek Harness through a Muster plugin inside the app | In force: §1, §3 |
| [0086](archive/0086-dsh-session-chrome-and-trace.md) | DeepSeek-Harness session chrome, trace page and a DeepSeek conversation style | Moved to ADR 0010: §5 cross-reference only |
| [0106](archive/0106-deepseek-harness-session-adaptation.md) | DeepSeek Harness session adaptation on every surface | In force: §2, §3; workspace state now read from the plugin catalog; iOS tabs and row anatomy belong to ADR 0010 |
| [0163](archive/0163-multica-dsh-task-sessions.md) | Create and reopen task sessions in the running DSH App | In force: §4; workbench side in ADR 0014 |
| [0167](archive/0167-deepseek-harness-native-session-creation.md) | Create DeepSeek Harness sessions through Muster's plugin | In force: §2, §4 |

## Amendments

None yet. Later changes to this decision rewrite the sections above and add a
dated entry here: what changed, why, and how it was verified.
