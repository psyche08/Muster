# ADR 0380: Make pairing robust to load and fix three flaky tests

- Date: 2026-12-04
- Status: Superseded by [ADR 0001](../0001-repository-process.md) on 2026-12-18 (was: Accepted; source and tests verified, paired-device acceptance not run)
- Domain: repo-process
- Related: architecture §3.4 ([identity-and-trust.md](../../architecture/identity-and-trust.md)),
  [ADR 0218](0218-removed-device-readd.md) (a removed device may rejoin),
  [ADR 0014](0014-recovery-test-races.md) (fix the tests' own races),
  [ADR 0016](0016-suspend-hosted-actions-budget.md) (local runs are the only gate)

## Context

With hosted CI suspended, full local suite runs are the only landing gate.
Three tests failed intermittently there and passed when rerun alone. Two of
them exposed product races in pairing; the third was a race in the test.

1. `musterd/tests/pair.rs` `create_invite_join_approve_call_and_remove`
   timed out waiting for the removed device's second join to reach the
   admin. It failed on the first run alone on `origin/main` (59ed08fa), so
   it was not caused by the change that exposed it. The test discarded the
   join's result; capturing it showed the join ending in under a second with
   `service accept: connection lost` and, once that was fixed, with
   `connect (3 seconds)`:
   - Absorbing its own removal makes a device schedule membership
     enforcement after the roster push (`Node::announce`, up to 700 ms
     later). A join started in that window dials the admin and adopts the
     pairing link into `connections`. The pending enforcement then finds the
     admin missing from the now empty roster and closes the link while the
     pairing request is still on it.
   - The joiner reused its link to the admin from the lost membership, which
     the admin was closing. Once that link was retired, the joiner still
     dialed the admin's direct address. When the admin applied the removal
     it forgot this device's path, so it drops direct packets from it. The
     dial only fell back to the relay after the 3-second connect deadline.
2. `muster-app-core/tests/flow.rs` `desktop_invites_phone_and_each_device_owns_its_policy`
   timed out after 30 seconds waiting for the desktop to see the phone's
   join. The phone had already failed. A joiner switches to the invite's
   relay, and `reconfigure_relay` returns as soon as the new transport
   exists, while relay registration is still under way. The relay drops
   frames from senders it has not registered (`sender_id` misses count as
   `dropped`), so the first QUIC Initial of the pairing dial was always lost.
   The dial then waited for a retransmission inside its 3-second deadline.
   Alone this cost about 1 second: the desktop saw the join about 1040 ms
   after the phone reported `waiting_approval`. On a loaded host, the
   remaining budget was not enough for the handshake. The join then failed
   with no retry, and the test kept waiting for a join that could no longer
   arrive. Running the test at background QoS (`taskpolicy -b`) next to the
   suite reproduces this.
3. `muster-agent` `polling_regressions::slow_poll_releases_catalog_and_cannot_overwrite_replaced_viewer`
   timed out in a 2-second `recv_timeout`. Its comment said the test's
   `rescan()` completed the initial scan. In fact the poll loop's own startup
   scan waits behind it on `scan_lock` and runs as soon as the test yields.
   That scan replaces the catalog with what is on disk, which drops the
   synthetic source. If the scan lands before the poll worker reads the
   catalog, the worker skips the session and never signals the test.
   Pausing 100 ms after inserting the source reproduces the failure every
   time.

## Decision

1. `Node::join` registers the admin it pairs through for the whole join,
   until the admin's roster is installed (`Pairing::begin_join`). Membership
   enforcement keeps the link to an admin that a join is in progress with.
2. When the joiner is not a member and no other join through the same admin
   is in progress, it first retires any link to that admin left in
   `connections` and forgets its path to the admin. The pairing dial then
   starts from the relay, as a new device's does.
3. Before dialing, `Node::join` waits until the current relay registration
   settles: registered, failed, or no relay configured
   (`Node::relay_settled`). A registration attempt fails after
   `CONNECT_TIMEOUT`, which bounds the wait. A cap of twice that only guards
   against a transport that never starts an attempt. A failed registration
   still dials, as before.
4. Tests wait on events, not elapsed time:
   - The pair test fails at once with the join's own error when the join ends
     before reaching the admin.
   - The flow test fails at once with the phone's join error.
   - The slow-poll test holds `scan_lock` for its whole body. It waits until
     either the viewer reports that its poll started, or the worker finishes
     without reading the viewer, which fails the test at once. The fixture
     viewer blocks until released, not for a fixed 5 seconds.

A device that is already a member keeps using `connect` with its existing
link and path. Nothing changes on the admin side, or for a member re-pairing
with an admin that still lists it.

## Alternatives

- Raise the test timeouts. This hides both product races, and in the field
  the first join after a relay change or a removal would still be fragile.
- Retry the pairing dial on `connection lost` or timeout. This masks the
  enforcement race instead of stating which link enforcement must not
  close. It also still spends a lost packet and a retransmission on each
  first attempt.
- Lengthen the pairing connect deadline. Joins would still lose their first
  packet; a longer deadline only gives the retransmission more room.
- Enforce membership synchronously in `drop_dead_roster`. This closes the
  stale link sooner, but the enforcement already scheduled could still
  close the new pairing link, and the direct path would not be reset.
- Notify relay registration through a watch channel instead of polling
  `relay_state` every 20 ms. That is cleaner but touches every place the
  UDP and secure relay carriers change registration state. The poll runs
  only during an explicit join, for at most one registration attempt.

## Consequences

- A removed device that is invited again pairs on its first attempt.
- A join no longer loses its first packet. Alone, the desktop sees the
  phone's join about 30 ms after `waiting_approval` instead of about 1040 ms.
- While a join is in progress, enforcement keeps that admin link open even
  though the admin is not a member yet. The exemption ends with the join,
  whether it succeeded or not.
- A join through an unreachable relay waits for one registration attempt
  (up to `CONNECT_TIMEOUT`) before its dial fails, as it failed before.
- The slow-poll test no longer covers the poll loop's startup scan; other
  polling tests still do.

## Verification

- New tests:
  - `muster-net` `membership_enforcement_spares_a_join_in_progress` fails
    without the enforcement exemption and passes with it.
  - `node::recovery_tests::relay_settled_waits_for_the_registration_outcome`
    fails when the wait returns at once and passes with it.
- Existing tests, alone:
  - The pair test passed 20 of 20 runs with these changes. Before them it
    failed on run 1 or 2.
  - The slow-poll test always fails on the old code with a 100 ms pause
    injected. With the pause injected into the new code, it passes.
  - The `muster-net` suite passes.
- Under load: each of the three tests runs 20 consecutive times while two
  loops of the musterd, muster-agent and muster-app-core suites run in
  parallel. The results are recorded in the pull request.
- Hosted CI: not run (ADR 0016).
- Paired-device acceptance: not run. Pairing and re-pairing were exercised
  only between in-process daemons over a loopback relay.
