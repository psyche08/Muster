# ADR 0449: Desk heartbeat round trip and first-run fixes

- Date: 2026-12-10
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; source and narrow checks only, coordinator checks and
  device acceptance pending)
- Domain: desk
- Related: [ADR 0428](0428-desk-v1-service-over-peerlink.md) (the
  `desk.v1` heartbeats, the `Enter` timeout and the diagnostics);
  [ADR 0429](0429-macos-keyboard-and-mouse-sharing.md) (this Mac's capture,
  its walls and the engine thread's messages);
  [desk-and-displays](../../architecture/desk-and-displays.md) §4.3, §4.4,
  §4.6, §5.1, §13 (A2, A3, A13);
  [menu-bar-ui](../../architecture/menu-bar-ui.md) §4.3

## Context

The first runs of the desk (ADR 0428, ADR 0429) showed three problems.

**The heartbeat round trip was wrong.** Each side stores the peer's last
heartbeat `seq` and echoes it in its own next periodic heartbeat: every
second while idle, every 250 ms each way while a crossing is admitted and
from the source while it is entering, on a 50 ms tick. A sample therefore
held two one-way delays, up to one whole peer interval and up to one tick.
Readings of 360 to 1033 ms were seen on a link whose true round trip is
about a millisecond. That one number fed:

- the `Enter` timeout, max(300 ms, 2 × RTT), so 0.7 to 2 s;
- `DeskPeerStatus.rtt_us` and `DeskLinkDiagnostics.rtt_us`;
- device steps A3 and A13, whose one-way estimate (`rtt_us`/2 plus the
  p99 delay variation) meant nothing.

A link's first heartbeat also left only a second after link-up, so the
first sample came about two seconds after it.

**An `Enter` could be cut short as a lost link.** The source's 1 s silence
rule applied while Entering. Before its `Admit` a target heartbeats only
once a second, so the gap since the source last heard it passes a second
for a moment of every second. An `Enter` pending then went Home as a lost
link, which walls the target for up to 10 s (`RESUME_WALL`), with a
probability of about RTT per second for each crossing: about 2% on an
18 ms relay path.

**Off macOS the engine warned.** There, `adapter::Message` is
`std::convert::Infallible`. Passing it to `adapter_message` inside the run
loop's `select!` arm is an unreachable call, reported at `engine.rs:549`
at `a1598da3` for the Linux gate, which runs clippy with `-D warnings`.

**The first-run documents described what cannot be seen.** Device step A2
said that before Mac-B allows Mac-A, Mac-A's `Enter` is refused with
`NOT_GRANTED`; desk-and-displays §5.1 and menu-bar-ui §4.3 said the same.
The code does otherwise, and rightly:

- Mac-A walls an available peer whose `Status` says `rights.input` is
  false (capture wall (e)) and never sends it an `Enter`;
- Mac-A's capture is not armed while Mac-B is its only peer;
- a forced `Enter` is refused `NOT_MEMBER`, because Mac-B holds no entry
  for Mac-A yet (`desk_service::invite_never_grants`).

Nothing on Mac-A said it was waiting for Mac-B.

## Decision

### The heartbeat carries how long it held the echo

- `desk.proto`: `message Heartbeat { uint64 seq = 1; uint64 echo = 2;
  uint32 rtt_us = 3; uint64 generation = 4; optional uint32 echo_held_us =
  5; }`.
  - `echo_held_us` is the time in microseconds between receiving `echo`
    and pushing this heartbeat, read at the push. It is present whenever
    `echo` is not 0.
  - proto3 `optional` tells an absent field from 0, so no `Hello`
    feature bit is needed.
  - `rtt_us` (3) is still sent and is informational: receivers ignore it.
- **The sample** (`engine::rtt_sample`): RTT = now − sent(echo) −
  echo_held_us. A sample sets the link's RTT and its diagnostics. It is the
  last sample, unsmoothed: with the hold left out, no interval bias is left
  to smooth. There is no sample when the hold is longer than the elapsed
  time, or when the field is absent.
- **Peers older than ADR 0449** send no `echo_held_us`. Their round trip
  is not measured: `rtt_us` reads 0, "not measured". Their unadjusted
  sample is kept per link only for the `Enter` timeout, so a pair across a
  release boundary keeps the timeout it had before, capped as below.
  Without that, every `Enter` to an older Mac over a slow relay (250 to
  300 ms) would time out at 300 ms, and that Mac would be unusable from the
  upgraded one until it upgrades too.
- **The first heartbeat leaves at link-up**: a new link counts its last
  heartbeat as a second old, so the next tick sends one. The true RTT is
  known about a second after link-up instead of about two.
- The times recorded for sent heartbeats, and the holds, read the clock at
  the push rather than at the start of the tick.

Two other ways were considered:

- **Echo at once.** The reply is itself a heartbeat with a new `seq`,
  which the other side would answer in turn, so a "reply" marker would be
  needed to end the ping-pong. Every reply must carry exactly the busy
  generation (0 while Home or Entering), or the target ends the admission
  as `StaleHeartbeat`. `Heartbeat` is a latest-wins outbox slot, so a reply
  and a periodic heartbeat overwrite each other and lose `seq`s. It doubles
  the heartbeat frames. An old peer never replies at once, so a feature
  bit would still be needed to know whether a sample is clean.
- **quinn's RTT.** It is per connection, mixes every PeerLink service, and
  misses the desk engine's own queueing. If a later change carries the desk
  on a dedicated lane, that lane's own RTT stays a separate number, and
  this heartbeat RTT drives the `Enter` timeout on both carriers.

### The `Enter` timeout and silence

- The timeout is twice the link's RTT, at least 300 ms (`ENTER_TIMEOUT`)
  and at most 1 s (`ENTER_TIMEOUT_MAX`), from the clean sample, else the
  older peer's sample, else 300 ms (`engine::enter_timeout`). The cap keeps
  a timed-out `Enter` shorter than the silence rules even on a path over
  500 ms.
- **Entering is governed by its deadline** and by a pause on this Mac. The
  1 s source silence applies while Sending or Pointing only, as §4.6
  already stated (`engine::source_exit`).
- **At the deadline the `Enter` is classified by silence.** If the link has
  been silent for over a second by then, the crossing counts as a lost
  link: its target is a wall until it links again and sends its `Status`
  (§4.6 step 5). Otherwise it is a refusal, a 2 s hold. Without this, a
  target whose cable was pulled during the `Enter` would be held for 2 s
  only, while its dead link and its last `Status`, still showing it free,
  outlive the hold, so the pointer at the edge would send another `Enter`.
  The crossing is recorded `TIMED_OUT` either way. A link that closes ends
  the `Enter` at once, as before.

### Off macOS

Inside the `select!` arm for the engine thread's messages, the body is
split by cfg: on macOS it handles the message as before; elsewhere it is
`match message {}`. `select!` takes no cfg on a branch. The non-macOS
`adapter_message`, which would be dead code, is deleted; `next_message`
is unchanged.

### What a Mac waiting for its peer shows

- desk-and-displays §5.1: a tile whose owner shares but did not grant
  input to X is a wall for X, and X sends it no `Enter` (capture wall (e),
  from its `Status`); one whose owner's sharing is off is crossed like an
  offline tile (§5.8). An `Enter` that races a revoked grant is refused
  `NOT_GRANTED`, and one from a Mac without an entry `NOT_MEMBER`.
- §13 A2 is rewritten to what Mac-A shows before Mac-B allows it, with
  sharing on on both Macs. menu-bar-ui §4.3 says that while Mac-Y shares,
  Mac-Y is a wall for Mac-X until Mac-Y's owner allows it. A Mac-Y with
  sharing off is crossed like an offline tile (§5.8), and Mac-X's row says
  it is not sharing.
- `muster desk status` prints, per entry, the peer's availability and
  reasons from its last `Status`, and a second line:
  - "waiting for Mac-B to allow this Mac" when that `Status` is
    `AVAILABLE` with no input right for this Mac: exactly capture wall (e);
  - "waiting for Mac-B to turn sharing on and, if it has not, to allow this
    Mac" when Mac-B is paused (`UNAVAILABLE` with `PAUSED`) with no input
    right. A paused Mac reports no right whatever it granted, so this Mac
    cannot tell which of the two is missing. Sharing is off by default
    until a later change turns it on, so a fresh pair is in this state.
    (ADR 0450 is that change: since then a Mac is paused only when its
    owner turned sharing off, it stopped by itself, or Flowbar's Universal
    Control holds it off.)
  - Nothing for a locked Mac (`POINTER_ONLY`): it reports no input right
    whatever it granted.
- No source-side `NOT_GRANTED` overlay is added: `rights_for_you` is the
  channel menu-bar-ui already plans to render.

### Test surface

- `DeskHandle::divert` hands every `desk.v1` stream to a test in place of
  that Mac's engine, so a test can play a target's side of a link: when it
  heartbeats, what it echoes, when it answers.
- `CaptureSnapshot.resume_walls` lists the Macs walled until their
  `Status` (§4.6 step 5), apart from refusal holds.

## Consequences

- The RTT reads about 0.3 to 2 ms on a Thunderbolt bridge and about 18 ms
  on the relay, so the `Enter` timeout is 300 ms on both. A13's one-way
  estimate becomes meaningful.
- An upgraded Mac shows `rtt_us` 0 for a peer not yet upgraded instead of a
  wrong 0.3 to 1 s. An older Mac ignores field 5 and measures as before.
- An `Enter` no longer goes Home as a lost link because the target's 1 s
  heartbeat was a few milliseconds late.
- **Residual.** An `Enter` that times out when its target's last frame is
  just over a second old (the target's idle heartbeat is due) counts as a
  lost link rather than a refusal: the target stays a wall until its next
  `Status` or 10 s. Only an `Enter` that already went unanswered for its
  whole timeout is affected.
- On a path whose true round trip is over 500 ms, every `Enter` times out
  at 1 s. Such a path is not usable for input anyway.
- Unchanged: the 250 ms and 1 s intervals, the target's 1 s silence, the
  3 s link silence, the generation rules, the latest-wins slot, the
  clean-room shim heartbeat (R83), and `publish_changes`, which still
  zeroes `rtt_us`, so a round trip alone never pushes the watch stream.
- `desk_service::late_admit_after_enter_timeout_frees_seat` gets a 300 ms
  timeout from the true RTT. Before, an inflated sample after a slow
  `pair()` could give a timeout of up to 2 s, longer than the test's
  600 ms delayed `Admit`, and the test would fail.
- Off macOS the run loop's message arm is `match message {}`, and the
  non-macOS `adapter_message` is gone.
- `muster.proto` changed only in comments (`DeskPeerStatus.rtt_us`,
  `DeskLinkDiagnostics.rtt_us`, `DESK_CROSSING_RESULT_TIMED_OUT`); the
  Swift copy was regenerated, and the HarmonyOS generator gives the same
  output.

## Verification

### Run by the author (2026-12-10, this Mac)

All under `lockf`, serially, after `cargo clean -p` of `muster-proto`,
`muster-desk`, `musterd` and `muster-cli`:

- `cargo check -p muster-proto -p muster-desk -p musterd -p muster-cli
  --tests`: clean, no warnings.
- `cargo clippy --no-deps` on the same crates with `--tests`: only the
  known baseline (`desktop_session/host.rs:420`, `desktop_tasks.rs:149`,
  `service_access.rs:152`, `build_info.rs:37`, `tests/access.rs:718-723`).
- `cargo check` on the same crates with `--tests --target
  x86_64-pc-windows-gnu`: no warning in the desk; the rest are the
  existing non-macOS ones (`multica`, `locked_use`,
  `desktop_session/host.rs`, `muster-agent`). The pre-change run loop
  gave no warning either on this toolchain (rustc 1.98.0), so the Linux
  warning itself was not reproduced here.
- `cargo test -p muster-desk` (187 passed), `-p muster-proto`,
  `-p musterd --lib desk::` (47), `-p musterd --test desk_service` twice
  (72 each), `-p muster-core policy`, `-p muster-cli desk` (5).
- `rustfmt --edition 2024 --check` on the touched Rust files.
- `scripts/check-public-content.py`, `scripts/check-i18n.py`,
  `src/muster/scripts/check-layers.py`, `scripts/check-adr.sh origin/main`.
- The Swift copy regenerated with protoc-gen-swift 1.38.1 (comments only)
  and `swift build --target MusterCore`; the HarmonyOS generator (pbjs
  from protobufjs-cli 1.3.3) gives no diff.
- Each new test was run against the code with its change taken back:
  - RTT = elapsed (no hold): `heartbeat_rtt_is_the_round_trip`,
    `implausible_hold_is_ignored`, `old_peer_heartbeat_gives_no_rtt` and
    `old_peer_slow_admit_is_admitted` fail.
  - The first heartbeat a second after link-up:
    `first_heartbeat_at_link_up` fails.
  - Silence ending an `Enter` before its deadline:
    `unanswered_enter_times_out_not_link_lost`,
    `enter_into_a_silent_mac_is_a_lost_link` and
    `source_exit_entering_waits_for_its_deadline` fail.
  - No silence check at the deadline:
    `enter_into_a_silent_mac_is_a_lost_link` and the `source_exit` test
    fail.
  - No 1 s cap: `slow_path_enter_waits_at_most_a_second` and
    `enter_timeout_is_twice_the_rtt_within_bounds` fail.
  - No timeout from an older peer's sample:
    `old_peer_slow_admit_is_admitted` fails.
- New tests: `muster-desk` `wire::tests::heartbeat_hold_round_trips`;
  `musterd` `desk::engine::tests::{rtt_sample_leaves_out_the_peers_hold,
  enter_timeout_is_twice_the_rtt_within_bounds,
  source_exit_entering_waits_for_its_deadline}`; `desk_service`
  `heartbeat_rtt_is_the_round_trip`, `first_heartbeat_at_link_up`,
  `old_peer_heartbeat_gives_no_rtt`, `implausible_hold_is_ignored`,
  `unanswered_enter_times_out_not_link_lost`,
  `slow_path_enter_waits_at_most_a_second`,
  `old_peer_slow_admit_is_admitted`,
  `enter_into_a_silent_mac_is_a_lost_link`,
  `waiting_for_the_peer_to_allow`; `muster-cli`
  `desk::tests::entry_waits_for_the_peer_to_allow`.

### After review (2026-12-10, this Mac)

The review changed documents only: §4.3 and §4.2 of menu-bar-ui and §5.1
of desk-and-displays now say that a Mac with sharing off is crossed like an
offline tile rather than walled; the §4.6 table gives the target's 1 s
interval before its `Admit`; this record names no planned change by a
label the repository does not define. The checks were rerun on the same
code, under `lockf`, serially, after `cargo clean -p` of `muster-proto`,
`muster-desk`, `musterd`, `muster-cli` and `muster-core`:

- `cargo check -p muster-proto -p muster-desk -p musterd -p muster-cli
  -p muster-core --tests`: clean, no warnings.
- `cargo clippy --no-deps` on the same crates with `--tests`: only the
  known baseline.
- `cargo check` on the same crates with `--tests --target
  x86_64-pc-windows-gnu`: no warning in the desk; the rest are the
  existing non-macOS ones.
- `cargo test -p muster-desk` (187 passed), `-p musterd --lib desk::`
  (47), `-p musterd --test desk_service` twice (72 each), `-p muster-core
  policy` (20), `-p muster-cli desk` (5), `-p muster-proto`.
- `rustfmt --edition 2024 --check` on the Rust files this ADR touched:
  only the known baseline diff in `desktop_session/occupancy.rs`, reached
  through `lib.rs`.
- `scripts/check-public-content.py`, `scripts/check-i18n.py`,
  `src/muster/scripts/check-layers.py`, `scripts/check-adr.sh origin/main`.
- `muster.proto` is unchanged by the review, so the Swift and HarmonyOS
  copies were not regenerated again.

### For the coordinator

- Linux container: `RUSTFLAGS=-D warnings cargo clippy --workspace
  --tests` passes; before this change it failed at the engine's run loop
  (`engine.rs:549` at `a1598da3`).
- Windows check on the Windows build host; native macOS `cargo clippy
  --workspace --tests` with `-D warnings` (only the known baseline is
  expected to fail) and apple-check.
- `cargo test -p muster-desk -p musterd -p muster-cli`.

### Not shown by the tests

- The RTT on a Thunderbolt bridge and on the relay, and the `Enter`
  timeout that follows from them.
- How often, on real paths, an unanswered `Enter` meets a target heartbeat
  just over a second old.

### Device acceptance (owner; Mac-A and Mac-B): pending

1. A2 as rewritten in desk-and-displays §13: with sharing on on both Macs,
   add Mac-B on Mac-A. Before Mac-B allows, `muster desk status` on Mac-A
   shows Mac-B available and "waiting for Mac-B to allow this Mac", Mac-A's
   pointer stops at the shared edge, and Mac-A's diagnostics show no
   crossing to Mac-B. After Mac-B allows, crossing works within 1 s with no
   command on Mac-A. Repeat with Mac-B's sharing off: Mac-A shows Mac-B
   paused and the sharing line, and Mac-A's diagnostics still show no
   crossing to Mac-B.
2. A3: `rtt_us` on the bridge is a few milliseconds at most, and on the
   relay close to the relay's own round trip, never 0.3 to 1 s.
3. A13: record the one-way estimate with the true round trip.
4. With Mac-B on a build before ADR 0449: Mac-A shows `rtt_us` 0 for Mac-B
   and still crosses into it.
