# ADR 0536: Find the Codex desktop worker under the app's helper, and let side chats say why they cannot answer

- Date: 2026-12-18
- Status: Superseded by [ADR 0007](../0007-native-desktop-sessions.md) on 2026-12-18 (was: Accepted; source and tests verified, HarmonyOS change uncompiled (SDK 21 on this Mac, 26 needed), signing, publication, installation and device acceptance pending)
- Domain: native-sessions
- Related: amends [ADR 0215](0215-side-questions.md) (a Claude side chat
  needs its parent's working folder) and
  [ADR 0413](0413-composer-suggestions-from-every-source.md) (the Claude
  fork skips what it cannot load); [ADR 0383](0383-only-side-chats-end.md),
  [ADR 0442](0442-read-claude-desktop-suggestion-before-forking.md),
  [ADR 0272](0272-windows-side-chat-end-confirmation.md) (the End
  confirmation HarmonyOS now follows),
  [ADR 0158](0158-queued-message-actions-and-codex-paginated-runtime.md)
  (Codex runtime evidence), [ADR 0491](0491-persistent-desktop-ipc.md)
  (the opt-in relay), [ADR 0172](0172-passive-discovery-and-catalog-cost.md)
  (cached discovery signature checks),
  [ADR 0494](0494-desktop-send-preparation.md) (route reasons),
  [ADR 0412](0412-display-strings-in-english-and-chinese.md),
  [NATIVE_CLI](../../NATIVE_CLI.md), [APP_PROFILES](../../APP_PROFILES.md),
  [DESKTOP_WRITERS](../../DESKTOP_WRITERS.md)

## Context

The owner reported (translated): "side chat, and Claude and Codex process
detection: the feature cannot be used right now". A read-only diagnosis on
the owner's Mac found the following.

1. **Claude desktop worker detection was correct.**
2. **Codex desktop worker detection found nothing.**
   `muster_platform::macos::procs::codex_runtime_files` listed processes
   with `ps -axo pid=,ppid=,comm=` and accepted a `codex` inside the
   ChatGPT bundle only when its direct parent was the ChatGPT main process.
   ChatGPT 26.1212 (`com.openai.codex`) starts its bundled
   `codex app-server` (`…/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex`)
   from its signed Node service helper `Codex (Aperitif)`. The worker that
   holds the threads' writer locks and rollouts is the main process's
   grandchild, so it was rejected and the function returned nothing. The
   opt-in relay of ADR 0491 (`Contents/Helpers/muster-codex-desktop`,
   started by that helper and starting `codex` itself) was excluded by the
   same rule. Code signing cannot tell the desktop's worker from a Homebrew
   `codex` or from the `codex app-server` musterd itself starts from the
   ChatGPT bundle: they carry the same identifier and team. Only the
   executable's path and its line of launch can.
   - On that Mac, `ps -o comm` turned out to be the launch's `argv[0]`,
     not the executable: a stale Homebrew daemon showed as `codex`, and a
     Muster helper as a relative path.
3. **Codex process state fell back to the window.** Without runtime
   evidence, the projection uses `controller.process_state()`. Codex keeps
   the default `controller_knows_process() = true`
   (`muster-agent/src/provider/mod.rs`), and
   `NativeAppController::process_state` reports only whether the ChatGPT
   main process is alive. Threads with an Accessibility controller but not
   loaded showed `running`; loaded threads without a controller showed
   `unknown`. Claude overrides the hook to `false`.
4. **Codex desktop IPC failed on identity, with no name.**
   `~/.codex/app-server-control/app-server-control.sock` was held by a stale
   Homebrew `codex app-server` daemon whose binary an upgrade had deleted.
   musterd's `codex_owner` rejected it, and the only trace was
   `skipped endpoint=managed reason=Identity`. Sends fell back to
   Accessibility.
5. **Claude side chats failed with no reason.** Claude side chats and
   composer predictions run `claude --resume <parent> --fork-session` with
   the parent's working folder as the current directory. On that Mac 199 of
   342 Claude root sessions had a deleted folder, so the spawn failed and
   the person saw only "Claude could not answer in a temporary fork".
   Neither `side_chat::available` nor app-core's `can_create_side_chat`
   looks at the folder, and they cannot: the client does not see the host's
   file system. A fixed 60-second limit applied however long the parent
   transcript was. Of 504 Claude transcript files there, the median was
   1.8 MB, 78 were over 10 MiB, 17 over 32 MiB and 7 over 70 MiB. The only
   two logged prediction failures were the same 66.1 MiB transcript (a
   timeout, then an unknown `fork` failure). The fork's stderr went to
   `/dev/null`, and side chat failures went only to the side chat's
   journal, never to `musterd.log`.
6. **The one side chat ever created there stayed empty.** About 30 seconds
   after Create, the same client sent "what changed on this branch?" as an
   ordinary send to the parent.
7. **HarmonyOS had no side chat entry.** `ChatViews.ets` read neither
   `canCreateSideChat` nor `canEndSideChat`, and the Sessions list showed
   the raw relationship token `sidechat`. Apple and Windows have both
   entries.

## Decision

### 1. Codex desktop workers (macOS)

`codex_runtime_files` asks a pure function,
`procs::desktop_codex_workers(rows, relay, signed)`, which Codex processes
are the app's workers.

- **Rows from the kernel.** Each row is a pid, its parent's pid
  (`proc_pidinfo`, through `codesign::process_info`, now `pub(super)`) and
  the executable the kernel reports (`proc_pidpath`). `/bin/ps` is no longer
  started, and its 2-second timeout goes with it. A new public
  `procs::executable(pid)` returns that path, or `None` when the process is
  gone or its file was deleted or replaced; `process_bundle` uses it.
- **Candidates.** An executable inside a `…/ChatGPT.app/Contents/` whose
  file name is `codex`.
- **The line of launch.** From the candidate's parent, the walk passes at
  most `MAX_LAUNCHERS = 3` processes and must reach the same bundle's
  `Contents/MacOS/ChatGPT`. Each process passed must be either an
  executable of that same bundle that is not a `codex` (the app's helpers),
  or Muster's own relay: `Contents/Helpers/muster-codex-desktop` in the
  bundle musterd itself runs from, compared by the kernel's path for
  musterd (`own_relay`). A musterd that does not run from an app bundle has
  no relay.
- **Rejections.** A pid of 0 or 1, a walk that comes back to the
  candidate, a parent that is not listed, a process outside the bundle
  (shell, terminal, `login`, `sshd`, musterd), another `codex`, or a line
  longer than the bound ends the walk with no worker. None of these asks
  for a signature.
- **Signatures, only on a line that reaches the app.** The main process
  must satisfy `CODEX.requirement()`. Each helper passed and the worker must
  satisfy the CODEX team requirement. The relay is known by its path only:
  only Muster's installer writes inside Muster.app, and the Rust code does
  not name Muster's own team. Checks go through
  `discovery_process_satisfies`, ADR 0172's cached check.
- The workers are sorted and deduplicated, and so are the (worker, rollout)
  pairs, since one rollout can be open on two descriptors.
- `codex exec-server`, which the main process starts itself, is still a
  worker, as before.

### 2. Codex process state keeps the window as its fallback

Codex keeps `controller_knows_process() = true`. While a verified worker
holds a thread's rollout, the rollout's activity decides; the window's
approval prompt still outranks it; the window's app exiting does not end a
thread the worker still holds; when the worker lets the thread go, or none
is found, the attached controller's evidence is shown again. A new test
pins that order. Threads the window has attached but the worker has not
loaded still show `running` while ChatGPT runs (Alternatives).

### 3. Name a refused Codex IPC peer (macOS, logging only)

When musterd's macOS `codex_owner` refuses a peer, it logs once per
process (pid and launch time; the last 16 are remembered) at warn:

```text
Codex desktop IPC peer pid=<pid> executable=<path> failed the identity check; its endpoint is not used while this process holds the socket
```

`<path>` is the kernel's executable path, or
`gone (deleted or replaced since it started)` while the process runs, or
`unknown (the process exited)`. Both endpoints can produce it. It is
written the first time any identity check refuses that process; with
Accessibility available that is usually the Codex approvals watcher
(ADR 0517) within seconds of musterd starting, so a later send's
`skipped endpoint=… reason=Identity` line has no warning beside it.
Nothing else changes; the Windows `codex_owner` is unchanged.

### 4. A Claude side chat needs its parent's folder

- `AgentService::side_operation` refuses Create (with or without a first
  question) and Ask for a Claude parent whose working folder is gone
  (`side_chat::folder_gone`: nothing is there, or it is not a directory),
  before the journal admits anything. A folder that exists but cannot be
  read (no permission, or macOS privacy protection) is not gone: the fork
  then fails to start and logs that reason. The error is `Unavailable`
  with the new catalog key `agent_errors.side_chat_folder_missing`
  ("This session's working folder no longer exists, so Claude cannot open
  the session in a temporary fork for a side chat", with zh-Hans), and
  musterd logs `side chat for session <id> (op <op>) refused: cwd missing`
  at info. End needs no folder. The folder is read under the service lock
  and checked outside it. Sessions excluded from desktop forks (Orca's own
  Claude folder) skip the check, so they keep their existing error.
- `side_chat::claude_fork` checks again before it spawns and returns
  `CwdMissing`, for a folder removed in between.
- The fork never runs in another folder: Claude finds the session to
  resume from its working folder.
- Codex parents are not checked. Muster's app-server starts without a
  working directory and forks the thread by id or rollout path; a
  `thread/fork` of a synthetic thread whose folder is missing succeeded.
- Availability is not projected to clients (Alternatives). The client
  still offers Side chat and the host refuses it with the reason.

### 5. A long Claude session gets longer to answer

A Claude side answer's deadline is `side_deadline(transcript bytes)`:
60 seconds up to 10 MiB, 2 seconds more for each MiB or part of one above
that, at most 180 seconds (66 MiB gets 172 s; 70 MiB and more get 180 s).
A timeout of a transcript over 10 MiB records the new key
`agent_errors.claude_side_question_timed_out_long_session` ("Claude did not
answer within {seconds} seconds: this session is long, so its temporary
fork loads slowly. Try again, or ask in the session itself"); a shorter one
keeps `claude_side_question_timed_out`. Codex side answers keep 60
seconds.

### 6. Claude predictions skip forks that cannot work

`prediction::ClaudeFork` starts no fork, before taking a slot or resolving
the CLI, when the transcript is over `MAX_CLAUDE_TRANSCRIPT` (32 MiB,
`unavailable:too-large`) or the working folder is gone
(`unavailable:cwd-missing`). `prediction::Request` gains
`transcript_bytes` (the catalog's transcript size) for that. musterd's
`DesktopFirst` (ADR 0442) still reads Claude Desktop's own suggestion
first; only its fallback fork is skipped. A failed spawn is now `spawn`
(it was `fork`), and `timeout` is told by kind. The 60-second prediction
deadline is unchanged.

### 7. Typed reasons, and a log line for each unanswered side question

`side_chat::NoAnswer` (`Unsupported`, `Invalid`, `Busy`, `CliMissing`,
`CwdMissing`, `Spawn(kind)`, `Exit { code, stderr }`, `Timeout`,
`Request(fork|turn)`, `Parse`, `Answer`) is the reason shared by Claude
side chats, Claude predictions and Codex side chats. Code branches on the
variant. The two places that matched the English words "timed out", and
the Codex side answer's English timeout text, are replaced by `NoAnswer`
variants, and the unused key `claude_fork_timed_out` is deleted.

Each side question without an answer leaves one warn line in
`musterd.log`:

```text
side chat <btw id> turn <n> (op <op id>): no answer from <claude|codex>: <reason>
```

`<reason>` is the variant's text, for example `cwd missing`,
`spawn error (entity not found)`, `exit code 1; stderr "<first line>"`,
`exit by signal`, `timeout after 172 s` or `codex turn request failed`.

The Claude fork's stderr is piped and read in its own task beside stdout.
It keeps the first 8 KiB, drains the rest so the CLI never blocks on a full
pipe, and waits at most 1 second after the exit. Only for an unsuccessful
exit, the first non-blank line, without control characters and cut to 200
characters, goes into the reason. A failed write to the fork's input no
longer ends the attempt early; the exit status and stderr say why. The
question, the answer, the JSON result's error text and the Codex
app-server's error text never reach the log. A Claude prediction that
exits unsuccessfully logs the same stderr line at info.

### 8. HarmonyOS side chat entries

- `ChatView`'s subtitle row ends with **Side chat** when Rust sets
  `canCreateSideChat` (it sends `SideChatAction {}`), or with a red **End
  side chat** when Rust sets `canEndSideChat`.
- End asks first, as ADR 0272 does on Windows: "End this side chat?" with
  "Its history will remain available to read." and Cancel as the default
  button. The dialog captures the Rust-issued `chat.draft.key` when it
  opens. On confirmation the shell checks that the chat screen is still
  open, `canEndSideChat` still holds and the key is unchanged, then sends
  `ComposerAction { draft { key }, action: SideChatAction { end: true } }`.
  Rust's `confirmed_child_is_open` checks the screen and the key again.
- `ComposerDraftSource.attaching` passes an intent that already carries a
  `composerAction` unchanged; Rust drops a nested one.
- Sessions and Subagents rows show `title · state` and no longer the raw
  relationship token. The core has no display label for it yet.
- Four strings in `base` and `zh_CN` (Apple's wording and translations);
  Cancel reuses `common_cancel`.

### 9. The empty side chat: no change

Tracing app-core and the daemon log found no route that sends the next
message to the parent. When the reply to Create arrives with the chat
screen in front, `update::side_chat::answer` opens the child, and from
then on `intent_agent_send` sends any text to it as a side question; a
temporary test confirmed it. On 2026-11-18 the reply arrived within
0.72 seconds of the press. Three seconds later the parent's approval card
was read again, which happens only for the open chat after it is opened or
its watch restarts. The person went back to the parent and asked there.
While a Create is in flight, the reducer would accept an ordinary send,
but `render` reports `sending` and every shell disables its send control.

## Alternatives

- **Keep `ps -o comm`, as the first draft did.** It is `argv[0]`: it can be
  relative or any text, so path checks fail, and a process could claim the
  relay's path.
- **Accept any `codex` in a ChatGPT bundle, or any whose ancestors include
  the app.** musterd starts that same bundled CLI itself (its own
  `codex app-server`, as the owner's process table showed), and a worker's
  commands can start it too. The line must pass only the app's own helpers
  or the relay.
- **Walk without a bound.** Three launchers cover the helper and the relay
  with one to spare; a longer line is not the app's, and a bound ends
  loops.
- **Check the relay's signature.** The Rust code has no Muster team id,
  and Muster is signed by more than one identity on the owner's Macs. The
  path inside the bundle musterd runs from is enough while that bundle is
  the one the relay was started from (see Consequences for an update).
- **Override `controller_knows_process` to `false` for Codex, as Claude
  does.** Tried: three muster-agent tests failed, two of them existing
  contracts (a Codex thread with a live controller and no runtime evidence
  shows running and idle; a Codex side thread waiting for an approval in
  the app shows `waiting_approval`). Without runtime evidence the
  projection would map the session to `unknown` before reading the
  window's state. Windows observes no Codex worker at all, so every Codex
  session there would be `unknown` for good. Interrupt, return-ready,
  `agent_working`, list hints and descendant activity read that
  projection, so the next ChatGPT layout change would make every Codex
  thread unknown and uninterruptible instead of falling back. The fix that
  does not regress is to call a thread not running only when a verified
  worker of the same app launch was found and does not hold it. That needs
  the worker's app identity from `codex_runtime_files` and a new
  `observe_runtime` signature, which is left for later.
- **Log the identity failure in `codex_writer::connect`.** It knows the
  endpoint but not the pid, and `muster-agent` cannot depend on
  `muster-platform` for the pid's executable.
- **Run the Claude fork in another folder.** Claude derives the project
  directory from the working folder; it would not find the session.
- **Project the missing folder to clients.** `AgentSession` has no fitting
  field; a new one needs the committed Swift and ArkTS protos regenerated,
  and clearing `cwd` would also hide files and terminals and change
  grouping. app-core computes `can_create_side_chat` without the host's
  file system.
- **One longer deadline for every side answer.** Most sessions answer in
  the old minute. The 180-second cap bounds how long a person waits and
  how long one of the two side-question slots is held.
- **Skip large predictions in `refresh_prediction`.** That would also skip
  ADR 0442's read of the desktop's own suggestion.
- **Read stdout and stderr with `join!`.** A fork that stops at the stdout
  limit keeps stderr open, so the join would wait for the deadline and
  report a timeout.
- **Open the side chat whenever the chat is anywhere on the path, toast
  when it was not opened, or refuse sends while a Create is in flight.**
  The first pulls back a person who has moved on; no evidence shows the
  other two happen. Not done.
- **A localized relationship label from Rust.** Needs a new `app.proto`
  field and regenerated Apple and HarmonyOS files; left out to keep this
  change off the protocol. Apple and Windows map the token in the shell.

## Consequences

- On ChatGPT 26.1212 the desktop's Codex worker is found again. Its open
  rollouts are runtime evidence, so a loaded thread shows `running` or
  `idle` from its rollout even without an Accessibility controller.
- A thread the window has attached but the worker has not loaded still
  shows `running` while ChatGPT runs.
- With the relay, the chain is recognized only when musterd runs from the
  installed bundle; a development musterd outside a bundle does not see it.
- Updating or reinstalling Muster while ChatGPT runs with the relay replaces
  the running relay's file: `proc_pidpath` then fails for it, or names the
  old location, so that worker is not found until ChatGPT is quit and
  reopened. Its sends still use the relay meanwhile.
- Detection reads the pid, parent and path of every process this user can
  inspect each time it runs, instead of starting `/bin/ps`. Its cost was
  not measured.
- A stale daemon holding the managed socket now leaves one warning that
  names its pid and says its file is gone. Sends still use Accessibility
  until the owner quits that daemon. A live, undeleted Homebrew
  `codex app-server` holding the socket passes the identity check (same
  identifier and team) and fails later as `NotLoaded`; that is not
  addressed.
- A Claude side chat on a session whose folder was deleted is refused at
  once, in the client's language, instead of failing after the spawn with
  the generic text. Codex side chats are unchanged. Whether Codex's
  `turn/start` also needs the folder is unverified; if it does, the failure
  is logged as `codex turn request failed`.
- A Claude side answer on a long session can take up to 3 minutes and
  holds one of the two side-question slots meanwhile.
- About 3% of the Claude sessions measured (over 32 MiB) no longer get a
  forked prediction; their state reads `unavailable:too-large`, and no
  model call is spent on a fork that would likely time out.
- Every unanswered side question can be diagnosed from `musterd.log`.
- The journal stores a failed answer as English text (as before), so the
  long-session timeout reads in English in the side chat's history. The
  folder message reaches the client in its language because it refuses
  Create and Ask synchronously.
- The 10 MiB, 2 s per MiB, 180 s and 32 MiB figures rest on one timeout
  sample and the size distribution of one Mac.
- HarmonyOS now offers Side chat and End side chat. Its Sessions rows lose
  the relationship until the core provides a label.

## Verification

### Source and tests

Commands ran in `src/muster` with
`CARGO_TARGET_DIR=/Volumes/Developer/Build/Cargo/claude-fp-sidechat CARGO_INCREMENTAL=0 MUSTER_BUILD_CACHE=/Volumes/Developer/Build/Cache`.
Results marked "rerun" were reproduced by a second, independent run on
2026-12-18; the others come from the implementation runs the same day.

- `cargo test --offline -p muster-platform --lib procs`: 12 passed
  (rerun). The new `codex_worker_tests`:
  - `finds_the_apps_workers_under_its_helper`: main process, helper,
    app-server, and the main process's own exec-server;
  - `a_codex_the_app_did_not_start_is_not_its_worker`: musterd's child, a
    daemon with parent 1, an SSH proxy, a CLI in a terminal, one a worker's
    shell started, one the worker started and one `codex-code-mode-host`
    started are all rejected without a signature check; only the app (App)
    and its helper and two workers (Team) are asked;
  - `every_process_on_the_line_is_signed`: a missing signature on the main
    process, the helper or a worker drops that line;
  - `the_relay_may_stand_between_the_helper_and_the_worker`: Muster's own
    relay passes without a signature; a relay elsewhere, or none, does
    not; helper and worker still need theirs;
  - `the_line_is_short_and_stays_in_one_bundle`: 3 launchers pass, 4 do
    not; a two-process loop, a process that is its own parent, an orphan
    and a worker of another bundle are rejected;
  - `lists_this_process_with_its_parent_and_executable` (the live libproc
    table) and `a_deleted_executable_is_gone` (the test's own copy of
    `/bin/sleep`: after the file is deleted, `executable()` is `None` while
    the process still runs).
- `cargo test --offline -p muster-platform --lib`: 158 passed, 13 ignored
  (rerun). `cargo test --offline -p muster-platform --no-fail-fast`:
  the only failure was `tests/monitors_helper.rs:241`
  `reports_name_and_point_size_for_every_online_display` ("AppKit gave
  display 11 no name"), an environment failure in files unchanged from
  `main`.
- `cargo test --offline -p muster-agent --lib side_chat`: 15 passed;
  `--lib prediction`: 6 passed; `--test prediction`: 3 passed;
  `--test process_state`: 8 passed (all rerun). New and changed tests:
  - `side_chat::tests::a_folder_is_gone_only_when_it_is_missing_or_not_a_folder`
    (a missing path, an empty path, a file and a path below a file are
    gone; a folder under a parent with mode `000` is not);
  - `side_chat::tests::a_long_transcript_gets_more_time_up_to_three_minutes`
    (0, 1.8 MB and 10 MiB: 60 s; 10 MiB + 1: 62 s; 40 MiB: 120 s;
    66 MiB: 172 s; 70 MiB, 1 GiB and `u64::MAX`: 180 s);
  - `a_failure_names_its_class_and_the_start_of_stderr` (the log line, each
    reason's text, the first stderr line's trimming);
  - `a_claude_side_chat_says_why_in_its_own_words` (the folder key, both
    timeout keys, `172 秒` and `会话很长` in zh-Hans, the generic key for
    exit, parse and spawn);
  - `a_claude_fork_says_why_it_gave_no_answer` (a Python fixture: a missing
    folder starts nothing; an exit with about 1.4 MB of stderr does not
    deadlock and keeps code 3 and the first 200 characters; a signal gives
    an exit with no code and a non-JSON answer gives `Parse`; a 1-second
    timeout ends in under 10 seconds);
  - `a_claude_parent_without_its_folder_gets_no_side_chat` (Create with and
    without a question refused and nothing journaled; Create works once the
    folder is back; Ask refused after it is removed again; End works; a
    Codex parent with a missing folder is not refused);
  - `prediction::tests::a_claude_prediction_skips_what_it_cannot_fork_in_time`
    (`cwd-missing` and `too-large` start no fork; exactly 32 MiB forks and
    times out as `timeout`);
  - `tests/prediction.rs` checks `transcript_bytes` equals the transcript's
    size;
  - `tests/process_state.rs`
    `codex_worker_evidence_comes_first_and_the_controller_remains_the_fallback`.
- `cargo test --offline -p muster-agent --no-fail-fast`: all passed (rerun):
  lib 1024 passed, 6 ignored; integration binaries catboss_live (3
  ignored), deepseek 2, desktop_chat 3, native_cli 18, prediction 3,
  process_state 8, provider_names 2, service 21 (1 ignored), subagents 9;
  doc tests 2.
- With `controller_knows_process` overridden to `false` for Codex
  (temporarily, then restored), `cargo test --offline -p muster-agent
  --no-fail-fast` failed 3 tests: `process_state.rs`
  `runtime_overrides_stale_transcript_and_late_exit_cannot_detach_new_launch`,
  `service.rs` `side_chats_are_sub_sessions_never_catalog_rows`, and the new
  process-state test.
- `cargo test --offline -p musterd --lib`: 392 passed, 9 ignored, including
  `handler::names_each_refused_codex_peer_once` (rerun).
  `cargo test --offline -p musterd --no-fail-fast`, run twice during
  implementation: all binaries passed, with no flaky `locked_use` timing
  test.
- `cargo test --offline -p muster-app-core --lib`: 502 passed, 1 ignored
  (rerun). `cargo test --offline -p muster-i18n`: 5 and 1 passed (rerun).
- `cargo clippy --offline --no-deps -p <crate> --tests -- -D warnings` is
  clean for muster-platform, muster-agent and muster-app-core (rerun). For
  musterd it stops at the existing `clippy::large_enum_variant` in
  `crates/musterd/src/locked_use/receipt.rs:11`, unchanged from `main`; with
  `-A clippy::large_enum_variant` it is clean (rerun).
- `cargo fmt -p <crate> -- --check` is clean for muster-platform,
  muster-agent, musterd and muster-app-core (rerun).
- `python3 scripts/check-i18n.py`: 22 problems, the same list as on `main`.
  `python3 scripts/check-public-content.py`: 0 findings.
  `python3 src/muster/scripts/check-layers.py`: 29 crates follow the layer
  map. `git diff --check`: clean.
- Item 6 was traced with a temporary app-core test (not kept) covering a
  reply with the chat in front, after Back, from the Files page, and a send
  during Create.

### Builds

- The Rust crates build for the macOS host in the runs above, and
  `cargo check --offline --workspace --tests` finished without errors.
  Windows was not compiled; the Windows code is unchanged, and the new
  platform functions are macOS only.
- The HarmonyOS HAP was not built: this Mac's DevEco Studio has SDK API 21,
  and the project needs 26. With SDK 21's own tools, before and after the
  change: the ArkTS parser gave 0 diagnostics; the semantic check gave the
  same 11 existing diagnostics; the ArkTS 1.1 linter gave 0; a strict
  TypeScript 4.9 check of `MusterCore` gave 0 errors; the generated
  protobufjs encoded the End intent with the field numbers of `app.proto`,
  wrapped once. Deliberate errors made each check fail. The 7 HarmonyOS
  Node tests pass; none covers the changed files.
- Apple and Windows shells are unchanged and were not built.

### Read-only runtime observations (owner's Mac, 2026-12-17 and 18)

- The process table showed ChatGPT's main process, its `Codex (Aperitif)`
  helper and the bundled `codex` under it; the exec-server directly under
  the main process; musterd's own bundled `codex`; a `codex` with parent 1;
  and one under `sshd`. `lsof` showed the helper's `codex` holding two
  rollouts, one of them the thread musterd last attached through
  Accessibility.
- A temporary ignored test calling `codex_runtime_files()` found that
  worker and both rollouts; the relay was `None`, since the test binary is
  not in a bundle.
- `proc_pidpath` of the stale daemon returned `ENOENT` while the process
  ran, so the new warning would say `gone`. `musterd.log` had
  `skipped endpoint=managed reason=Identity` on 2026-12-17 and two
  `reason=NotLoaded` lines on 2026-12-16.
- In a scratch `CODEX_HOME`, ChatGPT's bundled codex-cli 0.178.0-alpha.5
  answered `thread/fork` for a synthetic rollout whose folder existed and
  one whose folder was missing. `turn/start` was not sent: it calls a
  model.
- No real Claude or Codex session was forked or resumed.

### Signing and publication

None. No musterd, Mac app or HAP containing this change was signed,
notarized or published.

### Installation, runtime and device acceptance

None. musterd and the apps were not built for installation, installed or
restarted, so no new log line has been seen from a running daemon. After
installing, the owner should check:

- Codex rows show `running` and `idle` as ChatGPT does, including a loaded
  thread with no window attached; and, with the relay enabled and ChatGPT
  reopened after the install, the same through the relay.
- `musterd.log` names the stale daemon once (`executable=gone …`), shortly
  after musterd starts, and not again at later sends.
- Side chat on a Claude session whose folder was deleted refuses with the
  folder message in the app's language and leaves
  `side chat for session … refused: cwd missing`; on a long session it
  answers or times out with the long-session message; any other failure
  leaves a `side chat … no answer from …` line.
- HarmonyOS shows Side chat on a Codex or Claude desktop conversation, End
  side chat in a side chat with Cancel as the default, and Sessions rows
  without `sidechat`.

### Unresolved scope

- Claude Desktop's bundled CLI as a `program.rs` candidate, the Claude
  Desktop "Side chat" Accessibility region rule, and reclassifying Claude's
  `spawnedFrom.btw` forks are not part of this change.
- The "attached but not loaded" Codex false positive (Alternatives).
- The stale managed Codex daemon is the owner's to quit; a live Homebrew
  daemon holding the socket is not detected.
- The live-update "session history timed out" and "Claude Cloud token
  expired" errors in `app.log` since 2026-12-17 are not addressed.
- Ending sessions (item 8 of the owner's list) is another change.
- UX gaps seen while tracing item 6 are left open: Back from a side chat
  returns to the list, not the parent; an empty side chat shows Claude's
  generic placeholder; a reply that arrives after the person left the chat
  creates the side chat without a notice and clears a `/btw` draft.
  `intent_agent_send` also intercepts `/btw` in Claude CLI and Orca
  sessions, where the CLI's own `/btw` is refused as unavailable.
