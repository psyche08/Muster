# ADR 0007: Native desktop sessions

- Date: 2026-12-18
- Status: Accepted
- Domain: native-sessions
- Fact document: [NATIVE_SESSIONS.md](../NATIVE_SESSIONS.md)
- Related: [ADR 0004](0004-locked-use.md), [ADR 0005](0005-desktop-writers.md),
  [ADR 0006](0006-accessibility-control.md), [ADR 0008](0008-native-cli-sessions.md),
  [ADR 0009](0009-session-catalog.md), [ADR 0010](0010-conversation-view.md),
  [ADR 0011](0011-orca.md), [ADR 0012](0012-deepseek-harness.md),
  [ADR 0014](0014-multica.md)

## Context

The desktop agent apps on a Mac are Codex in the ChatGPT app (bundle
`com.openai.codex`, provider `codex`) and Claude Code in the Claude app
(provider `claude`). Muster reaches their sessions through the apps
themselves: Accessibility, deep links to the verified bundle, and the files
the apps keep. Muster does not own these sessions. It must find the exact
session the person meant, create a new one without disturbing the person's
windows or drafts, and say plainly when it cannot.

The forces are the same throughout. A label, a window title or a window
position never proves identity. A desktop app can be busy, hidden, closed or
replaced while Muster works. The person may be typing on the Mac. A
submission that may have happened is never repeated.

This record covers the life of a desktop session: finding and opening it,
creating it, its side chats, ending its idle worker, idle compaction and a
few app-specific views. Prompt routing and the delivery ledger are
[ADR 0005](0005-desktop-writers.md). The Accessibility executor, the
desktop task queue and foreground admission are
[ADR 0006](0006-accessibility-control.md). The catalog is
[ADR 0009](0009-session-catalog.md). Locked Use is
[ADR 0004](0004-locked-use.md). DeepSeek Harness and Orca create their
sessions through their own interfaces ([ADR 0012](0012-deepseek-harness.md),
[ADR 0011](0011-orca.md)).

This record consolidates the archived records listed under "Records it
replaces".

## Decision

### 1. Session identity and exact routes

- A Codex session is its thread UUID. Its exact route is
  `codex://threads/<uuid>`. A Claude Code session is listed by its CLI
  session UUID. Its desktop identity is the `local_<uuid>` file name of
  exactly one active entry in the Claude app's session registry
  (`Library/Application Support/Claude/claude-code-sessions`). Its exact
  route is `claude://code/continue?session=local_<uuid>`.
  `native_sidebar::exact_session_route` builds both; it accepts only a
  canonical UUID. (was 0039, 0040)
- Shared Rust resolves the Claude mapping before each navigation
  (`claude::desktop_navigation_id`), because resuming can change it.
  Ambiguous mappings, archived entries, other accounts, malformed or
  oversized files and incomplete reads give no route. Muster never invents a
  desktop ID by prefixing the CLI UUID. (was 0040)
- For an existing session on macOS, send the exact route once to the
  running, signature-verified process by PID under a two-second dispatch
  budget. Use a noninteractive URL event and require a sole window. A dispatch is
  navigation only. It is never retried or switched to another strategy after
  an uncertain result. The exact session surface must be verified before any
  mutation. The order of navigation strategies is
  [ADR 0006](0006-accessibility-control.md). (was 0039, 0040)
- Codex's scanned title in Shared Rust is authoritative. A viewer may refine
  only a generic placeholder. Duplicate names stay ambiguous. Identity
  discovery prunes each Codex page's descendants but visits every window and
  rejects duplicate target pages. (was 0065)

### 2. Creating a session: the operation

- `AgentNativeCreate` is a member operation. It needs
  `Agent { provider, control: true }` and writes the console. A Mac
  advertises `agent.native_create.v1` in `DeviceInfo.services`; clients check
  it first. (was 0150)
- The shared New session form offers the apps that `route::creatable()`
  returns, Claude first, then Codex, then Orca on a Mac that has it
  ([ADR 0011](0011-orca.md) §6). The client intent `NativeCreate`
  validates a reachable desktop Mac, a creatable app, an absolute directory
  and a non-blank first message. When Auto-translate is enabled, a Chinese
  prompt must first pass the draft review in [ADR 0010](0010-conversation-view.md)
  §5a. Bind authorization and the receipt to the exact reviewed text. Keep
  the original for correction if verification fails. Send one `op_request_from` with a
  fresh `op_id`. One creation runs at a time per client. (was 0150)
