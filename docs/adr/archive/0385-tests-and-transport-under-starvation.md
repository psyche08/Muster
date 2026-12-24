# ADR 0385: Synchronize flaky tests on events and forgive local stalls in the transport

- Date: 2026-12-04
- Status: Superseded by [ADR 0001](../0001-repository-process.md) on 2026-12-18 (was: Accepted; source and tests verified, paired-device acceptance not run)
- Domain: repo-process
- Related: architecture §3.5 ([network.md](../../architecture/network.md)),
  [ADR 0004](0004-transport-recovery-and-stable-vnet-owner.md) (transport
  recovery and the loopback receive probe),
  [ADR 0014](0014-recovery-test-races.md) (fix the tests' own races),
  [ADR 0016](0016-suspend-hosted-actions-budget.md) (local runs are the only gate),
  [ADR 0380](0380-pairing-under-load-and-flaky-tests.md) (the previous round),
  [ADR 0381](0381-box-large-daemon-futures.md) (no larger test stack)

## Context

With hosted CI suspended, full local suite runs are the only landing gate.
While PRs #377 and #378 were verified, these tests failed in parallel or
low-priority runs and passed alone:

1. `musterd` `locked_use::tests::owner_joins_submission_on_local_input_or_console_change`
   and `late_agent_receipt_returns_after_relock_without_another_submission`.
2. `muster-agent` `--test native_cli`.
3. `muster-app-core` `desktop_startup::tests::a_daemon_still_coming_up_is_waited_for`.
4. The `muster-app-core` flow test at background QoS (`taskpolicy -b`): the
   relay keepalive deadline expired, links idled out, and service opens
   missed their 3-second deadline.

Each failure came from a fixed wall-clock assumption:

1. The Locked Use helper `execute()` spawned the signed request and slept
   120 ms. Most tests then sent the plugin's consume at once. The gate
   accepts a consume only after the owner has read the request and armed
   the lease, and the owner reads it on its own thread. A starved owner
   missed the 120 ms, the consume was refused, and the test panicked. With
   a 200 ms pause injected before the request reaches the owner, 20 of the
   52 `locked_use` tests fail, `late_agent_receipt…` among them.
   The input-change test also let the fake OS job sleep 500 ms between its
   two checks and expected the test to change the console in that window.
   A test thread descheduled for longer let the job submit first, which
   failed `!unlock_submitted`. A 600 ms stall injected there fails it every
   time.
   With those fixed, `late_agent_receipt…` still failed 2 of 10 runs at
   background QoS. It waited until the owner had cleared its current
   transaction and then required the console's write lock to be free. The
   owner releases that lock after it clears the transaction, when `run()`
   returns. A 100 ms pause injected between the two fails it every time.
2. `rust_runtime_owns_both_cli_protocols_and_persists_sessions` failed in 1
   of 18 runs of six parallel copies: the session's `updated_unix` after a
   restart was one second later than the value read before it. An
   interrupt returns when the provider acknowledges it. The provider then
   reports the turn's end, and the runtime journals it, cancelling the open
   prompt, with the current time. The test read `updated_unix` between the
   two, and the later write crossed a second boundary.
3. The test bound the socket 5 ms after the probe started and gave the
   probe a 20 ms budget, both on the wall clock. A 25 ms thread stall
   injected into `wait_ready` fails it and its sibling
   `missing_socket_recovers_once_and_observes_delayed_readiness`.
4. At background QoS on a loaded Mac, the test process went unscheduled
   for up to 15 seconds at a time: a log line due every 2 seconds came up
   to 15 seconds apart. The magicsock driver measures how long the relay, a peer
   or its own loopback probe takes to answer. Those answers are read by
   quinn's receive task, which was not scheduled either. When the driver
   resumed first, it dropped the relay registration (`relay keepalive
   deadline expired`) or counted a missed receive probe over answers that
   were already in its socket buffer. In 15 failed runs at background QoS,
   each happened 4 times. The flow test itself failed at background QoS in
   all 15 runs, always at the step after `client.close()`: links idled out
   after 15 seconds without running, and the test's 30-second budget for
   the step ran out.

The step after `client.close()` was meant to break the phone's chat watch
and check that messages written meanwhile arrive through reconnect and
history catch-up. It closed the client from `client_for`, but on a phone
every `client_for` opens a service stream of its own. The test closed a
new, unused stream; the watch never broke (no `session live updates
interrupted` in a passing run), and the messages arrived over the live
watch. The reconnect path the test describes was not covered.

## Decision

1. Locked Use tests wait for events.
   - The fake OS counts display guards. The owner makes one in the tick that
     arms a lease, so `execute()` returns once the count has grown. It no
     longer sleeps.
   - The input-change test holds the fake OS job between its two checks and
     never resumes it. The test changes the input or console after the job
     reports that it is waiting. Only the owner's own cancellation can then
     end the job, so the test checks that the owner sees the change, cancels
     the submission and joins it before releasing the console.
   - The late-receipt test waits with `ended()`, for both the cleared
     transaction and the free write lock. The owner's order stays as it is:
     releasing the lock first would let a new transaction install itself
     before the old one clears `current`.
   - Waits for an event the owner must produce share one 10-second bound
     (`SETTLE`). The bound turns a hang into a failure; nothing relies on
     it as a pause.
2. The native CLI test waits for the interrupted turn's boundary
   (`Turn: interrupted` from Codex, `Turn: failed` from Claude) in the
   session history before it reads `updated_unix`. It reads the history
   once, so the row and the messages come from the same journal read. The
   wait for the first turn's end now fails when it times out instead of
   continuing silently.
3. The two desktop startup tests with a late listener run on paused Tokio
   time (`start_paused`). The 5 ms bind and the 20 ms and 60 ms budgets are
   then on the runtime's clock. `muster-app-core` gains Tokio `test-util` as
   a dev-dependency only.
4. The magicsock driver forgives local stalls.
   - It ticks every 200 ms. A gap of more than 1 second (`STALL`) between
     two ticks means the process was not running.
   - On such a tick, it moves each pending answer deadline later by the gap,
     but never past now: the relay keepalive, a relay registration attempt
     (`Retry::postpone`), each direct path's last pong, and the loopback
     receive probe with its next check.
   - Time the process could not run is not held against the relay, a peer
     or the socket. A stall longer than a deadline restarts it from the
     resumed tick.

5. The flow test closes the QUIC connection from the phone to the desk,
   which the chat watch rides. The watch now ends once (`unavailable:
   closed`), retries after 1 second and catches up from history.

Product behavior is unchanged while the process runs normally. The Locked
Use gate's 250 ms observation freshness and its other fail-closed bounds
are unchanged: a stale console observation must still stop a lease.

## Alternatives

- Retry the flaky tests, raise their bounds, or raise `RUST_MIN_STACK`. These
  hide the races, and the stack size hid a real overflow before (ADR 0381).
- Lengthen `CONNECT_TIMEOUT` or the probe interval. A longer deadline still
  fails after a longer stall, and it slows detection of a relay that is
  really gone.
- Read the socket in the driver before judging a deadline. Quinn owns the
  receive path, and a second reader would race it for QUIC packets.
- Make every transport deadline stall-aware, including quinn's 15-second
  idle timeout and the 3-second service open. Quinn's timers are internal,
  and the open deadline is a Tokio timeout around three awaits. Each needs
  its own design; this change covers the deadlines the driver owns.
- Make `interrupt` wait for the turn's end. That changes what the operation
  reports to every client, and a CLI that never reports the end would need
  a timeout of its own.

## Consequences

- The four test groups no longer depend on how fast this machine schedules
  a thread, apart from the 10-second bounds that turn hangs into failures.
- The flow test now breaks the chat watch and covers its reconnect and
  history catch-up.
- After a stall, a dead relay or direct path is detected up to one stall
  later than before. While the process runs normally, detection is as
  before.
- At background QoS on a loaded Mac the end-to-end flow test still fails.
  When the process is unscheduled for 15 seconds, quinn's idle timeout
  closes its links and the test's 30-second step budget runs out. That is
  not a race in the code under test, and this change does not hide it.
- At background QoS, other `locked_use` tests can still fail when the owner
  thread is starved: the gate's fail-closed bounds (250 ms observation
  freshness, 1 s quiet cover) stop the lease, or a test's own bound on how
  promptly the owner acts runs out. Those bounds are the behavior under
  test or safety properties, and they are unchanged.
