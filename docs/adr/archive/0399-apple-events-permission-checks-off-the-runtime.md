# ADR 0399: Ask Apple Events permission off the daemon's runtime

- Date: 2026-12-04
- Status: Superseded by [ADR 0018](../0018-mac-app.md) on 2026-12-18 (was: Accepted)
- Domain: apple-app
- Related: [ADR 0035](0035-native-terminal-dev.md) (native terminal hosts), [ADR 0044](0044-ghostty-creation-under-locked-use.md) (Ghostty under Locked Use); `muster-platform/src/macos/automation.rs`, `muster-platform/src/macos/ghostty.rs`, `musterd/src/network.rs` `device_state()`, `musterd/src/handler.rs` `DeviceRequestAutomation`

## Context

On a Mac running the installed desktop app, `musterd` stopped doing
anything. The process stayed alive, but it:
- answered no RPC (`muster info` timed out);
- wrote no log line for 46 minutes;
- kept no link to any member.

To users and to the app it looked as if `musterd` was not running. A
restart froze again within seconds.

A process sample showed all ten `tokio-rt-worker` threads inside
`AEDeterminePermissionToAutomateTarget`. One thread waited in `mach_msg`,
and the other nine waited on a semaphore behind it.

A standalone probe found the trigger. With iTerm2 running, the check
`AEDeterminePermissionToAutomateTarget(bundle com.googlecode.iterm2,
ask = false)` did not return within 8 s, for iTerm2's own event and for a
generic one. The same call returned at once for Dock, Finder, Ghostty and
Terminal. iTerm2's main thread was still drawing, so the app was alive but
did not answer Apple Events permission queries.

Muster's part of the failure was where it called that check:
- `device_state()` asked it synchronously, on the async worker, with no
  limit:
  - `iterm2_automation` for iTerm2;
  - `ghostty_automation` for Ghostty, when Ghostty is a terminal source.
- `device_state()` runs for every `DeviceInfo` request and every 2 s on
  each device watch. So each request and each watcher took one worker,
  until no worker was left.
- The local setup action `DeviceRequestAutomation` asked with
  `spawn_blocking`, which kept the workers free, but it had no limit
  either.
- Ghostty's AppleScript path checked again before every script, on a
  blocking thread, with no limit on the check. The 5 s limit covered only
  the script.

The check waits on the target app by design, so Muster cannot make one
check fast. It can make sure a check that never returns costs one thread
and nothing else.

## Decision

`muster-platform::probe::Probe` asks a question that may never return. It
holds:
- the question (a plain `fn`);
- the latest answer and when its question was asked;
- the start time of the question still in flight, if any.

It works as follows:
- **Asking.** A question is asked on its own named thread, `muster-probe`.
  At most one is in flight per probe. A caller never starts a second one
  while the first hangs, so a hung app costs one thread, not one per
  request.
- **`latest(max_age)`** returns the latest answer. When the answer is
  older than `max_age` and nothing is in flight, it starts a new question.
  - The caller that started the question waits for its answer, at most
    100 ms (`SHORT_WAIT`). A check normally takes milliseconds, so each
    read reports the answer of its own check, as the synchronous call
    did, and not the previous one.
  - A reader before any answer waits the same 100 ms once, so a fresh
    daemon reports a real value and not a placeholder.
  - Every other read returns at once. A question that hangs costs its
    starter one 100 ms wait, and nothing for the readers after it.
- **`record(answer)`** stores an answer learned another way as if it were
  asked now. A question already in flight does not overwrite it when it
  answers later, because an older question never replaces a newer
  answer.
- **`fresh(max_age, wait)`** returns an answer to a question asked no
  earlier than `max_age` ago, or to the one in flight. It waits at most
  `wait`, and returns `None` when none came. It blocks the caller's
  thread, so an async caller runs it on a blocking thread.
- **Logging.** A question unanswered for 10 s logs one WARN line naming the
  check, never an answer's content. When it does answer, one more WARN line
  says how long it took.

The macOS adapter keeps one `Probe` for each question, never passed to the
OS check directly:
- iTerm2, quiet and asking;
- Ghostty, quiet and asking.

`automation::permission` is no longer public outside the macOS module.
Callers use these functions:

| Function | Used by | Behavior |
| --- | --- | --- |
| `automation::iterm_status()`, `ghostty::status()` | `device_state()` | `latest(2 s)`. Before the first answer they report `unavailable`, a value the proto already defines, so clients need no change. |
| `automation::iterm_request()`, `ghostty::request()` | `DeviceRequestAutomation`, on a blocking thread | `fresh(0, 60 s)` on the asking probe, so the owner has time to answer the consent dialog. A pending click is joined, not asked again. The answer is recorded in the quiet probe, so the request's own `DeviceInfo` reply and the app's reload after it show it at once. |
| Ghostty's `script()` | before every AppleScript | `fresh(0, 2 s)` on the quiet probe. A check that does not answer stops the script with "Ghostty did not answer the Automation check within 2 s". |

These invariants stay true:
- A display read of a permission never prompts the owner.
- Only the local setup action asks.
- Ghostty is still checked before every use.
- The values remain `granted | missing | not_running | not_installed |
  unavailable`.