- The daemon ledgers one submission per `op_id` as `agent.native_create`.
  The receipt is the unique new session in the canonical directory whose
  transcript shows the exact first message. A new Codex thread may also
  use a managed worktree under the app's home when both local membership
  and its explicit project assignment identify the unique registered root.
  Require reciprocal Git administrative links to that root. Exclude all
  prior Codex sessions, retain the actual cwd and reject multiple matches.
  On an unlocked Mac the daemon
  waits up to 15 s. (was 0150)
- On a locked Mac the request runs as Locked Use operation
  `native_create = 15`. The challenge binds `op_id`, provider, directory and
  prompt, and the model and effort when set. Validation runs before any
  unlock: `op_id` at most 128 bytes, a supported app whose bundle is in the
  device's `ax_allowlist`, and an existing directory. Inside the lease the
  daemon looks for the receipt for 3 s (`IN_LEASE_RECEIPT`). After relock,
  `ReceiptWait` reads transcripts every 500 ms for up to 45 s
  (`AFTER_RECEIPT`) without touching the desktop. More than one match binds
  nothing. (was 0150; lease rules in [ADR 0004](0004-locked-use.md))
- The outcome decides the client's next step. Applied opens the new chat
  once the Mac lists it. Rejected keeps the draft. Unknown, including a
  transport error after sending, drops the draft, reloads the catalog and
  says the session may exist. Nothing is resubmitted. (was 0150)
- Muster never opens the Codex app. When no Codex process runs, creation is
  refused with `route::creation_needs_running_app` and nothing is created.
  Muster may still open the Claude app to create a Claude Code session.
  ([ADR 0005](0005-desktop-writers.md))

### 3. Creating a session: admission and windows

- Creation prefers routes that leave the person's foreground alone. In
  order: an already verified empty form for the directory; the app's own
  in-app control (Codex's project "Start new chat in" button, Claude's
  sidebar "New" button in a Code window); for Codex, the home form's project
  picker (see below); then the foreground directory route. Background routes
  use no activation, raising or URL. (was 0220, 0297)
- A window qualifies only with no sheet or in-app dialog and exactly one
  composer, which must be empty. Every retained window's composer is checked
  separately within its own scan budget. An unreadable, ambiguous or
  non-empty composer refuses navigation. (was 0065, 0220)
- A hidden provider is shown without activation for the creation and hidden
  again afterwards, unless its user brings it to the front meanwhile. A
  minimized window is not restored. (was 0220)
- Foreground admission (quiet window, handoff, input checks) is
  [ADR 0006](0006-accessibility-control.md). A creation admitted while
  another app owns the foreground goes on only while the provider stays in
  the background (`NativeConsole::creation_continues`). (was 0220; amended
  by archived 0298, now [ADR 0006](0006-accessibility-control.md))
- Codex keeps one Muster-allocated window per Codex process and daemon
  lifetime (`CODEX_WINDOW`). It is matched again in the live signed process
  before reuse. A closed window or a new process allows one replacement. A
  restored thread is never reused. The directory route
  (`codex://new?mode=codex&path=<dir>`) is dispatched only after a focus
  check on that window. (was 0183, 0189)
- Claude prefers the unique main shell, identified by its signed bundle's
  main-renderer URL, before dispatching `claude://code/new?folder=<dir>`.
  Before writing, the page must be the exact new-session page with the New
  session marker, the full directory, local mode and an empty composer.
  (was 0065, 0189)
- A covered Codex creation routes the directory once the retained window is
  focused and shows one document; it does not wait for the first composer.
  Stage logs carry elapsed time and fixed stage names only. (was 0183)
- A window may take up to 90 s (`WINDOW_STARTUP`) to show its renderer
  before navigation. Nothing is typed meanwhile and the input guard still
  applies. (was 0154)
