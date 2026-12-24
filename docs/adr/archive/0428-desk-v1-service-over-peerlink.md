# ADR 0428: The `desk.v1` service over PeerLink

- Date: 2026-12-10
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; source and narrow checks only, coordinator checks and device acceptance pending)
- Domain: desk
- Related: slice S8 of the desk plan
  ([desk-plan.md](../../architecture/desk-plan.md)) and
  [desk-and-displays.md](../../architecture/desk-and-displays.md) §4, §5.5,
  §5.6, §5.9, §5.10, §6.5, §9, §11; umbrella ADR 0421; ADR 0422 (input
  model), ADR 0423 (engine and simulator), ADR 0425 (arrangement, document
  and run register), ADR 0426 (receiver-owned grants), ADR 0427 (session
  signals); S9 (ADR 0429) wires the macOS adapter

## Context

Muster is taking over keyboard-and-mouse sharing from Flowbar. The earlier
slices left pure parts with nothing to carry them between Macs:

- the input model and geometry (ADR 0422);
- the target engine and its simulator (ADR 0423);
- the arrangement, the replicated `DeskDoc` and the run register (ADR 0425);
- receiver-owned grants, invites in the store and `DeskRequest`'s grant
  operations (ADR 0426).

Flowbar ran one coordinator Mac with its own cipher and a shared pairing
code. Muster already authenticates every paired device over PeerLink and
keeps a signed roster. So the desk needs:

- a wire protocol on a PeerLink service;
- a gate that admits only desk candidates;
- per-target admission with no coordinator;
- a document every Mac replicates;
- invites that never grant;
- the owner's requests;
- enough measurement to judge a real LAN later.

This slice builds all of it against a fake input adapter. Real capture and
injection, availability from the session signals, and permissions are S9.

The slice landed in three commits and a review round:

1. the protocol, framing and admission;
2. the musterd service with the fake adapter;
3. replication, invites, the owner's requests, diagnostics and the CLI;
4. the fixes from two reviews (the last section of the Decision).

This record covers all of them.

## Decision

### 1. Protocol, framing and admission (muster-proto, muster-desk)

- **Protocol.** `desk.proto` (package `muster.desk.v1`) is
  desk-and-displays §4.3, compiled by muster-proto. The service name is
  `muster_proto::DESK = "desk.v1"`, version 1.
- **Framing** (`muster-desk::wire`, open module). A frame is a `u32`
  big-endian length and a prost `Frame`.
  - A stream's first frame is `Hello`, which names its role. The role
    bounds every later frame:
    - control ≤ 64 KiB;
    - input ≤ 32 KiB, ≤ 64 events, each ≤ 512 B;
    - clip one 1 MiB chunk.
  - Over-limit lengths close the stream.
  - Malformed frames and frames on the wrong stream are protocol errors.
    Eight on one link close it.
  - An unknown `Frame` variant is ignored and reported once per stream.
  - An unknown role resets the stream without a penalty.
  - `DeskDoc` bounds (64 tiles, 64 applied tiles, 16 Macs) are checked at
    decode. Layout validity stays the replica's (ADR 0425).
- **Admission** (`muster-desk::admission`, open module). Each Mac admits
  visitors to its own seat. The §5.5 checks run in order:
  1. link and entry;
  2. path, which must be direct unless relay is allowed;
  3. epoch and layout stamps;
  4. `authorize` for `Desk(Input)`, or `Desk(PointerPlacement)` while
     locked;
  5. availability;
  6. occupancy;
  7. the entry point.

  An admission pins the panels it entered under until it ends, so an Apply
  never moves a pointer that is already in use (§5.10). If the target
  engine cannot open the admitted stream, the admission ends before the
  source hears of it, and the source gets `Refuse` (`BUSY` when the engine
  holds all the streams it takes, `ADAPTER_DOWN` otherwise) instead of an
  `Admit` with no stream behind it.

  An admission ends on any of:
  - `Leave` or `ReleaseAll`;
  - a heartbeat of another generation;
  - 1 s of silence;
  - a lost link;
  - a new `Enter`;
  - Take Back, which revokes with `RELEASED`.

  Every end mints a new generation and releases what was injected.