## Alternatives

- **Wrap each call in `spawn_blocking` with a timeout.** This frees the
  worker, but each request whose check hangs leaves one more blocking
  thread waiting forever. A watcher every 2 s would grow the blocking pool
  without bound.
- **Set an Apple Events timeout.** `AEDeterminePermissionToAutomateTarget`
  takes no timeout. The hang is inside the framework's own exchange.
- **Ask only at startup.** The owner grants or revokes the permission in
  System Settings while the daemon runs, and the app shows the change.
  A cache refreshed every 2 s keeps that.
- **Report a new `checking` value.** Older clients would render it as a
  missing permission. `unavailable` already exists, and it shows for at
  most the first 100 ms or while the app does not answer.
- **Restart iTerm2.** That clears this occurrence, not the next app that
  stops answering.

## Consequences

- An app that stops answering Apple Events no longer stops the daemon:
  - RPC, the device watch, links and logging continue.
  - The terminal authorization view keeps the last answer. A stuck check
    leaves one WARN line.
- A permission change made in System Settings shows at the next device
  watch tick, within about 2 s, as before. A grant through
  `DeviceRequestAutomation` shows in its own reply.
- `DeviceRequestAutomation` now answers within about 60 s per terminal app
  even when the app never does. Before, it could wait forever.
- A Ghostty command now fails after 2 s when Ghostty does not answer the
  check. Before, it hung on a blocking thread.
- A hung check keeps one thread blocked until the target app answers or
  the daemon exits. The thread does nothing else. An app can hold at most
  two such threads, one for the quiet check and one for the request.

## Verification

### Source and tests

- `muster-platform::probe` tests run on every OS. They wait on events,
  never on scheduling time:
  - `an_answer_is_kept_until_it_is_older_than_the_limit_then_asked_again`:
    - reads within the limit do not ask;
    - after the answer changes, a read past the limit reports the new
      answer;
    - an explicit check always asks.
  - `a_question_that_never_answers_blocks_no_caller_and_is_asked_once`:
    - only the first of 65 readers waits;
    - `fresh` gives up at its limit;
    - the hung question is asked exactly once;
    - a recorded answer shows at once, and the hung question's later,
      older answer does not replace it.
  - `a_waiting_caller_gets_the_answer_of_the_question_in_flight`.
  - `a_runtime_whose_workers_read_a_hung_question_keeps_running`: a
    two-worker runtime spawns 32 readers of a question that never answers,
    and the runtime still completes its timers and every reader.
- A temporary control test, not committed, ran the same runtime with the
  readers calling the hung question synchronously, as before this change.
  The runtime did not finish within 5 s.
- The probe tests passed 48 of 48 times in six parallel copies under
  `taskpolicy -b`.
- `cargo test -p muster-platform -p musterd` on macOS:
  - On the first commit, every test passed (musterd lib: 215).
  - On the final code, every test passed except one Locked Use timing
    test, `owner_joins_submission_on_local_input_or_console_change`,
    which failed in all 3 full-suite runs:
    - The test passed 6 of 6 times alone. It failed 1 time in 3 with only
      the `locked_use` tests running.
    - Locked Use never reads these probes.
    - With the first commit's platform code put back, it failed 1 of 2
      full-suite runs.
    - ADR 0385, on another branch, rewrites it as event-synchronized.
- `cargo clippy --tests` reports no warning in the changed files.
- On the same Mac, the musterd suite on `main` did not finish. After
  10 minutes, two `relay_text_tests` were still waiting inside
  `AEDeterminePermissionToAutomateTarget`, called from `device_state()`.
  With this change, the suite finishes in about 30 s.
- An adversarial review of the first commit found these problems, which the
  second commit fixes:
  - A read returned the previous check's answer, so changes showed one
    tick late.
  - The request's answer did not reach the display.
  - Two tests depended on scheduling time.
  - No test covered asking again after the limit.

### Device

Two daemons were observed on the same Mac:
- **The installed desktop release.** Its `musterd` froze as described
  under Context. A restart through launchd froze again within seconds,
  with all ten workers back in the same call.
- **This branch's `local-dev` daemon.** It runs with a temporary state
  directory, a software signer, loopback only and the real macOS platform.
  It ran while iTerm2 still did not answer: a standalone check of
  iTerm2's permission still hung, before and during the run. Results:
  - `muster info` against its socket returned in 0.181 s the first time,
    which includes the one 100 ms wait, then in 0.049 s and 0.047 s. The
    first commit gave 0.175, 0.049 and 0.049 s.
  - `DeviceInfo` reported `iterm2_automation: "unavailable"`.
  - A `DeviceWatch` delivered a device state every 2 s: four in 7 s.
  - A process sample showed one `muster-probe` thread waiting in
    `AEDeterminePermissionToAutomateTarget`. All ten `tokio-rt-worker`
    threads were idle.

  The example installs no logger, so the stuck-check WARN line was not
  observed there.

### Not verified

- A packaged, signed desktop release with this change.
- The `DeviceRequestAutomation` consent flow with a real owner click after
  this change.