- Codex binds creation to the selected local project: the project ID, its
  exact name and a single root equal to the directory. There is no
  name-only fallback. The project picker route searches for the unique
  exact label, presses only a unique match and pins the picker's own dialog.
  A failed selection clears what this operation typed and closes its picker.
  (was 0066, 0297)
- For a Codex sidebar creation, match the action inside its project row
  with the corresponding project menu. Accept a direct action or the
  sole child of one group, checking both directions of each edge.
  Require exactly one row whose
  title and description equal the registered local name. Other matching
  actions must sit under host-qualified rows with a matching direct
  host label or a remote globe badge. Reject duplicate or conflicting
  host labels even when a badge is present.
  Ambiguous, contradictory and remote-only results stop creation. Recheck
  the binding before the press and verify the local form after navigation.
- A migrated Codex desktop can leave its old selection null or on a
  previous local project and put
  Location alongside the project in the composer utility bar. Accept
  this form only after this operation used a registered project action
  or completed a project pick. Pin the local migration, account, local
  execution and exact single-root catalog entry across the navigation,
  options, draft and send. Require exactly one local computer entry
  among well-formed selections for the same account and workspace.
  Remote entries never prove a local choice.
  An existing label alone cannot identify a
  project. Preserve the legacy selected-project check on older builds.
  When both old selectors agree on a locally executed project, pin
  that context separately from the requested project. Require the
  recovery inspection of the live Location list before drafting and
  again after option changes. Only the unique selected This computer
  row qualifies. Reject conflicting execution preferences, a changed
  account or a changed dialog. Never change location to recover.
- If no normal in-app route exists, [ADR 0030](0030-native-ax-recovery.md)
  permits one fresh inspection of the collapsed Projects heading in a
  unique Codex window. Recheck input, the empty window and the same
  heading after the advisor answers or its project inspection times out. Reveal only this section, require
  one matching action within it and restore the heading before drafting.
  A replaced window or control, lost authority or physical input stops
  further presses.
- Claude picks a named local environment only when exactly one environment
  has `target.kind` `local` and `target.cwd` equal to the directory, extra
  folders included. Otherwise it chooses "This computer" and the exact
  folder. The environment item is found by its name whatever the menu's
  group title is in a flat menu. Cloud, remote, SSH and Other machines
  groups are excluded, and a folded "More" list is opened. With Folders
  and Repositories beside Environments, open that unique submenu once
  and match only items in its Environments group. The Recent list and
  top-level commands remain visible but cannot select a preset. (was
  0230, 0506)
- A directory the app does not list fails with `Invalid` before anything is
  submitted. Muster never opens a folder sheet or adds a project or folder.
  (was 0220)

### 4. Model and effort at creation

- The Power keyboard path requires exactly one enabled Power item and
  one unambiguous status. It does not require a clickable track.
  Only a verified child track qualifies for the separate center press.
  On a new form only, if the app reports no value for its focused
  element, require the exact window and the enabled Power item as the
  sole focused element in a complete form walk. Repeat before each key.
  A different element, an unsupported attribute or failed read never
  qualifies for this path.
- The New session form may carry a model and an effort (fields 5 and 6,
  service `agent.native_create.options.v1`). Empty keeps the app's current
  choice. Values must be short exact names. (was 0181)
- `native_options::prepare_new` sets them on the verified empty form before
  the first message. A read-back must show both, and they must still be
  shown just before sending. Keys go to the app, with a focus read-back and
  no modifiers. Claude's effort submenu opens with Right Arrow. Codex's
  Power slider moves one level per key and closes with Return on the
  focused item. (was 0181)
- Menu waits use `Step::until`: a finished read decides, the close budget is
  2 s, and a timeout reports how many reads it made. (was 0194)
- A refusal is prefixed `invalid:` or `unavailable:` and says that nothing
  was sent. DeepSeek Harness and Orca take no model or effort from Muster.
  (was 0181)

### 5. When the session's app is not running

- An operation on a desktop session whose app has no process stops before
  anything is typed. `route::app_not_running(provider, launch)` words the
  refusal and ends with "Nothing was changed." The launch origin shapes the
  words only. For a session started from the command line, the words name
  Orca's terminals as the one terminal route Muster has
  ([ADR 0011](0011-orca.md)). (was 0445)
