# ADR 0540: End a session's idle process

- Date: 2026-12-18
- Status: Superseded by [ADR 0008](../0008-native-cli-sessions.md) on 2026-12-18 (was: Accepted; source and tests verified; Apple shell built, Windows built only with a local SDK pack pin, Android and HarmonyOS uncompiled; signing, publication, installation and device acceptance pending. The Claude desktop path ships enabled (`end_process = true` in `claude.toml`); rollback is to set it to `false` and rebuild)
- Domain: cli-sessions
- Related: amends [ADR 0212](0212-forced-mask-tiles-and-session-launch.md)
  (Muster archive of an idle CLI session ends its child),
  [ADR 0377](0377-orca-style-composer-model-and-voice.md) (opening a chat
  reads models only from a running child) and
  [ADR 0410](0410-cli-resume-on-continue.md) (still no idle reaper; End is
  manual); [ADR 0383](0383-only-side-chats-end.md) (only side chats end),
  [ADR 0272](0272-windows-side-chat-end-confirmation.md) (a confirmation
  binds the key captured when it opened),
  [ADR 0476](0476-desktop-writer.md) and
  [ADR 0517](0517-answer-codex-desktop-approvals-over-ipc.md) (Muster never
  starts, resumes or unsubscribes in ChatGPT's shared app-server),
  [ADR 0536](0536-codex-desktop-workers-and-side-chats-that-say-why.md)
  (Codex desktop rows report a running worker),
  [ADR 0412](0412-display-strings-in-english-and-chinese.md),
  [NATIVE_CLI.md](../../NATIVE_CLI.md), [APP_PROFILES.md](../../APP_PROFILES.md),
  [agent-halo.md](../../architecture/agent-halo.md)

## Context

The owner reported that the Claude and Codex desktop apps keep many
processes and that nothing releases them. A read-only look at the owner's
Mac on 2026-12-17 and 18 (`ps`, and reading Claude Code's session registry)
found four kinds of long-lived process:

- **Muster's own CLI children.** musterd starts one child per native CLI
  session: Codex `app-server --listen stdio://` or Claude Code in
  stream-json mode ([NATIVE_CLI.md](../../NATIVE_CLI.md)). A child lives until
  it exits or musterd stops; ADR 0410 says there is no idle reaper. One
  Codex child had been running for about 7.5 hours. Muster runs the `codex`
  binary bundled inside ChatGPT's app, so these children look like Codex
  desktop processes in Activity Monitor.
- **Children started only to read models.** ADR 0377 made opening a CLI
  chat read the model catalog, and that read starts a child when none
  runs. Looking at a chat left a process behind.
- **Claude desktop workers.** The Claude app runs one Claude Code worker
  per Code session it has open, under a `disclaimer --pgroup` parent, and
  keeps it after the session goes idle. Two had been idle for about 23 and
  7 hours. Each worker registers itself in `~/.claude/sessions/<pid>.json`
  with its session id, `kind`, `status`, `statusUpdatedAt`, `procStart` and
  `messagingSocketPath`.
- **Codex desktop threads.** They are served by one `codex app-server`
  under ChatGPT's Codex helper. Ending it ends every thread, and ADRs 0476
  and 0517 forbid Muster to start, resume or unsubscribe there. Since
  ADR 0536, Codex desktop rows take their process state from that worker,
  often `running`.

There was also an orphaned Codex app-server, listening on a Unix socket
with parent 1 for a few days, which maps to no session.

ADR 0383 decided that only side chats end: an ordinary session whose
process exited is idle, and its next message resumes it. So the action
cannot be "End session".

## Decision

### 1. One action: End process

- The label is "End process" / "结束进程". Apple menus use "End Process".
  Side chats keep their own "End side chat".
- End stops the operating-system process that serves one session now. The
  conversation, journal, history, pin and archive state are kept. The next
  message starts a process again: a CLI child resumes the provider's
  conversation (ADR 0410); for a Claude desktop session, the Claude app
  starts a worker when the person next uses the session (device acceptance
  pending).
- What lives only in that process ends with it. Claude Code holds a
  session's loops and scheduled tasks (`/loop`, `CronCreate` jobs and
  `ScheduleWakeup` wakeups) in the process's memory; between firings the
  process is idle, and neither its registration nor any gate shows them.
  End stops them, and the next process does not restore them. Every
  confirmation says so: "The conversation is kept, and sending a message
  starts it again. Loops and scheduled tasks in this session stop." /
  "对话会保留，发送消息时会重新启动。这个会话里的循环和定时任务会停止。"
  A CLI child's tool processes are covered in §3.
- End never interrupts. While a turn runs or a prompt waits it refuses
  with `agent_errors::END_PROCESS_FINISH_TURN_FIRST` ("Stop the current
  turn or answer its prompt first").
- End never starts a process. With none running it answers `not_running`.
- Every End confirms first, with Cancel as the default, and sends the row
  key captured when the confirmation opened, only while the same surface
  still offers that key (ADR 0272). Rust checks it again.

### 2. The host decides; the client projects

- `AgentSession.process_endable = 33` (muster.proto) is the host's evidence
  that End would act now. muster-app-core projects it as
  `AgentCatalogRow.can_end_process = 16` and, for the open chat,
  `ChatView.end_process_key = 55` (app.proto). It withholds both for an
  archived, read-only, offline, running or waiting session, for a side
  chat, for a shortcut row, while an End of that row is out
  (`State::agent_ending`) and, in the open chat, while a send is out.
- An older host never sets `process_endable`, so its rows offer nothing.
  There is no DeviceInfo marker.
- The shells send `Intent.agent_end_process = 419` (`AgentEndProcess
  { row_key }`). Rust sends `Request.agent_end_process = 352`
  (`AgentEndProcessRequest { op_id, session }`). The answer is the existing
  `OpResult`, with `result_id` `stopped` or `not_running`. App-core shows
  "Process ended. Sending a message starts it again." or "Nothing was
  running." for an applied or duplicate answer, and the host's message for
  a refusal, an error or an unknown outcome. Then it reloads the catalog.
- musterd (`agent_end_process.rs`) ledgers every End as
  `agent.end_process` and requires an operation ID
  (`daemon_errors::END_PROCESS_NEEDS_OPERATION_ID`), so a retry with the
  same ID answers from the ledger and never signals twice. The request
  needs `AgentSession` control access, and a Multica task's session is
  refused before End. Chat, Cloud and side chat sessions answer
  `daemon_errors::END_PROCESS_NOT_OFFERED` without a ledger row.
- End is not a Locked Use operation (`locked_use::operation` returns
  none): it drives no window and no Accessibility. An App session's End
  still waits out an active Locked Use transaction; a CLI session's does
  not.
- `route::Capability::EndProcess` ("ending its process") is offered by
  every CLI child Muster owns. A desktop app offers it only where its
  profile declares `[capabilities] end_process`; only `claude.toml` does.
  A cloud session never offers it, and the Windows host's send-only limit
  withholds it from desktop sessions there.

### 3. Muster's CLI children

- End runs in the CLI runtime under its `mutations` lock, as every other
  CLI operation does. It refuses while the session is busy: state
  `running`, or any item with a pending resolution, the same predicate a
  send uses.
- It removes the child from the running set before anything is awaited.
  With no child, or a dead one, it answers `not_running`. If the session
  still journals a child generation then, that child is gone (no child can
  be starting while `mutations` is held), so End clears the generation and
  the catalog stops offering End for it. The child's reader task also
  reports the exit when the last handle to the child was dropped before
  the task ran, as when a failed send drops the child it has just stopped,
  so such a generation is not left behind in the first place.
- Otherwise `Process::end` calls the existing stop, in which the reader
  sends SIGTERM to the child's process group, gives it 3 s, then sends
  SIGKILL to the group and waits; on Windows only the direct child is
  killed, as before. It then closes the child's input, so a CLI that exits
  on EOF ends sooner and, on Windows, where nothing signals it, before the
  kill; that both CLIs do so on Windows is still to be confirmed (see the
  unknowns below). A write after that fails as unavailable ("CLI process
  exited").
- A new `reaped` watch in `cli/runtime/process.rs` fires only once the
  child has been waited. End waits up to 8 s (`END_WAIT`) for it, still
  holding `mutations`, so no send starts a second child for the
  conversation while the first exits. A child not reaped by then was told
  to stop and may yet exit, so End answers `UnknownOutcome` with
  `agent_errors::END_PROCESS_CLI_NO_EXIT` ("The CLI process had not exited
  8 seconds after it was stopped"), which the ledger keeps undecided.
  Whatever End answers, the source rediscovers, so the row shows what End
  left.
- **Only the CLI's own process group is signalled.** Both CLIs start tool
  shells and helpers in their own sessions or process groups: a read-only
  `ps` on 2026-12-18 showed a Claude Code worker's Bash-tool shells and
  fsmonitor wrappers each leading its own session, and a Codex
  app-server's code-mode host in its own group. Muster never signals them.
  They are left to the CLI's own shutdown on SIGTERM or EOF, and they are
  orphaned if the CLI is SIGKILLed after 3 s. Unlike the desktop path
  (§4), End does not read a CLI child's descendants, so a background
  shell, dev server or long test the agent started ends or is orphaned
  with the CLI, and the CLI's in-process loops and scheduled tasks stop
  (§1).
- The catalog sets `process_endable` for a live child with no turn running
  and no pending prompt generation. A refresh that sees `running` or
  `waiting_approval` withdraws it until the next discovery.
- **Archive (amends ADR 0212).** A Muster archive of a CLI session first
  runs the same End (`Source::release`). A session that journals no child
  generation has no live child: `initialize` records one before a child
  serves anything, and only the child's exit clears it. Its archive gets
  `not_running` at once and takes no runtime lock, so it never waits for
  another session's send or model read; a send starting a child for it at
  that moment keeps the child, as a busy session's archive does. A busy
  session's Conflict is ignored, and it is archived with its child still
  running; any other error, an unknown outcome included, stops the
  archive. Archive of an idle CLI session asks for no End confirmation, so
  it ends the child's background work, loops and scheduled tasks as End
  does.
- **Model read on open (amends ADR 0377).** `auto_options` returns unless
  the chat's `process_state` is `running`, so opening a chat never starts a
  child. The composer's model menu (`ChatOptionsLoad`) still reads the
  catalog, starting a child if it must.

### 4. Claude desktop workers (macOS)

The desktop path exists only on macOS and only where the profile declares
`end_process`. It ships enabled in `claude.toml`. To withdraw it, set the
key to `false`, change the tests that pin Claude's declaration (for
example `profile::tests::only_claude_declares_end_process`), and rebuild.

**Offer.** A session offers End only from a runtime observation younger
than `RUNTIME_FRESHNESS` (10 s) that carries a `ClaudeWorker`. Only a
Claude registration produces one; a Codex worker's observation never
does. The worker must be interactive on its own peer socket, idle for at
least `ClaudeWorker::IDLE_FOR` (600 s), with every child read as quiet, and
nothing else may hold the session. The session must also be:

- running by the observation and idle by both the observation and the
  session state;
- a top-level Claude desktop session (`claude_peer::local_id`: launched by
  the desktop app, not hidden, not a subagent, a UUID id), not archived;
- not driven by a live plugin, with no active subagent.

musterd's process probe reads a worker's children only for a running,
idle, interactive worker.

**End.** musterd first takes the Claude app's provider queue and its
cross-daemon desktop lock (`agent_bridge::hold_without_window`), the same
FIFO and lock that Muster's sends, answers, interrupts and idle compaction
of that app take, without looking at the app's window. It holds them until
End returns, the 5 s exit wait included, so none of those operations
reaches the worker between End's checks and its signal. A queue that stays
busy for 30 s refuses End as `Rejected` before the ledger, as it refuses a
send, and a desktop lock that another daemon holds answers Busy.

Then `AgentService::end_desktop_process` runs one End at a time (the
`ending` mutex). It reads everything twice, and the second read must give
the same pid and launch time. Each read runs the session gates first, so a
session End does not cover, or one at work, refuses before any process is
read. Then come steps 2 to 6, and last, step 7, what a new turn changes:

1. Session gates. The session exists, the profile declares End, and it is
   a top-level Claude desktop session (`local_id`), not archived, in Code
   mode and not read-only. Orca neither owns it nor may own it, and no
   plugin drives it. No prompt, question or queued message waits, the last
   reply does not ask the person something (`awaits_person`), and no
   desktop write is unconfirmed. It is not running or waiting, and no
   subagent is active.
2. Registry (`claude_peer::scan_registry`). The folder must be private and
   readable. More than 4096 entries, or any registration that fails the
   owner check or does not parse, refuses. The pid comes from the file
   name. No folder means `not_running`. Exactly one registration may name
   the session.
3. Registration. The existing identity rules hold (`pidDomain` `darwin`,
   `entrypoint` `claude-desktop`, a UUID session id, a parsable
   `procStart`). `kind` is `interactive`, `messagingSocketPath` is
   `/tmp/cc-socks/<pid>.sock`, `status` is `idle` (`busy` or `waiting`
   gives FINISH_TURN_FIRST), and `statusUpdatedAt` is at least 600 s ago.
4. The pid is above 1, fits a positive `pid_t`, and is not Muster's own.
5. Kernel. `codesign::claude_desktop_worker(pid)` confirms Claude Code's
   signed worker under the Claude app with a stable lineage. Its launch
   time must equal `procStart` to the second.
6. Children (`terminate::worker_children_quiet`). Each child must be
   Claude Code's git fsmonitor wrapper: a system shell (`/bin/sh`,
   `/bin/bash`, `/bin/dash` or `/bin/zsh`) with `argv[0]` `/bin/sh`,
   running exactly the wrapper script, around `git` with only allowed
   global flags and `fsmonitor--daemon run`. Arguments are read with
   `KERN_PROCARGS2`. Any other child gives
   `agent_errors::END_PROCESS_BACKGROUND_WORK`. A child that cannot be
   read, or more than 1024 children, gives
   `agent_errors::END_PROCESS_NOT_VERIFIED`.
7. Again: the session gates of step 1, then the registry. Exactly one
   registration must still name the session, for the same process (pid
   and `procStart`), still `idle` for at least 600 s and with the same
   `statusUpdatedAt`. A turn under way gives FINISH_TURN_FIRST; one that
   began and ended in between gives NOT_VERIFIED.

The second read runs in the same blocking call as the signal: right after
its last check, `terminate::terminate_worker(pid)` sends one SIGTERM to the
worker's own pid. `ESRCH` answers `not_running`; any other error is not
verified. End polls every 100 ms for up to 5 s whether that launch still
runs. A worker still alive after that is `UnknownOutcome` with
`agent_errors::END_PROCESS_NO_EXIT` ("Claude Code did not exit within 5
seconds; Muster sent no further signal"), which the ledger keeps undecided.
Once it exits, its runtime observation is dropped, the `ending` mutex is
released, and the catalog is rescanned, so the row stops offering End; the
answer is `stopped`. Nothing reads the registry at that point: musterd's
next process probe, every 3 s, reads it again.

A turn the person starts in the Claude app itself between that last
registry read and the signal is still not seen. That window is now a few
comparisons and one system call; Muster's own operations on the app take
turns with End.

End never signals a process group, pid 0 or 1, Muster itself, the Claude
app, the `disclaimer` parent or any Codex process. It never sends SIGKILL
or a second signal. Every doubt refuses before the signal and sends none.

### 5. Shells

- **Apple.** The row context menu, the chat's "…" menu on iOS and, on the
  Mac, a power button in the session title bar
  (`session-chrome-end-process`).
  `View.endProcessConfirmation` shows "End this session's process?", a
  destructive "End Process" and "Cancel" with
  `.keyboardShortcut(.defaultAction)`. A change to the offer closes it.
  iOS list rows have no swipe action.
- **Windows.** The row menu (`AgentRowMenu.Populate` takes a `confirmEnd`
  callback) and a chat action. `Desktop.ConfirmEndProcess` shows an
  OK/Cancel message box with Cancel as the default button and checks the
  key before and after it.
- **Android.** The chat menu only, with an `AlertDialog` whose Cancel
  requests focus. Compose's `AlertDialog` has no default-button API. There
  is no row menu.
- **HarmonyOS.** The row menu and the chat menu share `confirmEndProcess`:
  Cancel is the primary button with `defaultFocus`, and End is red.
- Each shell keeps the confirmation title and body in its own string table
  (xcstrings, resx, `strings.xml`, `string.json`), in English and
  Simplified Chinese. The body is the same everywhere and says that loops
  and scheduled tasks in the session stop (§1); in the xcstrings the
  English body is the key. The Rust catalog holds the label used in toasts
  (`sessions::END_PROCESS`), the two toasts and the error texts.

## Alternatives

- **An automatic idle reaper.** Rejected: it reverses ADR 0410 without
  anyone asking, and a person's next message would pay a cold start they
  did not choose.
- **Bulk "End idle".** Deferred: one confirmation cannot show each
  worker's fresh state, and each needs its own verification right before
  its signal.
- **Calling it "End session".** Rejected: only side chats end (ADR 0383).
- **A DeviceInfo marker.** Rejected: the per-session `process_endable`
  field already tells an older host apart.
- **Ending the Codex app-server.** Rejected: it serves every Codex desktop
  thread, and ADRs 0476 and 0517 keep Muster out of its lifecycle.
- **Signalling the worker's process group, or escalating to SIGKILL.**
  Rejected: Muster did not create that group and cannot verify each of its
  members right before a signal, and SIGKILL would deny the worker its own
  cleanup.
- **Trusting the observation that offered End.** Rejected: the offer is a
  hint up to 10 s old. End reads the registry and the kernel again, twice.
- **Stopping the child after every model read.** Deferred in favour of not
  reading models on open unless the child already runs.
- **Shipping the desktop path off until device acceptance.** Not chosen:
  the Claude desktop workers were the longest-lived idle processes found,
  every doubt refuses before the signal, and the profile key withdraws the
  path in one place.
- **Refusing End while a session has a live loop or scheduled task.**
  Deferred: neither the registration nor the process shows them, and
  reading the transcript for a `CronCreate` with no later `CronDelete`
  would be a guess. The confirmation says that they stop instead.
- **Reading a CLI child's descendants before End or Archive.** Deferred:
  refusing End, or skipping it inside Archive, when the child has
  descendants outside its process group, as the desktop path refuses
  background work, is a possible follow-up. For now the CLI's tools are
  left to its own shutdown, and this ADR and NATIVE_CLI.md say so.

## Consequences

- A person can release idle processes one session at a time. The next
  message pays a cold start: a CLI handshake and resume, or a new Claude
  Code worker.
- Archiving a CLI session in Muster now also ends its idle child.
- Loops and scheduled tasks held in a session's process stop when End, or
  an Archive of an idle CLI session, ends it, and they are not restored.
- A CLI child's tool processes run in their own groups and are not
  signalled: they end through the CLI's own shutdown, or are orphaned when
  the CLI is SIGKILLed after 3 s. Archive of an idle CLI session now does
  the same to its background work, where it used to leave every process
  alone.
- A CLI End holds the runtime's `mutations` lock until the child is
  reaped, so other CLI sessions' operations wait behind it: normally well
  under 3 s, at most the 8 s wait.
- A desktop End holds the Claude app's provider queue for its checks and
  its 5 s exit wait, so Muster's sends and other operations on that app
  wait behind it; End itself waits up to 30 s behind them.
- Opening a CLI chat whose child is not running no longer reads the model
  catalog; that waits until the person opens the model menu.
- The desktop path depends on Claude Code's undocumented registry format
  and fsmonitor wrapper script. A change to either fails closed: End is
  not offered or is refused, and nothing is signalled.
- Workers with MCP servers, shells or other children never qualify under
  the strict children rule.
- A small pid-reuse window remains between the second verification's last
  check and `kill`; macOS has no pidfd. The launch-time, signature and
  lineage checks narrow it, and the signal follows that check in the same
  blocking call.
- A CLI child that exits by itself still has its group left unsignalled,
  and Windows still kills only the direct child (both as before).
- Codex desktop rows never show End.

## Verification

### Source and tests

Commands ran in `src/muster` on 2026-12-18 with
`CARGO_TARGET_DIR=/Volumes/Developer/Build/Cargo/claude-fp-endprocess CARGO_INCREMENTAL=0 MUSTER_BUILD_CACHE=/Volumes/Developer/Build/Cache`,
one at a time. The counts below come from runs after the last code
change.

- `cargo fmt --check -p muster-proto -p muster-platform -p muster-agent -p musterd -p muster-app-core -p muster-i18n`:
  clean.
- `cargo test --offline --no-fail-fast -p muster-proto`: 34 passed (lib 30,
  framing 3, retired_agent_cli 1). New:
  `locked_use::tests::end_process_is_not_a_locked_use_operation`.
- `cargo test --offline --no-fail-fast -p muster-platform --lib`: 162
  passed, 13 ignored (one existing test runs the test binary again for a
  single test, which reports 1 more pass). The integration tests were not
  run; `tests/monitors_helper.rs` fails on this Mac for environment
  reasons, as ADR 0536 records. New, in `macos::terminate`, signalling
  only processes the test spawned:
  - `only_the_fsmonitor_wrapper_run_by_a_system_shell_is_quiet`;
  - `reads_procargs2_and_refuses_what_does_not_add_up`;
  - `a_wrapper_replica_reads_quiet_and_a_shell_child_does_not`;
  - `one_sigterm_ends_a_test_owned_process_and_the_guards_refuse_the_rest`.
- `cargo test --offline --no-fail-fast -p muster-agent`: 1117 passed, 10
  ignored, none failed. Lib 1048 passed, 6 ignored; integration
  catboss_live (3 ignored), deepseek 2, desktop_chat 3, native_cli 18,
  prediction 3, process_state 8, provider_names 2, service 22 (1 ignored),
  subagents 9; doc tests 2. New tests:
  - `route`: `end_process_is_offered_for_cli_children_and_where_a_profile_declares_it`
    and `every_capability_has_its_own_bit`; `profile`:
    `only_claude_declares_end_process`;
  - `cli::runtime::process`: `a_stopped_child_is_reaped_with_its_process_group`,
    `a_child_that_exits_by_itself_is_reaped`,
    `ending_a_child_closes_its_input` (a child that ignores SIGTERM exits
    on EOF, not by SIGKILL), `a_closed_input_refuses_writes` and
    `a_child_that_outlives_the_wait_is_an_unknown_outcome`;
  - `cli::runtime`: `end_process_stops_an_idle_child_and_the_next_message_resumes_it`
    (Codex and Claude fixtures), `end_process_never_starts_a_child_and_waits_for_a_running_turn`,
    `end_process_and_a_send_take_turns`,
    `a_child_dropped_before_its_reader_runs_is_not_offered_to_end`,
    `end_process_clears_the_generation_of_a_child_that_is_gone` and
    `releasing_a_session_with_no_child_waits_for_nothing`;
  - `tests/service.rs`: `archiving_a_cli_session_ends_its_child_only_when_idle`;
  - `claude_runtime`: `reads_kind_socket_and_idle_time_and_fails_closed`;
    `claude_peer::writer`: `registry_scan_reads_only_owned_registrations_of_the_session`;
  - `service::projection`: `end_process_is_offered_only_from_a_fresh_claude_worker_registration`
    (23 refused cases, among them a running Codex worker and a Codex
    session carrying a worker; a subagent at work withholds End from the
    row);
  - `service::end_process`, with injected `EndDeps`, a temporary registry
    and the fixture pid 777777: `one_sigterm_to_the_verified_worker_and_then_it_has_stopped`,
    `ends_at_once_send_one_signal`,
    `a_worker_still_alive_after_five_seconds_is_unknown_and_gets_nothing_more`,
    `nothing_registered_or_gone_before_the_signal_is_not_running`,
    `every_mismatch_refuses_with_no_signal` (20 cases, each with its
    expected error and no signal),
    `a_turn_that_starts_during_the_second_read_refuses_with_no_signal`
    (a desktop write, an observed turn, a busy registration and a new
    `statusUpdatedAt`, each made while the second read checks the
    children) and `the_session_gates_come_first`.
- `cargo test --offline --no-fail-fast -p musterd`: 555 passed, 12 ignored,
  none failed, over 25 binaries; no `locked_use` timing test failed in this
  run. Lib 398 passed, 9 ignored. New: in `handler::end_process_tests`,
  `end_process_is_session_control_and_never_a_locked_use_operation`,
  `only_cli_and_cloud_sessions_skip_the_console_and_others_are_refused_unledgered`,
  `a_desktop_session_is_ended_only_where_its_profile_declares_it`,
  `a_desktop_end_waits_for_a_send_in_the_provider_queue` (End waits for
  a send holding the queue and writes no ledger row meanwhile; a queue
  timeout answers Rejected with no ledger row; the in-process FIFO only,
  since the test platform has no cross-daemon lock),
  `a_multica_task_session_is_refused_before_end` and
  `an_app_session_waits_out_a_locked_use_transaction_and_a_cli_session_does_not`;
  and `tests/end_process.rs`
  `a_phone_ends_an_idle_cli_child_once_per_operation_and_archive_ends_only_an_idle_one`
  (a duplicate operation ID stops nothing more, a missing one is invalid,
  a waiting prompt is refused and keeps the child, a Multica session is
  refused and not ledgered, Archive ends an idle child and leaves a busy
  one).
- `cargo test --offline --no-fail-fast -p muster-app-core`: 546 passed, 1
  ignored (lib 509 passed, 1 ignored; chat_watch 11, desktop_chats 10,
  flow 3, multica_install 2, questions 6, remote_workspace 5). New:
  `catalog::tests::end_process_is_offered_only_where_the_host_says_it_would_act`,
  `render::tests::the_open_chat_offers_end_process_by_its_row_key`,
  `desktop_chats::tests::opening_a_cli_chat_reads_models_only_while_its_child_runs`,
  and in `update::end_process`
  `end_sends_one_request_with_an_operation_id_and_says_what_happened`,
  `a_refusal_or_an_unknown_outcome_shows_the_hosts_words`,
  `an_error_is_shown_and_the_row_is_offered_again` and
  `a_row_missing_or_no_longer_offered_sends_nothing`.
- `cargo test --offline --no-fail-fast -p muster-i18n`: 6 passed.
- `cargo check --offline --workspace --tests`: finished without errors.
- `cargo clippy --offline --no-deps -p <crate> --tests -- -D warnings` is
  clean for muster-proto, muster-platform, muster-agent, muster-app-core
  and muster-i18n. For musterd it is clean with
  `-A clippy::large_enum_variant`, the existing finding in
  `crates/musterd/src/locked_use/receipt.rs` that ADR 0536 records.
- `python3 scripts/check-i18n.py`: 22 problems, the same count as `main`.
  It was 24 until the two unused Rust keys for the confirmation title and
  body were removed; the shells own those strings.
  `python3 scripts/check-public-content.py`: 0 findings.
  `python3 src/muster/scripts/check-layers.py`: 29 crates follow the layer
  map. `git diff --check`: clean.
- `scripts/check-adr.sh origin/main` checks only the committed branch diff,
  so it can pass only once this change is committed.
- The proto numbers were checked free on every remote ref on 2026-12-18,
  before editing.

### Builds

- The Rust crates build for the macOS host in the runs above. For
  Windows, `cargo check --offline --keep-going --target x86_64-pc-windows-gnu -p muster-agent -p musterd --lib --tests`
  ran with rustup's stable toolchain and a stub C compiler (a check only;
  nothing was linked). It reported one error, E0599 in a test in
  `muster-agent/src/orca_ide/live/terminal.rs`, a file this change does
  not touch, and none of its warnings is in a file of this change; musterd,
  its non-macOS `desktop_worker` stub included, checked without errors.
  Other crates and other non-macOS targets were not cross-checked.
- Generated protos. Swift: the committed `app.pb.swift` and
  `muster.pb.swift` are what `src/native/apple/MusterApp/scripts/gen-protos.sh`
  writes from this change's protos with protoc 31.1 and protoc-gen-swift
  1.38.1 (the version in `Package.resolved`), run again after the ADR was
  renumbered to 0540. A scratch regeneration gives them byte for byte, and
  the base commit's protos give the base commit's files byte for byte. So
  the Swift diff (+99/-3 and +100/-2) is exactly what the new fields
  generate; the removed lines are the `_protobuf_nameMap` lines of the
  five extended messages. HarmonyOS: the
  committed `muster.js` and `muster.d.ts` predate later proto changes, so
  the generator was not run over them. pbjs from protobufjs-cli 1.3.3,
  run into a scratch folder on the base and on the new protos, gives
  +362/-4 and +142/-2. The committed diff has the same counts, and its
  lines match except the 4 and 2 oneof member lists. Those differ from the
  stale committed lines only by `agentEndProcess`. The only new
  identifiers are `AgentEndProcess`, `AgentEndProcessRequest`,
  `IAgentEndProcess`, `IAgentEndProcessRequest`, `agentEndProcess`,
  `canEndProcess`, `endProcessKey` and `processEndable`, and none is
  dropped.
- Apple: an offline SwiftPM build (`--disable-automatic-resolution`, with
  network git refused) of the `MusterUI` target, which includes
  `MusterCore`, succeeded for macOS and for the iOS Simulator with 0
  warnings and 0 errors, last after the confirmation body changed. The
  xcstrings file parses as JSON and its keys stay in ASCII order. The Xcode app targets were not built, and the
  Swift tests were not run: they need `libmuster_ffi`.
- Windows: a Debug `dotnet build` of the app and of the
  `windows-agent-catalog` test harness succeeded offline only with a local,
  uncommitted MSBuild override. It pinned the .NET 10 targeting packs to
  the 10.0.15 packs in this Mac's cache, because the installed SDK asks for
  10.0.16. The app was built again after the confirmation body changed;
  the harness, whose sources did not change since, was not. The harness
  was compiled, not run (WinForms needs Windows), and no
  `dotnet publish -c Release -r win-x64` was made.
- Android was not compiled: this Mac has no Gradle or `kotlinc`. The
  Kotlin change was checked by reading it only, and both `strings.xml`
  files pass `xmllint --noout`.
- The HarmonyOS HAP was not built: this Mac's DevEco Studio has SDK API
  21, and the project needs 26. With SDK 21's own tools, before and after
  the change:
  - the ArkTS parser gave 0 diagnostics for the changed files;
  - the semantic check gave the same 13 existing diagnostics for 4 files,
    and the same 22 for 9 files;
  - the ArkTS 1.1 linter gave 0 for the 4 files, and the same 1 existing
    diagnostic for the 9 files;
  - a strict TypeScript 4.9.5 check of `MusterCore` with a caller of the
    new method gave 0 errors;
  - the generated protobufjs encoded the new intent with tag `9a1a` (field
    419) and `0a` (`row_key`), `can_end_process` as `800101` and
    `end_process_key` with tag `ba03`.
  Deliberate errors made each check fail. The 7 HarmonyOS Node test files
  (63 tests) pass; none covers the changed files. After the confirmation
  body changed, both `string.json` files parse as JSON with no duplicate
  names, and their names differ only by the existing `entry_desc` and
  `module_desc`, as on the base commit.

### Signing and publication

None. No musterd, Mac app, Windows app, APK or HAP containing this change
was signed, notarized or published.

### Installation, runtime and device acceptance

None. Nothing was installed or restarted, and no real Claude, Codex,
ChatGPT or Orca process was signalled, forked, resumed or sent input. The
tests signal only processes they spawn themselves (the `native-cli.py`
fixture, `sleep` and `sh`), and the desktop tests use injected `EndDeps`
with a temporary registry folder.

Still unknown, and to be answered on a device:

- How the Claude app reacts when an idle worker gets SIGTERM: an error
  banner, an immediate respawn (which would make End pointless), or a
  respawn when the session is reopened, with its full history.
- Whether the `disclaimer --pgroup` parent exits with the worker, and
  whether the fsmonitor wrappers exit when their stdin closes.
- Whether Muster's next send to that session reattaches through the
  existing path (ADR 0383).
- Whether musterd, as installed, can read `KERN_PROCARGS2` for the
  wrapper children. If it cannot, End is never offered; it fails closed.
- How Windows CLI grandchildren behave when only the direct child is
  killed, and whether both CLIs exit on Windows when End closes their
  input, before the kill.
- What a CLI End or an Archive of an idle CLI session does to tool
  processes the CLI started in their own groups, such as a
  `run_in_background` shell or a dev server: the CLI's own shutdown may
  stop them, or they may outlive it.

After installing, the owner should check:

1. A Codex CLI session: send, wait for idle, then End. Its
   `codex app-server --listen stdio://` child of musterd is gone, the row
   no longer offers End, and the next message resumes the same thread.
2. The same for a Claude Code CLI session: the next message resumes it
   under the same session id.
3. Open a CLI chat whose child is not running: no child appears. Opening
   the model menu starts one, and End is then offered. Archive of an idle
   CLI session removes its child. Note what happens to a background
   process the agent started in that session.
4. A Claude desktop session idle for more than 10 minutes: End from
   Muster. The worker, its `disclaimer` parent and its fsmonitor wrappers
   exit. Note what the Claude app shows. Reopen and continue the session
   in the Claude app, and send to it from Muster.
5. A busy worker, or one with a Bash-tool shell child, is not offered End,
   and a forced request is refused with no signal.
6. Codex desktop rows never show End.
7. Windows, HarmonyOS and Android show the items and confirmations, with
   Cancel as the default.
8. Decide what to do about any orphaned Codex app-server with parent 1.
   Muster never touches it.

If item 4 or 5 fails, set `end_process = false` in
`src/muster/crates/muster-agent/profiles/claude.toml`, change the tests
that pin Claude's declaration, rebuild, and ship End for CLI children
only.

### Unresolved scope

- Bulk End, an automatic reaper, a `muster` CLI subcommand and an Android
  row menu are not part of this change.
- Codex desktop rows show no hint explaining why they offer no End.
- After End, a CLI row shows its last turn's outcome. With none recorded,
  both its state and process state are `unknown`, and it reads
  "unconfirmed", as after a daemon restart, rather than idle with the
  resume hint.
- A registration whose process has already exited reads as not verified
  rather than not running: the kernel check fails before a signal could
  report `ESRCH`.
- `awaits_person` may withhold End from a session whose last reply only
  looks like a question.
- The shells' confirmations (the default button, closing when the offer
  changes, the key check on confirm) have no automated tests.
- After a CLI End's unknown outcome, the child is already out of the
  running set and nothing marks the session as still ending, so a later
  send can start a second child while the first still exits.
- Neither path detects a session's loops or scheduled tasks; the
  confirmation warns instead (see Alternatives). Archive of an idle CLI
  session shows no such warning.
- The CLI path does not read the child's descendants (see Alternatives).
