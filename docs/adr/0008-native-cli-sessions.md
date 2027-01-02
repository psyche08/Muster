# ADR 0008: Native CLI sessions

- Date: 2026-12-18
- Status: Accepted
- Domain: cli-sessions
- Fact document: [NATIVE_CLI.md](../NATIVE_CLI.md)
- Related: [ADR 0003](0003-identity-and-access.md), [ADR 0005](0005-desktop-writers.md),
  [ADR 0007](0007-native-desktop-sessions.md), [ADR 0009](0009-session-catalog.md),
  [ADR 0010](0010-conversation-view.md), [ADR 0011](0011-orca.md),
  [ADR 0014](0014-multica.md)

## Context

Besides the desktop apps, Muster runs its own sessions of the installed
Codex and Claude Code CLIs. musterd starts each CLI as a child process,
speaks the CLI's own stdio protocol, and keeps the session's history in its
own journal. These sessions work on any host with the CLIs, need no
Accessibility and no unlocked desktop, and are what an external scheduler
creates through `orca_create`.

The journal and parts of the presentation came from a port of Orca. That
history explains the legacy `orca` names that remain on the wire and on
disk. They name Muster's CLI sessions, not the Orca app, which is
[ADR 0011](0011-orca.md).

The forces: a pipe write is not delivery; a CLI may lose a conversation; a
remote caller must not be able to switch approvals off; and the provider
formats keep changing.

This record consolidates the archived records listed under "Records it
replaces".

## Decision

The managed profile and creation rules in §3 apply to both initial launch and restart.

### 1. Ownership and protocols

- The CLI runtime (`muster-agent/src/cli/runtime`) runs inside musterd. It
  owns the SQLite journal `orca/sessions.db` under the daemon's data
  directory and every child process. Shared Rust calls it directly for
  inventory, history, creation, send, interrupt and prompt replies; there is
  no internal RPC layer. Journal ownership is exclusive, and per-child
  generation checks reject stale callbacks after a restart. No persisted PID
  is used to find or signal a process. (was 0173)
- Codex runs as `app-server --listen stdio://` with `workspace-write`
  sandbox and `on-request` approvals. Claude Code runs in bidirectional
  stream-json mode. Neither is launched with a permission-bypass flag.
  (was 0173)
- A send is confirmed only by Codex's `turn/start` receipt or Claude's exact
  UUID echo. A missing receipt stays unknown in the daemon's operation
  ledger, which alone owns replay. A prompt answer binds the pending item's
  revision and the current child generation, consumes its callback once, and
  reports a write failure as unknown. (was 0173)
- History is bounded to 10000 items and a provider frame to 8 MiB.
  (was 0173)

### 2. Identities, scopes and the legacy namespace

- Sessions are `codex-cli` or `claude-cli`, from the agent stored in the
  journal. New sessions get separate IDs. Old `orca:` IDs, callback
  bindings, operation fingerprints and the journal stay valid. (was 0322)
- A remote client needs `agents:codex-cli` or `agents:claude-cli` with the
  Agents module. The historical scope `agents:orca` covers both CLIs only;
  an explicit provider grant wins over it for the same subject. Desktop
  Codex and Claude scopes do not grant CLI sessions. The access model is
  [ADR 0003](0003-identity-and-access.md). (was 0322)
- The `orca_create` wire request and its agent values are kept for old
  clients. New clients negotiate the provider-specific service and catalog.
  The legacy `orca` catalog is a filtered union of the caller's authorized
  CLI sessions. (was 0173, 0322)

### 3. Creation

- A plain create runs in the absolute directory it names and writes nothing
  outside Muster's store. The child starts on the first message. (was 0173)
- `OrcaCreateRequest.permission_mode` (5) is `default` or, for Claude only,
  `auto`. Every other mode, including `bypassPermissions`, `dontAsk`,
  `acceptEdits` and `plan`, is refused. The mode is journaled and passed again
  after a restart. (was 0323)
- `worktree` (6) runs the session in
  `<main checkout>/.claude/worktrees/<name>`. An existing worktree of that
  repository is reused; a new one is added detached at the main checkout's
  `HEAD`. `/.claude/worktrees/` is added to `info/exclude` unless already
  ignored. Muster never fetches, changes branches or removes the worktree.
  (was 0323)
- `trust` (7), Claude only, sets `hasTrustDialogAccepted` for the session
  directory in Claude's global config. The write holds Claude's own
  `<config>.lock` (proper-lockfile), re-reads the file and replaces it
  atomically, keeping every other key's text and position. (was 0323)
- Worktree and trust are prepared before the session row is written, so a
  failure leaves no session. (was 0323)