- How a closed Codex app's thread can still take a prompt is
  [ADR 0005](0005-desktop-writers.md).

### 6. Organizing sessions in the app

- Pin, Unpin and Archive act in the app through Accessibility, in the exact
  verified session's window, under the provider authorization, the
  operation ledger and Locked Use binding. Success is reported only after
  the app's files show the change. Claude's pin state is read from
  `isStarred`. Menus are read from their own subtrees; submenus open with
  `AXShowMenu` or Right Arrow on the focused item. (was 0111)
- Muster never falls back to app-server calls, database writes, injected
  script or coordinate clicks. An unknown outcome is not retried. (was 0111)
- Section and project actions remain in the protocol, but clients send only
  Pin, Unpin and Archive. The catalog is pin-only
  ([ADR 0009](0009-session-catalog.md)). (was 0111)

### 7. Side chats

- A side chat asks a question about a desktop Code conversation without
  touching it. Its ID is `btw:<parent>:<n>`. The host keeps its questions
  and answers in Muster's own store. They never reach the parent composer or
  the app's sidebar. (was 0215)
- Each question runs in a fresh temporary fork of the parent plus at most
  the last 8 exchanges. Codex uses an ephemeral read-only app-server fork.
  Claude uses `--resume --fork-session` in print mode without tools or
  persistence. The host needs the provider's native CLI; a client needs
  Agent control for both the desktop provider and its CLI. (was 0215)
- Only side chats end. End side chat makes it read-only for good, with its
  history kept. An ordinary conversation whose app or worker exited shows
  idle and takes a message, which resumes it; a host advertises this with
  `agent.send.exited.v1`. (was 0383)
- Side chats are not listed in the catalog or its search. They appear among
  the parent's sub-sessions, and an answering side chat shows its parent as
  working. (was 0383)
- A Claude side chat starts in the parent's working folder. If that folder
  is gone, the host refuses (`agent_errors.side_chat_folder_missing`). The
  answer deadline is 60 s, plus 2 s per MiB of transcript over 10 MiB, at
  most 180 s. A question with no answer gets a typed `side_chat::NoAnswer`
  reason and one warn line with at most the first 200 characters of the
  CLI's error output, never the question or answer. (was 0536)
- A conversation from Orca's own Claude config folder gets no side chat
  ([ADR 0011](0011-orca.md)).

### 8. Desktop worker processes

- The daemon reads what the apps' own workers say about their sessions
  every three seconds, on macOS and Windows. This evidence is read-only. It
  attaches no controller and allows no input.
- Claude Code's workers register themselves in
  `~/.claude/sessions/<pid>.json`: the session, a status (`busy`, `waiting`
  or `idle`) and the worker's launch (`procStart`). A registration counts
  only for the process that has its pid and its registered launch and runs
  Claude Code's signed executable. When that process exited, or another
  launch has the pid, the worker ended. A registration that cannot be read
  or verified says nothing, and the activity stays unconfirmed. A
  registration left behind by a dead worker never outweighs the one that
  serves the session now.
- `pidDomain` names the place where a registered pid means something, and a
  host takes only its own. On a Mac it is `darwin`, and `procStart` is
  `ps lstart` in UTC, compared to the second. On Windows it is
  `win32:<host name>`, and `procStart` is the process's creation time as a
  decimal FILETIME, compared exactly. A number outside the years 1970 to
  2100, such as .NET ticks, is refused.
- A Windows signature check reads the worker's whole executable, over
  300 MB. Each file is checked once for as long as its size and write time
  stay the same. A refusal stands for ten minutes.
- On macOS, `procs::desktop_codex_workers` finds the ChatGPT app's Codex
  workers from kernel process rows (`proc_pidinfo`, `proc_pidpath`). The
  walk from a `codex` executable inside the app bundle passes at most three
  launchers and must reach the same bundle's main executable through the
  app's own helpers or Muster's relay `Contents/Helpers/muster-codex-desktop`.
  Signatures are checked only on a line that reaches the app. (was 0536)