### 2. The service over PeerLink (musterd `desk::{service, engine, policy, fake}`)

- **Gate.** `desk::policy` applies the gate at `Hello`, before any frame is
  processed. The peer must be:
  - an active roster member;
  - of kind `Desktop` (not a phone, not controlled-only);
  - not this Mac;
  - advertising `desk.v1`. (ADR 0452: an advert without a compatible
    `desk.v1` is trusted for 2 s, not 60 s, so a peer that starts its desk
    service later is accepted on its next attempt.)

  Identity is always the authenticated connection's peer; payloads name no
  sender.
- **Links.** Each source opens one link to each peer, so two Macs share
  two links, one per direction.
  - The control and input streams bind by `link_nonce`.
  - An input stream that arrives first waits up to 500 ms, then closes.
  - A new control `Hello` ends the old slot's admission first.
- **Old peers.** A peer that takes the stream and drops it before the
  `Hello` reply is marked incompatible for 60 s. A reply that does not
  come within 2 s is retried with the reconnect backoff instead (see
  Departures). (ADR 0452: a control `Hello` from a peer marked
  incompatible clears the mark, and this Mac dials it back at once.)
- **Liveness and timing:**
  - Heartbeats every 250 ms while entering or admitted, and every 1 s
    otherwise.
  - The source goes Home after 1 s of silence. A link closes after 3 s.
  - The `Enter` timeout is max(300 ms, 2 × RTT). A late `Admit` is
    answered with `ReleaseAll` and `Leave`.
  - At most 20 `Enter`s a second are accepted.
  - Reconnect backoff doubles to 8 s.
- **Bounded queues (§4.7):**
  - A link closes with more than 64 queued control frames, or with a
    writer stuck for over 1 s.
  - The source's input queue holds 256 events per link. When it is full,
    motion coalesces into the motion before it. A discrete event that does
    not fit is counted (`INPUT_OVERLOADED`), and the source sends
    `ReleaseAll` and `Leave` on the control stream and goes Home with
    `OVERLOADED`, so the target releases everything it held.
  - Each peer's `Inventory` and `DeskDoc` frames are applied at most once
    every 100 ms. A malformed frame is a protocol error at once, and a
    `DeskDoc` from a Mac without an entry is dropped and counted at once; a
    valid frame that arrives before the peer's next turn waits for it. The
    latest wins: a waiting inventory is replaced by a newer one (a later
    link, or a higher `rev` on the same link), and a waiting document keeps
    the newer layout and the newer run of the two. A turn applies the
    inventory first, then the document, in the order a `Hello` sends them.
    Inventories are written to kv on the next tick, not per frame.
- **Closing a link.** An orderly close lets the control writer send what
  is queued and then finish the stream. A close for a full or blocked
  queue, 3 s of silence or protocol errors does not wait: the writer drops
  its queue and resets the stream at once, even in the middle of a write
  to a peer that does not read.
- **One task owns the desk.** The engine owns:
  - the seat;
  - the replica;
  - the target engine;
  - the adapter (`Shim`);
  - every link.

  The service only moves bytes into and out of it.