- A managed session requires GatewayCliCreate. OrcaCreate field 8 is
  rejection-only. Keep managed rows in managed_sessions, with a shared
  creation index and history in the same SQLite transaction. An old
  reader cannot open one as personal. Verify provider, canonical directory,
  worktree, permission mode, caller and immutable version when replaying.
  A managed creation accepts no caller environment, trust or personal model.
  Each launch gets a new child-scoped lease from [ADR 0033](0033-model-gateway.md).

### 4. The child's environment

- On macOS and Linux, each child's PATH gets, in front of the daemon's PATH
  and only when missing: the current nvm Node's `bin` (asked with a fixed
  `nvm current` script when `~/.nvm/nvm.sh` exists), `~/.local/bin`,
  `/opt/homebrew/bin` and `/usr/local/bin`. A `PATH` in the session's own
  environment replaces this. Windows is unchanged. (was 0329)
- File listing, preview and Git history for a CLI session resolve its ID
  through the owning runtime and use the working directory recorded at
  creation, with the usual path confinement. AppCore offers the workspace
  for a native CLI session with a directory and a matching provider or
  historical `orca:` namespace. A read-only row offers no workspace.
  Only the session ID and relative path or commit go to the host. (was 0369)

### 5. Every child resumes the conversation

- Muster names a Claude conversation: before the first child it journals a
  new UUID and starts the child with `--session-id <uuid>`. Later children
  start with `--resume <uuid>`. (was 0410)
- A Claude `result` frame with `resume_target_not_found` marks the child
  and is not journaled. A session with nothing journaled but the user's own
  message starts again under the same name. Otherwise the send is refused
  as `Unavailable` and says the history is gone. Muster never continues
  silently in a new conversation. (was 0410)
- Codex resumes with `thread/resume` and `excludeTurns: true`; Muster reads
  its own journal. A refused resume in a session that already answered is
  `Unavailable`. A thread that never had a turn is replaced. (was 0410)
- The child reader is a biased `select!`: stop, read, exit, so every line
  is read before an exit ends the loop. (was 0410)

### 6. Reading every frame

- Claude assistant blocks are numbered per message ID across frames, and a
  frame never replaces a different block at the same key. Subagent frames
  (`parent_tool_use_id`) fold into one status item per subagent. Known
  `system` frames become notices; other subtypes are shown by name only.
  A control request other than `can_use_tool` is declined at once with a
  status line. (was 0415)
- Codex items without streaming state go through
  `codex_history::project_all`; unknown items show their type only.
  Permission requests and `url` elicitations are approvals; `form`
  elicitations with simple fields are typed questions; anything else is
  declined at once. Subagent-thread requests are shown and answered like the
  root's. Command output keeps its last 64 KiB. A retrying error shows one
  "Reconnecting…" notice per turn. (was 0415)
- An `agentMessage` with `questions` adds an async question that does not
  block sending. Its answer is sent as the next message in Codex Desktop's
  `<send_user_message_question_reply>` form. (was 0415)
- Model and effort: Codex lists models with `model/list` and takes the
  choice on each `turn/start`; Claude lists them in its `initialize` reply
  and applies a choice with `set_model` and `apply_flag_settings`. The
  choice is journaled. The menu itself is
  [ADR 0010](0010-conversation-view.md). (was 0377) Opening a chat reads
  the catalog only while the child runs, so opening a chat never starts a
  child. (was 0540)

### 7. End process

- End process stops the OS process serving one session now. The
  conversation, journal and history are kept, and the next message starts a
  child that resumes it. Loops and scheduled tasks held in the process stop,
  and every confirmation says so. (was 0540)
- End never interrupts: while a turn runs or a prompt waits it refuses with
  `agent_errors::END_PROCESS_FINISH_TURN_FIRST`. It never starts a process:
  with none running it answers `not_running`. (was 0540)
- The host decides: `AgentSession.process_endable` (33) is its evidence.
  Shared Rust projects `AgentCatalogRow.can_end_process` (16) and
  `ChatView.end_process_key` (55). Shells send `Intent.agent_end_process`
  (419); Rust sends `Request.agent_end_process` (352) with an operation ID.
  musterd ledgers it as `agent.end_process`, so a retry never signals twice.
  End is not a Locked Use operation. (was 0540)
- For a CLI child, End runs under the runtime's `mutations` lock. It stops
  the child's process group (SIGTERM, 3 s, then SIGKILL; on Windows the
  direct child only), closes its input, and waits up to 8 s (`END_WAIT`) for
  the reap. A child not reaped by then is an unknown outcome
  (`END_PROCESS_CLI_NO_EXIT`). A dead child's generation is cleared so the
  catalog stops offering End. Archive of an idle session ends its child the
  same way. (was 0540)
- Every shell confirms with Cancel as the default and sends the row key
  captured when the confirmation opened. End for a Claude desktop worker is
  [ADR 0007](0007-native-desktop-sessions.md). (was 0540)
- There is no idle reaper. (was 0410, 0540)

## Alternatives