- On Windows, a loaded Codex thread is found by its writer lock,
  `<CODEX_HOME>/thread-writer-locks/<thread id>.lock`. A pass only tries to
  read each lock, which Windows refuses while it is held. For a lock not
  seen before, Windows names the processes that have the file open. The
  answer stands while that same file stays locked and the worker runs. The
  holder counts only when it is a `codex.exe` in the official app package's
  own folder and that app's `ChatGPT.exe` started it, directly or through
  Muster's relay installed beside the daemon. A parent that is younger than
  its child is another process with a reused pid.
- While a verified worker holds a thread's rollout (on Windows, its writer
  lock), the rollout decides the thread's state; the window's approval
  prompt still outranks it. When no worker holds it, the window's evidence
  is shown again (`controller_knows_process() = true`). A refused Codex IPC
  peer is logged once per process. (was 0536)
- End process for a Claude desktop worker (macOS; `claude.toml`
  `end_process = true`): `end_desktop_process` signals only a worker whose
  registry file `~/.claude/sessions/<pid>.json` names the session, that has
  been idle at least 600 s, and whose only children are file monitors. Two
  reads must agree. It sends one SIGTERM and waits 5 s; a worker still alive
  is an unknown outcome (`END_PROCESS_NO_EXIT`) and gets nothing more. A
  Windows host never offers it: its workers register a named pipe, not the
  socket End asks for, and nothing there reads their children. It runs under
  the provider queue and the desktop lock. The operation, ledger and client
  confirmations are shared with CLI End process
  ([ADR 0008](0008-native-cli-sessions.md)). (was 0540)

### 9. Idle compaction

- Off until the Mac's owner turns it on (`muster debug idle-compact on`,
  local key `agent.idle_compact`). It applies to Claude Code conversations
  only; Codex is refused. (was 0083)
- A conversation is due when it has been idle 30 to 60 minutes. It gets
  `/compact` at most once per idle period, one conversation per tick, through
  the same provider queue, navigation and native write as a send, keeping
  any draft. Claude's command record is the receipt. (was 0083)
- Missing Accessibility or a manual Locked Use lease skips the tick. An
  unlocked Mac shows a notice at the top right and waits for a pause in
  local input. A locked Mac compacts under its own unattended Locked Use
  lease, and only when the owner allows locked control
  ([ADR 0004](0004-locked-use.md)). (was 0083; amended by archived 0087)

### 10. Composer suggestions from Claude Desktop

- For a Claude Code session, `composer_suggestion::DesktopFirst` reads the
  app's own composer suggestion before forking a prediction. It reads only
  when the Mac is unattended for 30 s, unlocked, Accessibility is granted,
  the desktop task turn is free and the session is already on screen. A
  skipped or blank read falls back to the fork. Codex goes straight to the
  fork. (was 0442; presentation in [ADR 0010](0010-conversation-view.md))

### 11. ChatGPT Dots

- One Dots home row per verified ChatGPT catalog identity, deduplicated
  across devices and preferring the local host. Opening it dispatches
  `codex://dots` to the running app's bundle and requires the page itself to
  confirm. Per-Work rows and title matching are not used. (was 0469, 0489)

### 12. Subagent states

- Shared Rust derives a desktop subagent's state from the agent service's
  turn evidence (`AgentService::subagent_turn`) and groups subagents as
  Waiting, Working, Done and Status unknown (`ChatView.subagent_groups`).
  (was 0504; presentation in [ADR 0010](0010-conversation-view.md))

## Alternatives

- Title or window-position matching for navigation or creation. Rejected:
  duplicates and stale titles exist, and a wrong window can receive a
  prompt. (was 0039, 0065, 0189)
- Prefixing a CLI UUID to make a Claude desktop ID. Rejected: the mapping
  changes on resume and can be ambiguous. (was 0040)
- Opening a folder sheet or adding a project when the app does not list the
  directory. Rejected: it changes the app's state and can attach the wrong
  folder. (was 0220)
- A per-task Codex window. Rejected: it piled up windows; one retained
  window per process replaced it. (was 0189)
- Ending ordinary conversations. Rejected: an exited worker is not an ended
  conversation, and a message resumes it. (was 0383)
- Running side questions in the parent conversation. Rejected: it changes
  the parent's history and composer. (was 0215)
