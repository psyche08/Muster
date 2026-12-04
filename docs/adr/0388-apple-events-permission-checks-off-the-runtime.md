# ADR 0388: Ask Apple Events permission off the daemon's runtime

- Date: 2026-12-04
- Status: Accepted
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
- **`latest(max_age)`** returns the latest answer without waiting. When
  the answer is older than `max_age` and nothing is in flight, it starts a
  new question in the background.
  - The only wait is for the very first answer, at most 100 ms
    (`FIRST_WAIT`). A check normally takes milliseconds, so a fresh daemon
    reports the real value and not a placeholder.
  - After one caller waited in vain, no caller waits again.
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
| `automation::iterm_request()`, `ghostty::request()` | `DeviceRequestAutomation`, on a blocking thread | `fresh(0, 60 s)`, so the owner has time to answer the consent dialog. A pending click is joined, not asked again. |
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
- A permission change shows within about 2 s, as before.
- `DeviceRequestAutomation` now answers within about 60 s per terminal app
  even when the app never does. Before, it could wait forever.
- A Ghostty command now fails after 2 s when Ghostty does not answer the
  check. Before, it hung on a blocking thread.
- A hung check keeps one thread blocked until the target app answers or
  the daemon exits. The thread does nothing else.

## Verification

### Source and tests

- `muster-platform::probe` tests, which run on every OS:
  - `an_answer_is_kept_until_it_is_older_than_the_limit`;
  - `a_question_that_never_answers_blocks_no_caller_and_is_asked_once`:
    - 64 concurrent readers return without waiting;
    - `fresh` gives up at its limit;
    - the hung question is asked exactly once;
    - its late answer reaches both readers and a waiting caller;
  - `a_runtime_whose_workers_read_a_hung_question_keeps_running`: a
    two-worker runtime spawns 32 readers of a question that never answers,
    and the runtime still completes its timers and every reader.
- `cargo test -p muster-platform -p musterd`; see the PR for results.

### Device

The device runs this branch's `local-dev` daemon (a temporary state
directory, a software signer, loopback only, the real macOS platform). It
runs on the Mac whose iTerm2 still does not answer Apple Events permission
queries. See the PR for results.

### Not verified

- A packaged, signed desktop release with this change.
- The `DeviceRequestAutomation` consent flow with a real owner click after
  this change.