- An internal RPC between the agent service and the CLI runtime. Removed:
  one owner calling Rust methods directly is simpler and keeps one ledger.
  (was 0173)
- Launching a CLI with approvals off for unattended use. Rejected: a remote
  caller must not be able to switch the device's approvals off. (was 0323)
- Resuming a lost Claude conversation as a new one. Rejected: it would drop
  history silently. (was 0410)
- An idle reaper or bulk End. Not built; End is per session and explicit.
  (was 0540)
- Reading a CLI child's descendants before End. Not done; only the CLI's
  own process group is signalled. (was 0540)

## Consequences

- Tool shells and helpers the CLI started in their own groups are left to
  the CLI's shutdown. They may be orphaned when the CLI is killed after 3 s.
  (was 0540)
- After a CLI End's unknown outcome, nothing marks the session as still
  ending, so a later send can start a second child while the first exits.
  (was 0540)
- Bare-mode Claude sessions skip personal hooks, plugin sync and automatic
  `CLAUDE.md` discovery. An unavailable managed route fails the request.
  (was 0336)
- Attachments are unavailable for CLI sessions. (was 0173)
- The legacy `orca` names stay on the wire, in scopes and on disk, and must
  not be read as Orca.app. (was 0322)

## Verification

- `muster-agent/tests/native_cli.rs`, against a subprocess fixture of both
  protocols: `rust_runtime_owns_both_cli_protocols_and_persists_sessions`,
  `lost_provider_receipt_is_unknown_and_is_not_replayed`,
  `question_cards_validate_options_and_route_exact_answers`,
  `a_provider_child_gets_the_users_directories_on_its_path`,
  `a_sessions_own_path_wins`,
  `a_claude_session_opens_in_a_trusted_worktree_in_auto_mode`,
  `options_that_do_not_apply_are_refused_before_anything_is_made`,
  `managed_children_keep_their_profiles_and_model_after_restart`,
  `cli_model_and_effort_are_chosen_journaled_and_applied`,
  `reading_options_never_starts_a_codex_thread`.
- `muster-agent/src/cli/runtime/mod.rs`:
  `end_process_stops_an_idle_child_and_the_next_message_resumes_it`,
  `end_process_never_starts_a_child_and_waits_for_a_running_turn`,
  `end_process_and_a_send_take_turns`,
  `end_process_clears_the_generation_of_a_child_that_is_gone`; and the
  ignored `installed_native_cli_handshakes_without_inference` and
  `installed_claude_resume_refusal_is_recognized_without_inference`, which
  run the installed CLIs with isolated homes and no model requests.
- `muster-agent/src/cli/runtime/translate.rs`:
  `claude_subagent_frames_are_one_tagged_activity_line`,
  `claude_system_frames_failures_and_loaded_tools_are_shown`,
  `a_claude_frame_out_of_step_never_replaces_another_block`.
- Open: signed installation and phone-to-host inference end to end; End on
  installed CLI children, including what happens to background tool
  processes; Windows CLI grandchildren after End; Codex's async
  `questionItemId` form against a live app-server (unverified).

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0173](archive/0173-direct-native-cli-protocols.md) | Connect CLI sessions directly to the native provider protocols | In force: §1, §2 |
| [0322](archive/0322-native-cli-provider-identities.md) | Give native CLI sessions provider-specific identities | In force: §2 |
| [0323](archive/0323-cli-session-worktree-trust-and-auto-mode.md) | Open a CLI session in a trusted worktree, with Claude in auto mode | In force: §3 |
| [0329](archive/0329-cli-child-path.md) | Give a CLI child the user's directories on its PATH | In force: §4 |
| [0336](archive/0336-catboss-cli-sessions.md) | Select a local CatBoss model for a native CLI session | Retired, see §3 |
| [0369](archive/0369-native-cli-session-workspace-reads.md) | Resolve native CLI workspace reads through the owning session | In force: §4 |
| [0410](archive/0410-cli-resume-on-continue.md) | Resume the provider conversation in every later CLI child | In force: §5; "no idle reaper" now sits beside End process (0540) |
| [0415](archive/0415-cli-stream-format-compatibility.md) | Read every frame current Claude Code and Codex CLIs send | In force: §6 |
| [0540](archive/0540-end-a-sessions-idle-process.md) | End a session's idle process | In force: §7; its Claude desktop worker part (§4) is in [ADR 0007](0007-native-desktop-sessions.md) |

## Amendments

- 2026-12-31. Align the viewer with the working directory reads in §4.
  The host could serve a CLI workspace while AppCore hid the entry point.
  Verify separate roots for the same relative filename in desktop, Codex
  CLI and Claude CLI sessions, then check a paired workspace through GPUI.

- 2026-12-29. Separated managed rows and retired the fixed-port launcher to protect account isolation. Verify the journal, restart and real-client fixture tests.