- Reading worker processes with `/bin/ps`. Rejected for kernel rows: no
  subprocess and no 2 s timeout. (was 0536)
- Asking Windows who has each rollout open. Rejected: one answer takes about
  a tenth of a second, and a PC has many rollouts. The writer locks exist
  only for loaded threads and are cheap to probe.
- Listing the open files of a Windows Codex worker. Rejected: it means
  duplicating the app's handles, and asking for a pipe's name can block.

## Consequences

- Creation can wait up to 90 s for a slow window, and a held foreground
  creation waits outside the ledger. A failed route or expired lease ends the
  attempt without a fallback window. (was 0154, 0183, 0189)
- A Codex creation in a new directory needs the app to already list the
  directory as a project. A Claude creation needs the folder in the form's
  recent list or a matching environment. (was 0220, 0230)
- Claude's desktop registry layout and the apps' Accessibility trees are
  observed, not documented APIs. Changes in either fail closed and need
  recalibration ([ADR 0006](0006-accessibility-control.md)). (was 0040, 0506)
- Side chats need the provider's native CLI on the host and cost a fork per
  question. Very long Claude transcripts can still time out. (was 0215, 0536)
- The worker registry, the writer locks and the Windows call that names a
  file's holders are observed or low-level interfaces. A change in any of
  them leaves the activity unconfirmed.
- A Windows host's first pass after a Claude Code update also checks the new
  executable's signature, which reads all of it.
- End process on a Claude desktop worker stops only an idle worker with no
  background work; anything else is refused. (was 0540)
- Idle compaction may unlock a locked Mac under Locked Use when the owner
  allowed locked control. (was 0083, 0087)

## Verification

- `muster-agent/src/native_runtime.rs` tests:
  `a_background_creation_stops_only_when_the_provider_or_nobody_is_in_front`,
  `only_the_allocated_window_in_the_same_process_is_reused`,
  `project_admission_distinguishes_an_unlisted_root_from_an_ambiguous_label`,
  `the_local_environment_is_found_whatever_its_group_is_called`,
  `a_claude_environment_names_its_main_folder`,
  `desktop_receipt_requires_the_complete_expected_input`.
- `muster-agent/src/native_sidebar.rs` exact-route and row-identity tests;
  `muster-agent/src/route.rs` tests for `creatable`,
  `creation_needs_running_app` and `app_not_running`.
- `musterd/src/native_create.rs`:
  `only_window_providers_pass_the_shared_validation`,
  `options_are_exact_short_names`; `musterd/src/locked_use` tests for the
  `native_create` lease and `ReceiptWait`.
- `muster-agent/src/side_chat.rs`:
  `only_a_side_chat_ends_and_an_exited_parent_still_forks`,
  `claude_forks_without_tools_or_persistence_and_rejects_a_parent_reply`,
  `a_long_transcript_gets_more_time_up_to_three_minutes`,
  `a_failure_names_its_class_and_the_start_of_stderr`.
- `muster-agent/src/service/end_process.rs`:
  `one_sigterm_to_the_verified_worker_and_then_it_has_stopped`,
  `a_worker_still_alive_after_five_seconds_is_unknown_and_gets_nothing_more`,
  `every_mismatch_refuses_with_no_signal`.
- `muster-platform/src/macos/procs.rs`:
  `finds_the_apps_workers_under_its_helper`,
  `a_codex_the_app_did_not_start_is_not_its_worker`.
- Worker registrations: `muster-agent/src/claude_runtime.rs` tests for both
  forms, `a_windows_worker_runs_only_as_the_exact_verified_launch` and
  `a_windows_worker_is_never_offered_to_end_process`;
  `muster-agent/tests/process_state.rs`
  `claude_reply_end_does_not_end_a_busy_worker_or_its_stop_hooks` and
  `a_held_writer_lock_names_the_threads_own_rollout`.
- `muster-platform/src/windows/procs.rs`:
  `a_registration_counts_only_for_its_exact_launch_of_claude_code`,
  `a_process_that_exited_does_not_run_while_a_handle_to_it_is_open`,
  `an_executable_needs_claude_codes_signature`,
  `a_codex_worker_is_one_the_app_started_from_its_own_folder`,
  `a_writer_lock_is_read_without_taking_it`; on a device, the ignored
  read-only `lists_the_states_of_this_pcs_sessions`.
  `musterd/src/agent_bridge.rs`:
  `the_windows_scan_reports_what_a_worker_registered`.