- Not addressed: after pairing, an admin serves the joiner's pairing link
  without adopting it into `connections`. In the starved flow runs the
  admin logged two links to the phone that idled out together. Links
  closed as `duplicate` or `replaced` were also seen repeating after each
  transport rebuild; the trigger is not confirmed. The 3-second service
  open deadline is still wall-clock.

## Verification

All runs used the default test stack; `RUST_MIN_STACK` was not set.

- Injected stalls. A 200 ms pause before the request reaches the owner
  fails 20 of 52 `locked_use` tests before the change and none after it.
  A 600 ms test-thread stall fails the old input-change test and not the
  new one. A 100 ms pause between clearing `current` and releasing the
  write lock fails the old late-receipt wait and not `ended()`. A 25 ms
  stall in `wait_ready` fails both old desktop startup tests and neither
  paused one. Without the stall handling,
  `a_stall_does_not_expire_an_answered_keepalive` ends `Failed`; with it,
  `Registered`. A 1.2 s pause injected before the native CLI fixture
  reports the interrupted turn did not fail the old test (shutdown ended
  the fixture first); that fix rests on the natural failure and the
  journal order above.
- Full suites: `cargo test -p muster-net -p muster-agent -p muster-app-core
  -p musterd --no-fail-fast` passed 1466 tests with 0 failures. After the
  flow test change, the `muster-app-core` suite passed again: 282 tests,
  0 failures.
- Loaded runs: each group 20 times while two full-suite loops ran beside it
  (load average 30 to 69), all 20 passed: the two named `locked_use` tests,
  all `locked_use` tests, the native CLI restart test, all `native_cli`
  tests, the desktop startup tests and the magicsock stall tests.
- Flow test: 20 of 20 with four copies in parallel and 24 of 24 with eight
  (load average up to 20). Every logged run shows the chat watch
  interrupted and caught up. A further round of eight spanned a two-hour
  system sleep and timed out in onboarding; it is not counted.
- Background QoS (`taskpolicy -b`, 10 runs each, beside the suite loops):
  10 of 10 for the two named `locked_use` tests (the late-receipt test 8 of
  10 before `ended()`), the native CLI restart test, the desktop startup
  tests and the magicsock stall tests. All `locked_use` tests and all
  `native_cli` tests passed 9 of 10; the failures are the starvation cases
  under Consequences (a fail-closed gate bound, and the CLI's 30-second
  request receipt). The flow test, run before its own change, failed 6
  of 6, with 36 stalls forgiven and no relay keepalive expiry or missed
  receive probe logged, against 4 of each in 15 runs before.
- Hosted CI is suspended (ADR 0016); no hosted check ran. Paired-device
  acceptance was not run.
