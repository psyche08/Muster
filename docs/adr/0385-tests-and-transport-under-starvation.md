# ADR 0385: Synchronize four flaky test groups on events and forgive local stalls in the transport

- Date: 2026-12-04
- Status: Accepted; source and tests verified, paired-device acceptance not run
- Related: architecture §3.5 ([network.md](../architecture/network.md)),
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
   for up to 15 seconds at a time: its 2-second timers fired 6 to 15
   seconds late. The magicsock driver measures how long the relay, a peer
   or its own loopback probe takes to answer. Those answers are read by
   quinn's receive task, which was not scheduled either. When the driver
   resumed first, it dropped the relay registration (`relay keepalive
   deadline expired`) or counted a missed receive probe over answers that
   were already in its socket buffer. In 15 failed runs at background QoS,
   each happened 4 times. The flow test itself failed at background QoS in
   all 15 runs, always at the step after `client.close()`: links idled out
   after 15 seconds without running, and the test's 30-second budget for
   the step ran out.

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
- After a stall, a dead relay or direct path is detected up to one stall
  later than before. While the process runs normally, detection is as
  before.
- At background QoS on a loaded Mac the end-to-end flow test still fails.
  When the process is unscheduled for 15 seconds, quinn's idle timeout
  closes its links and the test's 30-second step budget runs out. That is
  not a race in the code under test, and this change does not hide it.
- Not addressed: after pairing, an admin serves the joiner's pairing link
  without adopting it into `connections`. In the starved flow runs the
  admin logged two links to the phone that idled out together. The
  3-second service open deadline is also still wall-clock.

## Verification

Recorded in the pull request; summarized here when it lands.