- `muster-agent/src/idle_compact.rs`: `due_only_inside_the_warm_cache_window`,
  `one_press_per_idle_period`; `musterd/src/composer_suggestion.rs`:
  `the_gate_reads_only_an_idle_visible_session_on_an_unattended_mac`.
- Open, on installed builds and a physical device:
  - a background creation in a listed directory through each provider's
    in-app control, and a creation started from the phone;
  - Codex's model choice at creation, and model and effort at creation under
    Locked Use;
  - switching Claude's environment picker to another preset;
  - resuming an exited Claude Code session that was started from a terminal;
  - whether Claude Desktop's Tab accepts a non-empty suggestion;
  - a working Claude subagent that is then interrupted;
  - the HarmonyOS side chat entries, which were not compiled with the
    required SDK;
  - End process on an installed Claude desktop worker;
  - on Windows, a Claude Code session waiting for an approval, a host name
    longer than 15 characters, and a Codex worker behind Muster's relay.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0039](archive/0039-exact-session-navigation.md) | Recover absent Claude sidebar rows by exact session navigation | In force: §1 (single dispatch, no retry); sidebar-first order replaced by archived 0095 ([ADR 0006](0006-accessibility-control.md)) |
| [0040](archive/0040-desktop-navigation-identity.md) | Map Claude navigation to its desktop identity | In force: §1 |
| [0065](archive/0065-native-session-identity-and-warm-creation.md) | Native session identity and warm Claude creation | In force: §1, §3 |
| [0066](archive/0066-native-codex-project-identity.md) | Bind Codex creation to the selected project identity | In force: §3 |
| [0083](archive/0083-idle-compaction.md) | Compact idle Claude Code conversations once, opt-in | Amended by archived 0087 ([ADR 0004](0004-locked-use.md)): §9 |
| [0111](archive/0111-native-organization-ax-and-file-confirmation.md) | Native organization through AX with file confirmation | In force: §6; section and project actions disabled by archived 0113 ([ADR 0009](0009-session-catalog.md)) |
| [0150](archive/0150-remote-desktop-session-creation.md) | Create desktop app sessions from another device | In force: §2; the separate sheet became the shared New session form |
| [0154](archive/0154-wait-for-slow-codex-windows.md) | Wait for slow Codex windows and install 1.1.27 | In force: §3 (90 s window startup); release part has no lasting decision |
| [0181](archive/0181-native-create-model-and-effort.md) | Choose a new desktop session's model and effort before its first message | In force: §4 |
| [0183](archive/0183-locked-codex-creation-stages.md) | Route a covered Codex creation before its first composer | Amended by 0189: §3 |
| [0189](archive/0189-reuse-native-create-windows.md) | Reuse desktop windows for native session creation | In force: §3 |
| [0194](archive/0194-close-menu-read-decides.md) | A finished read decides when the model/effort menu closed | In force: §4 |
| [0215](archive/0215-side-questions.md) | Side chats are independently addressable sub-sessions | Amended by 0383, 0536: §7 |
| [0220](archive/0220-background-only-native-creation.md) | Create native sessions only while the provider is in the background | Amended by archived 0298 ([ADR 0006](0006-accessibility-control.md)) and 0297: §3 |
| [0230](archive/0230-claude-environment-by-main-folder.md) | Pick a Claude environment by its main folder, extra folders included | In force: §3 |
| [0297](archive/0297-codex-background-project-picker.md) | Select a Codex project from the background new-chat form | In force: §3 |
| [0383](archive/0383-only-side-chats-end.md) | Only side chats end; side chats live under their parent | In force: §7 |
| [0442](archive/0442-read-claude-desktop-suggestion-before-forking.md) | Read Claude Desktop's own suggestion before forking | In force: §10 |
| [0445](archive/0445-refuse-with-the-cause-when-a-sessions-app-is-not-running.md) | Refuse with the cause when a session's desktop app is not running | Amended by 0446 ([ADR 0011](0011-orca.md)): §5 |
| [0469](archive/0469-chatgpt-dots.md) | ChatGPT Dots above the Agent list | Amended by 0489: §11 |
| [0489](archive/0489-single-dots-home.md) | Show the single ChatGPT Dots home conversation | In force: §11 |
| [0504](archive/0504-subagent-states-and-groups.md) | Subagent states and groups | In force: §12 |
| [0506](archive/0506-claude-environment-menu-without-group-titles.md) | Find a Claude environment without relying on the menu's group titles | In force: §3 |
| [0536](archive/0536-codex-desktop-workers-and-side-chats-that-say-why.md) | Find the Codex desktop worker under the app's helper, and let side chats say why they cannot answer | In force: §7, §8 |

