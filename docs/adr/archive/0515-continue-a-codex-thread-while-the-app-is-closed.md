# ADR 0515: Continue a Codex thread in Muster's own app-server child while the Codex app is closed

- Date: 2026-12-16
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted; source verified, device check pending)
- Domain: desktop-send
- Related: amends [0445](0445-refuse-with-the-cause-when-a-sessions-app-is-not-running.md)
  and [0491](0491-persistent-desktop-ipc.md) for this case only;
  [0410](0410-cli-resume-on-continue.md) (the CLI runtime's child process),
  [0446](0446-send-to-a-cli-in-an-orca-terminal-through-orca.md) (Orca's
  terminal route), [0476](0476-desktop-writer.md) (the desktop writer and
  its write guard), [0494](0494-desktop-send-preparation.md) (ledgered
  preparation), [0417](0417-hourly-desktop-updates-and-phone-update-reminder.md)
  (update deferral)

## Context

A prompt sent from the phone to a Codex thread on a Mac where the Codex
desktop app is not running is refused today with the words of ADR 0445:
open the session in the Codex app and try again. The person is away from
the Mac, so the refusal ends the conversation. ADR 0491 says of the desktop
writer "never resume or take ownership", and ADR 0445 rejected resuming the
thread in Muster's own Codex child because a Codex CLI in a terminal could
be writing the same thread.

The owner decided: when the Codex app is not running and no process holds
the thread, Muster continues the thread itself, through its own
`codex app-server` child, with `thread/resume` and then `turn/start`. Muster
does not open the Codex app and does not touch any terminal. When another
process holds the thread, such as a Codex CLI in a terminal, the refusal
stays.

Codex marks the process that writes a thread. Checked against the
installed Codex CLI 0.177.4 and the 0.178.0-alpha.5 CLI the Codex app
bundles, each in a scratch `CODEX_HOME` whose model providers pointed at a
local mock Responses server (no prompt reached a real model):

- A process that has a thread loaded keeps
  `<CODEX_HOME>/thread-writer-locks/<thread-id>.lock` open and its rollout
  `.jsonl` open. Codex deletes the lock file when it lets the thread go.
  This holds for an app-server child and for a running `codex exec
  resume`. On the Mac where this was written the Codex app's own
  app-server held one such lock per loaded thread.
- A second app-server asked to `thread/resume` a held thread answers
  JSON-RPC error `-32600` with `thread <id> already has an active writer`,
  in both versions.
- `thread/resume` with only `threadId` resumes with the model provider,
  model and directory Codex recorded for the thread, even when the
  configuration's default provider differs. Passing another provider is
  refused by Codex.
- `turn/start` answers `{"turn":{"id":<uuid>,"status":"inProgress"}}` at
  once, and the turn ends with a `turn/completed` notification. The turn
  is appended to the thread's own rollout.
- A child whose input closes in the middle of a turn exits at once and
  Codex records the turn as aborted. A child stopped with `SIGTERM` after
  `turn/completed` leaves the rollout complete and the lock removed.
- A compressed `.jsonl.zst` rollout resumes: Codex writes it out as
  `.jsonl`, removes the `.zst`, and names the `.jsonl` in the resume reply.

## Decision

1. **The rule, in Shared Rust.** `muster_agent::route::closed_app_route`
   decides from facts the host gathers, in this order:
   - a provider other than Codex, or a session Orca routes (an Orca
     terminal's controller, a session only Orca reaches, Orca's Codex
     homes, or a thread whose Orca ownership is uncertain): unchanged;
   - Muster's own child still runs a turn of this thread: the prompt is
     refused as busy, "Nothing was sent.";
   - a Codex app process runs: unchanged (its app-server IPC, or its
     window, as before);
   - another process holds the thread: refused with
     `route::thread_held`'s words, in ADR 0445's shape ("Nothing was
     changed.");
   - nothing holds it: Muster continues the thread in its own child;
   - the open files cannot be read: unchanged, which is ADR 0445's
     refusal.
2. **Held.** A process other than the daemon holds the thread when it has
   the thread's writer lock, its `.jsonl` rollout or its `.jsonl.zst`
   rollout open. The macOS adapter asks `/usr/sbin/lsof -n -P -w -F p`
   about the files that exist, with a 3-second limit. `lsof` lists the
   processes that have any of them open and exits 1 when some named file
   is not open, printing nothing when none is. A named file that is gone
   is reported on standard error, so only existing files are named, and an
   answer with anything on standard error, or any other exit, is asked
   once more before the answer is "unknown".
   Muster never takes or creates the lock to test it. If Codex itself
   refuses `thread/resume` because another writer holds the thread, the
   prompt is refused with the same held words, before anything is sent.
3. **Where.** `musterd`'s send path asks only when nothing else took the
   prompt: not a plugin (Orca) session, no desktop app-server IPC writer,
   no Claude peer, a send, on a Mac that drives desktop apps. The Orca
   terminal check, the provider queue and the Locked Use gate run first,
   unchanged. A resumed send skips the Accessibility preparation and the
   foreground-window wait: Muster's child needs neither. The held and busy
   refusals are returned from the ledgered preparation, where ADR 0445's
   refusal is returned too, so a duplicate of an earlier operation gets
   that operation's outcome (ADR 0494) rather than a new refusal.
4. **The child.** `muster_agent::codex_resume::Thread::send` starts the
   Codex CLI Muster's CLI sessions use (`program::resolve`) as
   `codex app-server --listen stdio://` with `CODEX_HOME` set to the Codex
   home the thread lives in and the thread's recorded directory as its
   working directory, so it reads the same `config.toml` and model
   providers. It sends `initialize`, then `thread/resume` with only
   `threadId` and `excludeTurns`: no model, provider, directory, approval
   policy or sandbox is overridden. The reply must name the same thread.
5. **Ledger, queue and guard.** The send runs inside the same ledgered
   operation, provider queue and attachments preparation as every other
   send. It shares the session's unconfirmed-write guard with the desktop
   writer (ADR 0476): an earlier unconfirmed write refuses before any
   child starts. The guard is armed with a receipt tailing the rollout
   Codex named, and `delivery_attempt` is marked immediately before
   `turn/start`. Everything before that is a refusal that sent nothing.
   A started turn (a UUID turn id, `inProgress` or `completed`) confirms
   the write. A child that dies, times out or answers anything else leaves
   the outcome unknown under the guard, and is never asked again; the
   ledger never resends.
6. **One turn, then let go.** The child stays alive until its turn's
   `turn/completed` (or its exit), then is stopped, which releases the
   thread's lock for the app or a CLI. While it runs, another prompt to
   the thread is refused as busy, and the turn counts as running for the
   updater (ADR 0417). The child declines every request Codex makes during
   the turn: command and file approvals with `decline`, permissions with
   none, elicitations with `decline`, anything else with a JSON-RPC
   `-32601` error. Nothing is granted that no person granted.
7. **The session keeps its id.** The turn is written to the thread's own
   rollout, which the catalog already reads; the session is not listed as
   a new CLI session.

## Alternatives

- **Open the Codex app.** Rejected by the owner: it changes the person's
  desktop without being asked.
- **Resume in the CLI runtime as a Muster CLI session (ADR 0410).** That
  would list the thread a second time under a CLI id, run the CLI
  runtime's own approval policy and keep the child after the turn, holding
  the thread against the app.
- **Test the lock by taking it.** Taking it, even briefly, could itself
  keep the app or a CLI from the thread. Reading who has the files open
  changes nothing, and Codex's own resume refusal remains the
  authoritative check.
- **Pass Muster's model or provider on resume.** Codex refuses a provider
  change on resume, and the thread may use a custom provider only its own
  configuration names.
- **Surface approvals on the phone.** The approval route belongs to the
  CLI runtime's journal; this route has no journal. Declining keeps the
  turn going without granting anything. A later decision may route them.

## Consequences

- A prompt from the phone reaches a Codex thread whose app is closed, when
  nothing else has the thread open. The person sees the turn through the
  thread's rollout as before.
- A prompt to a thread that a Codex CLI has open is still refused, as
  under ADR 0445, now with words that name another process as the cause.
- While Muster's child runs a turn it holds the thread's writer lock. If
  the person opens the thread in the Codex app meanwhile, Codex refuses
  the app's writer until the turn ends.
- Approvals and questions during a continued turn are declined, so a turn
  that needs one ends without it. An interrupt from the phone is not
  routed to the child; it gets ADR 0445's refusal.
- A daemon restart (including an update the updater did not defer) stops
  the child and Codex records the turn as aborted.
- A locked Mac still needs Locked Use before a non-independent session's
  send, although this route types nothing. Lifting that is not decided
  here.
- `lsof` costs about a quarter of a second per send on this route.

## Verification

### Source and tests

- `muster-agent`:
  - `route::tests::a_closed_apps_thread_that_nothing_holds_is_continued_by_muster`:
    app running, held by another process, not held, Orca-routed, unknown
    holders, Muster's own running turn, other providers.
  - `route::tests::a_held_thread_is_refused_with_words_that_say_who_holds_it`.
  - `codex_resume::tests` against a synthetic `codex app-server` fixture
    (`tests/fixtures/codex-resume.py`): the child's `CODEX_HOME` and
    directory; `thread/resume` and `turn/start` parameters with nothing
    overridden; declined approval and unsupported request; the child
    stopped and the lock released after `turn/completed`; Codex's
    "active writer" refusal giving the held words with nothing sent; a
    child that exits or refuses after `turn/start` giving an unknown
    outcome, an unconfirmed guard that refuses the next prompt, and no
    second `turn/start`; a running turn refusing the next prompt and
    counting as running.
- `muster-platform`: `procs::tests` for the `lsof` holder probe against a
  real child process that keeps a file open, this process's own handle,
  a missing file, and `lsof`'s exit codes.
- Results on the build Mac (macOS): `cargo test -p muster-agent`, 971
  library tests and every integration test passed; `cargo test -p musterd`,
  516 passed in 24 test binaries; the five `muster-platform` `procs` tests
  passed. `cargo fmt --check` is clean. `cargo clippy --all-targets` for
  the three crates reports nothing in the changed files; its one remaining
  warning, in `musterd`'s `locked_use/receipt.rs`, is already on `main`.

### Against the real Codex CLI

With a temporary test that was not committed, `Thread::send` continued a
scratch thread through Codex CLI 0.177.4 and through the 0.178.0-alpha.5 CLI
the Codex app bundles, with a scratch `CODEX_HOME` whose configuration
named a different default provider than the thread's. In each run the turn
was acknowledged in under 0.4 seconds, the request reached the thread's own
mock provider, the prompt and `task_complete` were appended to the thread's
rollout, the child was stopped and the writer lock was gone half a second
after the send. With another app-server holding the thread, the send
returned the held words, no request reached the mock and nothing was
appended. The `lsof` command the adapter runs listed the holding child's
pid for the lock and rollout, and nothing before and after.

### Not verified

- No installed build, phone send or real Codex app on a device. The
  `musterd` wiring is macOS-only and reached by no automated test.
- No real model turn: the Codex CLI behaviour above was checked against a
  local mock Responses server only.
- Linux, Windows, Android and HarmonyOS builds were not run; the new code
  is macOS-only apart from the Shared Rust rule and words.