- **The fake adapter.** It is the only adapter in this slice, and `desk.v1`
  is advertised only while it runs (in tests). Starting the service again
  first stops the running engine and waits for its last writes (the
  document, the inventories, the run register's flag), so two engines never
  run on one daemon.

### 3. Replication, invites, the owner's requests and diagnostics (this commit)

**Document.**
- The replica merges a `DeskDoc` only from a Mac this Mac holds an entry
  for. Otherwise it is dropped and counted (`DOC_WITHOUT_ENTRY`), the run
  register in it included, so a Mac outside the desk cannot stop it.
- Local writes are published to every link: a re-arrange, an Apply, the
  chord and Resume.
- The replica is persisted in kv `desk.doc` (`StoredDoc`: the document,
  this Mac's own inventory basis and who delivered the run value). It is
  written on the next tick after a change and on shutdown.
- Each member's last inventory is kept in kv `desk.inventory.<device>`.
- A restarted daemon starts from the stored document and inventories. It
  shows the same layout and run state before any link returns. A chord's
  stop survives a restart, and an offline Mac's tile stays where it was.

**Displays.**
- A display change bumps this Mac's inventory revision, which is persisted,
  and sends the new inventory on every link.
- A change in the usable display set (a display added, removed, moved or
  resized in this Mac's own coordinates) ends every stream that touches
  this Mac before the old geometry is used again (R73, §5.7). The visitor
  is revoked with `DISPLAY_CHANGED`, and this Mac's own input, if it is on
  another Mac, comes home with `ReleaseAll` and `Leave` (`DISPLAY_CHANGED`).
  Then the desk re-arranges when due. The pause "preserving intent" that
  R73 adds needs the adapter's availability and arrives with S9.
- The applied layer brings a hand-placed display back to its place when it
  is plugged in again (§5.10).

**Invites (§4.7, §6.5).**
- `add_member` stores the entry (ADR 0426) and then sends `Invite` on the
  outbound link, at once or when that link next comes up.
- The receiver keeps an invite from any desk candidate as pending. No entry
  is needed, and it grants nothing.
  - It is attributed to the connection's peer and written under the store's
    desk edit lock.
  - One is kept per peer, for 24 h.
  - Another within a minute is dropped and counted (`INVITE`). So is one
    from a Mac this Mac already holds an entry for.
- `accept_invite` grants the inviting Mac only.

**Owner requests.** `DeskRequest` gains these operations. Every one is
`LocalOnly`, like the rest of `Req::Desk`.
- `set_enabled`: turning sharing on clears `stopped_reason`. Turning it off
  sends a visitor home and records a pause.
- `release`: Take Back. The visitor goes home told `RELEASED`, and sharing
  stays on.
- `resume`: after a stop, the desk runs again in a new epoch. It needs
  sharing on, and fails with a conflict if the desk already runs.
- `set_options`: `follow_desk_locks` and `allow_relay`; an absent field
  keeps its value.
- `apply_layout`: the whole layout from the arrangement editor.
  - It is checked against the `base` stamp unless `force` is set, and a
    stale base is a conflict.
  - It is validated by the replica (ADR 0425) and published one revision
    above every layout seen.
  - A stream already admitted keeps the layout it entered under. The next
    `Enter` uses the new one.
- `reset_diagnostics`: starts a new diagnostics window.

**Status.** `DeskStatus` carries codes and values only:
- `mode`, with the menu-bar-ui precedence (§2.3; desk-and-displays §8.2):
  - off → paused, or interrupted when `stopped_reason` is `interrupted`;
  - not running → stopped;
  - receiving, or receiving the pointer only;
  - sending;
  - unavailable;
  - ready.

  Receiving outranks sending: both hold while this Mac sends during a
  visit (R145), and the visit is what the person at this Mac must notice.
- `reasons`.
- `peers`: entry, links each way, incompatibility, availability, occupancy,
  the rights the peer reports, path and RTT.
- `doc`: the layout and applied tiles, the run, and offline members.
- `diagnostics`.

`watch: false` answers with diagnostics. The watch stream never carries
them, and it is pushed only when something other than RTT changes.

**Resume after a lost link.**
- When the outbound link of a sending source drops, the source goes home
  and records an interruption.
- If that link and its input stream return within 10 s of the drop, it
  enters the same Mac again, and no other.
- Leaving, local input, a stop or a pause cancel the resume.
- Until S9 captures real input, the 10 s window stands in for "the person
  still pushes" (§4.6 step 5).

**Diagnostics** (`musterd/src/desk/diagnostics.rs`). Recorded per link
(peer and direction) since the window started:
- RTT and path.
- On the source:
  - crossing and `Enter`-to-`Admit` times;
  - the last 32 crossings, with result, reason, time taken and generation.
- On the target:
  - motion inter-arrival times, counted only between motion batches of one
    admission whose source gap is ≤ 100 ms, so pauses and new admissions
    are no samples;
  - their histogram (<2, <4, <8, <16, <32, <64, ≥64 ms);
  - one-way delay variation: arrival minus `t_source`, less the window's
    minimum.
- The last 64 pause, interruption, lock, revoke, stop and resume events.
- Drop counts per bucket.

Percentiles are nearest-rank (`rank = ceil(p·n/100)`) over the last 4096
samples. The maximum and the sample count cover the whole window. All
times are microseconds.

**CLI.** `muster desk` (muster-cli, acceptance only):
- `status [--json [--reset]]`;
- `add`, `allow`, `decline` and `remove <device>`;
- `rights <device> --input/--clipboard/--displays on|off` (replaced by
  `sharing on|off --with <device>` in
  [ADR 0455](0455-one-sharing-switch.md));
- `release` and `resume`;
- `layout [--apply FILE|- [--force]]`;
- `sharing on|off`;
- `options --follow-locks/--relay on|off`.

`layout` prints a `DeskLayoutApply` that `--apply` accepts unchanged.

**Bindings.** The Swift (`muster.pb.swift`) and HarmonyOS
(`ets/proto/muster.{js,d.ts}`) bindings are regenerated with the pinned
generators.

### 4. Review fixes

Two reviews of the three commits found these, now fixed:
- the §4.7 limit on `Inventory` and `DeskDoc` application was missing, so
  a candidate streaming inventories forced a kv write per frame on the
  engine task (Bounded queues, above);
- a display that moved without changing size kept its pinned panel, and
  this Mac's own input stayed on another Mac (Displays);
- `DeskStatus.mode` put sending before receiving (Status);
- a link closed for a blocked writer or protocol errors waited for that
  writer (Closing a link);
- a late `Hello` reply marked a compatible peer incompatible for a minute
  (Old peers);
- an admission whose stream did not open was still answered with `Admit`
  (Admission);
- starting the service again ran the new engine beside the old one's
  shutdown (The fake adapter).

### Departures from the design

- **A late `Hello` reply** (§4.1 says: no reply within 2 s marks the peer
  incompatible). Before it answers, the peer's gate may fetch this Mac's
  `DeviceInfo` with a 3 s timeout, so a compatible peer on a slow path or
  with a cold advert cache can answer late. An old peer drops the stream
  at once, and only that marks it incompatible; a late reply is retried
  with the reconnect backoff.
- **Phone builds** (§2.3 excludes `musterd::desk` from iOS, Android and
  HarmonyOS with
  `#[cfg(not(any(target_os = "ios", target_os = "android", target_env = "ohos")))]`).
  This slice does not gate it, as ADR 0432 did not gate
  `musterd::monitors`: the service, the engine, the fake adapter, the
  diagnostics, `desk_testing`, `Daemon::start_desk` and the `RemoteService`
  desk branch compile on every target, and the service never starts
  outside tests. Gating needs the phone builds to verify it (X+ios and the
  Android and HarmonyOS builds), which slice authors do not run; it is
  left to the coordinator or a later slice.

### Proto numbers

These numbers are new. On 2026-12-10, `origin/main` (`0517ea64`) and every
local and `origin` branch (48 refs) were checked. No ref used them, and no
ref defined any of the new names.

- `DeskRequest` (oneof `op`):
  - `set_enabled = 2`, `release = 8`, `resume = 9`, `set_options = 10`,
    `apply_layout = 11`, `reset_diagnostics = 15`;
  - 12–14 are left for S9 and S10.
- `DeskStatus`:
  - `mode = 2`, `reasons = 3`, `peers = 4`, `doc = 6`, `diagnostics = 8`;
  - 7 (permissions) is left for S9.
- New messages: `DeskOptions` (1 `follow_desk_locks`, 2 `allow_relay`;
  3 is left for `send_clipboard` in S11), `DeskLayoutApply`, `DeskRect`,
  `DeskTile`, `DeskStamp`, `DeskRights`, `DeskPeerStatus`,
  `DeskDocSummary`, `DeskRun`, `DeskDiagnostics`, `DeskLinkDiagnostics`,
  `DeskPercentiles`, `DeskCrossing`, `DeskHistoryEvent`, `DeskDropCount`.
- New enums: `DeskMode`, `DeskReason` (codes 0–30, mirroring `desk.v1`
  `Reason`), `DeskAvailability`, `DeskOccupancy`, `DeskPath`,
  `DeskCrossingResult`, `DeskHistoryKind`, `DeskDropBucket`.
- `desk.proto` is a new package (`muster.desk.v1`) and collides with
  nothing.

## Alternatives

- **A coordinator Mac, as in Flowbar.** Rejected: losing that Mac would
  lose the desk. Per-target seats and a replicated document need no
  election.
- **Merging documents from any candidate.** Rejected: any paired desktop
  could then stop the desk or move its displays. Only Macs this Mac added
  count.
- **An invite that grants.** Rejected (§6.5): an invite is a request, and
  only the receiving owner grants.
- **Diagnostics on the watch stream.** Rejected: they change with every
  batch, so the stream would push continuously. They come with one-shot
  answers, and `--json --reset` gives a clean window for an acceptance run.
- **Millisecond percentiles.** Rejected: LAN crossings are sub-millisecond
  to a few milliseconds. Microseconds keep that resolution in `uint32`.
- **A numeric `path`.** Rejected in favour of the `DeskPath` enum, which the
  shells can render.
- **Resume on any returning link.** Rejected: §4.6 resumes only the Mac
  that was in use, and only while the person still pushes.
- **Driving the diagnostics test through the network.** Rejected: real
  timing makes exact percentiles flaky. The test drives the recorder on
  muster-desk's simulated clock. `take_back_revokes_with_released` checks
  over the network that the engines feed it: a crossing and its
  `Enter`-to-`Admit` time with an `ADMITTED` record on the source, a
  one-way sample on the target, and both RTTs.

## Consequences

- Two or three Macs keep one layout with no coordinator, across a restart,
  a lost link and a display change. Outside the desk, a Mac's document and
  run register count for nothing.
- `DeskRequest` covers every owner operation the menu bar (S18) needs,
  except permissions (S9) and the lock and Locked Use operations (S10).
- `DeskStatus.mode` never reports `POINTING` or `NEEDS_PERMISSION` yet.
  Those need the locked source (S10) and the adapter's permissions (S9).
- An invite sent while the service is not running is not retried.
  `add_member` again sends a new one. Invites to send are not persisted
  across a restart.
- The crossing start is the moment the `Enter` is queued. S9's capture will
  start it at the edge.
- No display text is added. musterd and muster-cli are outside
  `check-i18n` scope, and `DeskStatus` carries codes only.
- **Provenance.** `muster-desk` `wire.rs` ports its frame reassembly from
  Flowbar's MIT `Universal/DeskWire.swift` (`DeskFramer`); its header cites
  `docs/third-party/flowbar-MIT.txt`, and this slice added the S8 entry
  for it to that notice. The ported tests in `desk_service.rs` carry the
  notice for Flowbar's `UniversalControlTests.swift` (UC 15, 18 and 20);
  `invite_never_grants` replaces UC 23 rather than porting it, because
  Muster has no pairing code. The pure muster-desk modules listed as
  clean-room are unchanged.
- `late_admit_after_enter_timeout_frees_seat` checks that the seat is free
  and the next `Enter` admitted. The `desktop_occupancy` part of its §11
  definition arrives with S10's `Desk` occupant kind; this slice keeps no
  such marker.

## Verification

### Run by the slice author (2026-12-10, macOS build Mac)

Every cargo run followed `cargo clean -p muster-proto -p muster-desk
-p musterd -p muster-cli` in the same build lock, because other worktrees
share the target directory. One earlier check skipped that step and used
another worktree's `muster-proto` artifacts. It was discarded and every
check below was repeated.

Commits 1 and 2 were checked when they were made. The runs below are on
the tree of commit 3 and cover all three.

- `cargo check -p muster-proto -p muster-desk -p musterd -p muster-cli
  --tests`: pass.
- `cargo clippy` on the same packages with `--tests`: no warnings in the
  changed files. With `-- -D warnings` the run stops at the existing
  `muster-agent` `projection.rs:240` warning (`clone_on_copy`). The other
  existing warnings in untouched musterd files are unchanged.
- `cargo test -p musterd --test desk_service`: 22 tests pass, the 12 of
  commit 2 and these 10 new ones:
  - `three_nodes_layout_converges`
  - `sleep_reconnect_resumes_original_layout`
  - `restart_restores_enabled_and_sticky_stop`
  - `invite_never_grants`
  - `doc_and_run_from_peer_without_entry_ignored`
  - `invite_from_candidate_without_entry_kept_pending`
  - `resume_only_previous_target_after_reconnect`
  - `hand_split_display_returns_after_replug`
  - `diagnostics_percentiles_from_sim_schedule`
  - `take_back_revokes_with_released`

  The suite was run eleven times while the tests were written; the last
  seven runs were on the final tests. One of those seven failed:
  `late_admit_after_enter_timeout_frees_seat` (commit 2) timed out in the
  shared `network()` fixture, waiting for the join request to reach the
  first daemon, before any desk code ran. The same test passed in the six
  other runs.
- `cargo test -p musterd --lib desk::`: pass. This includes:
  - `desk::diagnostics::tests::nearest_rank_matches_the_definition`;
  - `desk::diagnostics::tests::pauses_and_new_admissions_are_not_inter_arrival_samples`;
  - `desk::tests::desk_requests_refused_from_a_member`, now covering every
    new operation.
- `cargo test -p muster-desk`: pass.
- `cargo test -p muster-cli desk::tests`: 2 tests pass
  (`desk_commands_parse_and_reset_needs_json`,
  `printed_layout_applies_as_is`).
- `gen-protos.sh` for Swift and HarmonyOS, then
  `swift build --target MusterCore`: pass.
- `scripts/check-adr.sh origin/main`, `scripts/check-public-content.py`,
  `scripts/check-i18n.py` and `src/muster/scripts/check-layers.py`: pass.

After the review fixes, on their tree, in one build lock after the same
`cargo clean -p`:
- `cargo check -p muster-proto -p muster-desk -p musterd -p muster-cli
  --tests`: pass, no warnings.
- `cargo clippy` on the same packages with `--tests`: no warning in a
  changed file. With `-- -D warnings` it stops at the same `muster-agent`
  `projection.rs:240` warning.
- `cargo fmt --check` on the four packages: only the untouched
  `musterd/examples/local-dev.rs` and `desktop_session/occupancy.rs`
  differ, as before.
- `cargo test -p muster-desk`: 170 pass.
- `cargo test -p musterd --test desk_service`: 25 pass, with these 3 new:
  - `receiving_outranks_sending`
  - `display_change_ends_streams_on_this_mac`
  - `inventory_and_doc_bursts_coalesce`

  `late_admit_after_enter_timeout_frees_seat` now also enters again, and
  `take_back_revokes_with_released` checks the diagnostics are fed. The
  built suite then passed three more runs: four of four.
- `cargo test -p musterd --lib desk::`: 20 pass, with these 2 new:
  - `desk::engine::tests::admission_without_a_stream_is_refused`;
  - `desk::service::tests::late_hello_reply_is_retried_not_incompatible`.
- `cargo test -p muster-cli desk::tests`: 2 pass.
- `gen-protos.sh` for Swift and HarmonyOS: no change (no proto changed);
  `swift build --target MusterCore`: pass.
- The four repository scripts above: pass.

### Coordinator checks still to run

The full checks for S8 in the desk plan:
- C (the check suite);
- R `-p muster-proto -p muster-desk -p musterd -p muster-cli` (whole-crate
  tests);
- G (generated bindings);
- X+ios;
- L+apple+swift (the Linux container and native macOS checks, including
  the app targets that consume `muster.pb.swift`).

None of these were run here. Whole-crate tests of crates other than
muster-desk, `cargo test --workspace`, `swift test` and `xcodebuild` were
out of scope for this slice. The Android and HarmonyOS builds, which
compile `musterd::desk` ungated (Departures), are not in S8's list and were
not run either.

### Only devices can show

There is no device acceptance in this slice; A2 runs in S9 with the real
adapter. Unverified until then:
- latency on a real LAN or relay;
- anything that needs real input: capture, injection, the edge crossing,
  the release chord from a keyboard;
- session signals driving availability;
- `muster desk` against a running daemon on real Macs.