## Amendments

- 2026-12-27. A Windows host reports what the desktop apps' own workers say
  (§8). Only a Mac read them, so a client showed every Claude Code session
  of a PC as unconfirmed, also while a turn ran. The Windows forms of
  `pidDomain` and `procStart` were read from live workers: the start times
  equalled the processes' own to the last digit. `parse` takes the host it
  reads for, so a Mac still takes only a Mac's registrations. On both, a
  leftover registration no longer hides a live worker. Verified with the
  tests above, macOS and Linux type checks, and the ignored device test on
  a Windows 11 PC with Claude Code 2.1.358 and the Codex package
  26.1218.6710.0. There, six of seven Claude Code sessions showed running
  or idle, and the seventh had no worker. Of 38 Codex threads, the three
  the app had loaded showed idle. The changed daemon was not installed.

- 2026-12-25. Use the running PID for existing session URLs to avoid launching
  another instance. Focus and recheck an empty new-session editor before
  one draft write and compare its echo as on ordinary sends. Verify native
  navigation and creation tests and repeat the paired harness before promotion.

- 2026-12-24. Cover the initial prompt with the same translation choice
  as follow-up messages. Test failure before dispatch and transfer of the
  preference and context after a confirmed creation.

- 2026-12-23 — Codex created a local session in its own Git worktree.
  Check local assignment, reciprocal Git metadata and the exact initial
  turn. Reject remote, stale, projectless and mismatched candidates.

- 2026-12-23 — The current project can wrap its create action in a
  single-child group. Verify the direct and grouped shapes on a paired
  installation without accepting an arbitrary ancestor.

- 2026-12-23 — A remembered remote computer blocked directory proof
  after a successful local project press. Scope selection to the local
  entry. Test missing and duplicate local keys and mixed accounts.

- 2026-12-23 — Codex sometimes renders a host label and status icon
  without a globe. Require the exact host suffix and matching evidence.
  Test text-only, conflicting and repeated host labels.

- 2026-12-23 — Allow a guarded project read when the advisor times out
  before inspecting the heading or Location. See ADR 0030. Verify both
  routes and the selected directory with the paired harness.

- 2026-12-23 — Local and remote projects can expose identical new-chat
  actions. Resolve them by the enclosing project row on direct and
  recovered routes. Test both orders, duplicate locals, missing or
  conflicting host evidence and the remote-only case.

- 2026-12-23. A grouped Claude picker exposed only the recent list and
  category commands until Environments was pressed. Scope the existing
  preset lookup to the local submenu and reject collisions. Verified the
  two menu levels on macOS and covered a missing, remote or duplicate
  choice and the one expansion limit in Shared Rust.
- 2026-12-23. Bind compact Codex forms to an explicit project route
  and both local registries after observing a null legacy selection.
  Support recovery of a collapsed project section when no ordinary
  action is available. Cover owner and catalog conflicts, route priority
  and single-use recovery with tests.
- 2026-12-23. Accept a Power track rendered beside its keyboard item.
  Verify the live status and retain the original click restrictions.
  Exercise the sibling layout in a synthetic replay.

- 2026-12-23. The migrated project control moved while the two older
  selectors continued to name the previous project. Verify live location
  as well as the pinned catalog. Cover mismatched selectors, changed
  execution and an absent preference in routing tests.

- 2026-12-23. A background Power menu supplied the exact window and
  focused row but no application focus value. Require unique form focus
  in that case. Cover absent, failed, conflicting and out-of-scope reads.
