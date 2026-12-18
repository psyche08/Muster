# ADR 0423: Desk input engine

- Date: 2026-12-09
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; source and narrow checks only, coordinator checks and device acceptance pending)
- Domain: desk
- Related: [DESK_INPUT_SPEC](../../DESK_INPUT_SPEC.md) (the clean-room specification; R.. below
  are its requirement numbers, "owner decision N" its Appendix B),
  [ADR 0422](0422-portable-desk-input-model-and-geometry.md) (the model this engine
  uses), [MODULES](../../MODULES.md),
  [ADR 0349](0349-remote-key-forwarding-and-input-capture.md); the Flowbar MIT notice
  [`docs/third-party/flowbar-MIT.txt`](../../third-party/flowbar-MIT.txt)

## Context

ADR 0422 added `muster-desk`, the portable vocabulary of Universal Control in
Muster: events, key tables, validation, rate limits and desk geometry. What
was missing is the engine that decides what happens to each captured event
and each inbound stream: which Mac a stream is on, when the shim suppresses
local input, what is injected on a target and when it is released, and the
safety rules that give a person their own Mac back when anything goes wrong.
The specification puts all of that in Shared Rust (R8) and leaves the
Objective-C shim to OS calls only (R9); the engine must therefore be testable
without a Mac, against a model of the shim.

The clean-room process (R1–R3): the specification was written by a separate
session from allowed sources only. This slice was written, in two parts, only
from the specification, the owner's decision list, the sources its R2
allows, the Muster code of this worktree (Muster before any open desk slice,
plus `muster-desk` of ADR 0422) and Apple's public SDK headers. Of Flowbar,
its authors opened only files R2 lists as MIT and allowed, and each file
whose logic is ported names them in its MIT header:
`Sources/Flowbar/Universal/DeskStreams.swift`, `DeskTopology.swift`,
`DeskInputBridge.swift`, `UniversalController.swift`, `DeskLock.swift`, and
`Tests/FlowbarTests/UniversalControlTests.swift`. They did not open
Flowbar's `Sources/FlowbarInput/`, `LICENSES/`, `DeskArranger.swift` or its
tests, or `DisplayController*`; any Deskflow, Synergy, Barrier or Input Leap
source; nor the coordinating session's analysis notes, quarantined material
or architecture drafts.

## Decision

Extend `muster-desk` (layer 3, still depending only on `muster-core`) with
the engine. It makes no OS calls: the engine drives a `Shim` trait that
`muster-platform` implements over the C ABI, and it tells the desk layer what
to send through typed outputs.

Part 1, routing, held input, clicks and scroll:

- `shim` — the shim contract of R33–R82 as a trait: tap modes with
  generations, the restore latch, posts, releases, cursor association and
  visibility, displays, console, Secure Input and permission reads, and the
  record and status codes. The default configuration has exactly one release
  chord, Control+Option+Shift+X (R88, R89).
- `source` — `Streams`, the arbitration of every stream, ported from
  Flowbar's MIT `DeskStreams` and `DeskSession` (R8 items 1 and 3: claims,
  exclusive destinations, a Mac's own input takes it back, a local stream
  yields after 1.5 s idle with nothing held, offline tiles are skipped, and
  locked Macs are pointer-only sources or cursor targets); and
  `SourceEngine`, which drains shim records into routes, crosses out and
  returns in the orders of R112 and R113, parks and re-warps (R114, R115),
  corrects native motion (R108), keeps edges solid while a button is held
  (R111) and handles sending while receiving (R145). Every escape notice
  disarms the engine and becomes an `Escape` for the desk.
- `target` — `TargetEngine`: per-stream validation and admission, bounded
  inbound queues (R32), injection with flags computed on the target, repeats
  only from the source, cursor placement on a locked Mac (R92), and releases
  that are verified against the system state and repaired (R96–R100, R122).
- `held`, `click`, `scroll` — held keys and buttons on both sides of a
  stream, the release triggers of R96 and the keepalive (R120); click counts
  from source capture times (R118); scroll gestures bound to their target
  (R126–R128).

Part 2, the safety policy and the simulator:

- `policy` — pure decisions the engine thread and the desk layer apply:
  - the engine loop: `Cadence` heartbeats at least every 200 ms, also in the
    middle of a saturated drain, and schedules the Secure Input, status and
    display reads; `pump` drains up to eight batches per turn (R83, R73, R82,
    R133). The residual risk of R101 (a frozen process leaves a dissociated
    mouse) is documented on `Cadence` and measured as heartbeat stalls.
  - `Sharing`, the desk's intent ported from Flowbar's `pause` and
    `interrupted`: a watchdog, overflow or tap-disabled escape pauses the
    desk preserving intent, and the third within 60 s stops sharing; an
    interruption while nothing is shared is not counted; a lock that
    disables the tap is a suspension, not an interruption (R135); the chord
    stops sharing without resume and restores dimming (R87, R90). Every
    pause is recorded with its reason and whether it resumes.
  - readiness and adapter failure (R143): `Readiness` with the 5 s deadline,
    `InputCapabilities` from the measured tap mask (R103, R104), `Liveness`
    (T1's tick and the record gap), `TapRetry` (a retry after 3 s, at most
    three per minute, R87). A failure destroys the handle, marks the Mac
    unavailable, pauses preserving intent and is reported; only the retry
    rule or the owner restarts it.
  - availability (R91–R94, R146): `Availability` derives Available,
    PointerOnly (locked only, Flowbar `localPointerOnly`) or Unavailable from
    the suspensions, Locked Use, a bound Remote session and a failed adapter,
    and closes the target's gates; Secure Input closes none (R134).
    `can_share` is Flowbar's `canStart`; `apply_members` sets the offline,
    pointer-source and cursor-target sets of `Streams`.
  - Locked Use (R94): `Inhibit` releases every stream, then sets the shim's
    inhibit; `LockedUseRequest` proceeds only on an acknowledgement within
    2 s and otherwise fails closed; the inhibit lasts until the console is
    relocked and the cover released. `Member::new` withdraws a Mac's
    placement while Locked Use runs (R92), so the Mac stays a pointer-only
    source but is never a cursor target; the member change pauses an active
    desk preserving intent, which brings home a stream already pointing on
    it (R96).
  - Secure Input at the source (R133, owner decision 9): `SecureInputWatch`
    hands the state to the source engine whenever it differs from what that
    engine was last told, so a source engine re-created by an adapter
    restart or relaunch learns that Secure Input is still on; owners poll
    once before arming a new engine. The engine brings the stream home and
    keeps the edge a solid wall while it is on.
  - user activity (R147): injected input declares activity at most once a
    second, and a person counts as present from the later of the Mac's own
    idle time and the last injected event.
  - locking together: `DeskLockPolicy` and `LockTogether`, ported from
    Flowbar's MIT `DeskLock.swift` and `UniversalController`: only a lock a
    person asked for spreads (not idle, screen-saver or sleep locks), after
    1 s, to connected Macs that are not locked already, and a lock the desk
    asked for never comes back. Muster has no coordinator, so each receiver
    checks the desk-wide setting.
  - crash recovery (R144): `CrashRecord` and `CrashJournal` record the
    modifiers and buttons injected on this Mac whenever they change (an empty
    file when nothing is held); `recover` posts one repair up for each entry
    still down and not physically pressed before the engine arms, and treats
    an unreadable file as "check everything". "Physically pressed" is what
    T1 has seen (R122), so a key or button the person held before the tap
    started gets one extra up, which R144 accepts as harmless.
  - Muster Remote (R146, owner decision 10): `replace_desk_visitor` releases
    and revokes the desk visitor's stream before Remote binds;
    `viewer_may_capture` keeps the viewer from capturing while this Mac sends
    or points.
- `sim` (this crate's tests, and other crates' with the `sim` feature) — an
  in-memory desk: `SimClock`, a controllable clock; `SimShim`, a model of the
  shim with sequence numbers and sticky notices, generations and the latch,
  T1's physical-held bitmaps filled only from events the tap sees (F4), the
  chord, the watchdog, the post and cursor gates in R63's order (inhibit,
  console, latch; releases and repair ups refused only while inhibited;
  `ack_restore` accepts only the current restore id), and a system state
  table that outlives a crash; `SimDesk`, several Macs with their own engines
  and policy over a link the test can cut, the arbitration and sharing of the
  desk layer, and a stand-in for the arrangement of the saved layout. An
  owner restart there stops a running adapter in order and rejoins the desk
  under a new epoch once the new adapter is ready (R143).

The typed reports (`Report`, `PauseReason`, `AdapterFailure`) carry no
display text; the menu bar slice gives them muster-i18n strings (ADR 0412).

## Alternatives

- Keep the safety rules in the shim: rejected by R8 and R9; the shim keeps
  only what must work when the engine does not (the watchdog's local
  restore, the chord match on the tap thread, the post gates).
- A coordinator Mac for the desk, as in Flowbar: rejected; Muster's desk has
  no primary, so pause and resume, lock spreading and the arrangement are
  decided by each Mac's desk layer from the same inputs.
- Port Flowbar's `DeskArranger` for the simulator: not an allowed source
  (R2). The simulator's arrangement is a documented stand-in that keeps the
  saved origins and closes a gap a resized display leaves on its row.
- A separate watchdog process for a frozen `musterd` (R101): not built for
  this version, as the specification accepts.
- Run the simulator only inside this crate: rejected; the `sim` feature lets
  the platform and daemon slices test their glue against the same desk.

## Consequences

- The platform slice implements `Shim` over the C ABI and runs `pump` on the
  engine thread with a real `Clock`; the desk layer runs `Sharing`,
  `Availability` and `apply_members` from PeerLink state and delivers
  `Outgoing` values; crash recovery needs a file under the daemon's state
  directory written from `CrashJournal`.
- `TargetEngine::injected_modifiers_and_buttons` is the crash journal's
  source; a target that injects through anything else must report it there.
- The ported Flowbar tests differ where Muster's rules differ, and say so in
  their doc comments: a long native move lands where macOS's clamped
  position plus the raw delta puts it (R108), not where a delta-only fake
  does; a locked Mac is crossed with no button held (R111).
- Not in this slice: the Objective-C shim and its C ABI, the platform
  adapter, the wire encoding and PeerLink messages, the desk arranger, the
  daemon wiring, persistence of the crash file and the menu bar UI.

## Verification

### Source and narrow checks — 2026-12-09 (build Mac, serial under the build lock)

- `cargo clean -p muster-desk`, then `cargo check -p muster-desk --tests` and
  `cargo check -p muster-desk --tests --features sim`: clean.
- `cargo clippy -p muster-desk --tests -- -D warnings`, the same with
  `--features sim`, and `cargo clippy -p muster-desk -- -D warnings` (the
  library without the simulator): clean after fixing one `useless_vec` of
  the first run.
- `cargo test -p muster-desk` and `cargo test -p muster-desk --features sim`:
  125 passed each (38 from ADR 0422, 56 from part 1, 31 from part 2; 127
  after the review fixes below).
  - Part 1 covers R139 items 8 (`release_all_order`,
    `release_triggers_in_state_machine`), 9 (`escape_chord_policy`), 12–14,
    16–21, 23 (`interruptions_stop_after_three_in_sixty_seconds`), 26–31, 34
    (`inbound_queue_bounds`) and 35 (`remote_viewer_exclusion`), and the
    arbitration tests of item 22 ported from Flowbar. Item 25 (`ffi_layout`)
    belongs to the shim slice.
  - Part 2 adds item 15 (`lock_and_locked_use_policy`), item 24
    (`heartbeat_cadence`: 6,000 queued records, a clock that advances 2 ms per
    read, the longest heartbeat gap at most 200 ms and no watchdog trip),
    item 32 (`crash_recovery_file`, `crash_record_encoding_and_journal`),
    item 33 (`readiness_deadline_and_failure`,
    `readiness_deadline_and_failure_policy`), item 36
    (`remote_host_replace_revokes_visitor`), item 8 across the desk
    (`release_triggers_across_the_desk`: eleven triggers), item 31's policy
    half (`availability_states_and_gates`), and the ported Flowbar tests
    `three_macs_route_interleaved_monitors_and_rearrange_on_hotplug`,
    `surviving_pair_uses_original_layout_across_lock_and_peer_loss`,
    `lock_wake_reconnect_and_display_changes_resume_only_the_previously_active_desk`,
    `capture_that_stops_by_itself_resumes_the_desk_until_it_keeps_happening`,
    `relaunch_keeps_trying_while_the_displays_are_asleep`,
    `locking_one_mac_locks_the_others_without_echo` (and over the desk) and
    `only_a_lock_the_person_asked_for_locks_the_other_macs`; plus the chord,
    Secure Input, stall and user-activity tests over the simulator.
- `cargo fmt -p muster-desk`, then `cargo fmt -p muster-desk --check`: clean.
- With the files staged: `scripts/check-adr.sh origin/main` (decision
  records present), `python3 scripts/check-public-content.py` (0 findings),
  `python3 scripts/check-i18n.py` (entries follow ADR 0412; this slice adds
  no display text) and `(cd src/muster && python3 scripts/check-layers.py)`
  (28 crates follow the layer map).

### Review fixes — 2026-12-09 (build Mac, serial under the build lock)

Two reviews of this slice found these defects, now fixed:

- A source engine re-created by an adapter restart or relaunch started with
  Secure Input off and was never told it was still on, because
  `SecureInputWatch` forwarded only changes of its own reading (R133). It
  now compares with the engine's own state, and `SimDesk` polls it before a
  new engine arms. `SimDesk::restart_by_owner` used to replace the engines
  of a running adapter without re-arming them; it now pauses the desk,
  stops the adapter in order and rejoins under a new epoch (R143). A crash
  also forgot to re-apply a recorded Locked Use inhibit at the next start
  (R94).
- A Mac in Locked Use stayed a cursor target, so another Mac's pointer could
  enter it and stay invisible while every placement was refused (R92, R94);
  `Member::new` now withdraws placement during Locked Use.
- `SimShim` differed from the shim's contract: the console was checked
  before inhibit (R63, R66), ups and `post_repair_up` passed while inhibited
  (R63, R65), `set_caps_lock` had no gate (R76), `ack_restore` with a wrong
  id succeeded (R35, R140 item 5), and `physically_down` knew the hardware
  even with no tap running (R122, F4). Crash recovery therefore now gives a
  button the person held before the tap started one extra up, which R144
  accepts.
- R139 item 15 had no scroll case: `SimShim` gained a wheel event, and the
  part 1 and simulator tests send a scroll toward a locked target.
- `sim.rs` now carries the Flowbar MIT header for its desk glue, and the
  test counts above are attributed correctly.

New tests: `secure_input_survives_an_adapter_restart` and
`sim_shim_follows_the_gate_contract`; extended: `lock_and_locked_use_policy`,
`unavailable_mac_is_not_a_destination`, `crash_recovery_file`,
`crash_record_encoding_and_journal` and `destinations_follow_the_members`.
Each new or extended assertion fails when its fix is reverted (checked for
the Secure Input, gate order and placement fixes).

- `cargo clean -p muster-desk`, then `cargo check -p muster-desk --tests
  --features sim`: clean.
- `cargo clippy -p muster-desk --tests --features sim -- -D warnings` and
  `cargo clippy -p muster-desk --tests -- -D warnings`: clean.
- `cargo test -p muster-desk --features sim` and `cargo test -p muster-desk`:
  127 passed each (38 from ADR 0422, 56 from part 1, 33 from part 2).
- `cargo fmt -p muster-desk`, then `cargo fmt -p muster-desk --check`: clean.
- With the files staged: `scripts/check-adr.sh origin/main`,
  `python3 scripts/check-public-content.py`, `python3 scripts/check-i18n.py`
  and `(cd src/muster && python3 scripts/check-layers.py)`: pass.

### Coordinator checks still to run

- `cargo check --workspace --tests`, `cargo clippy --workspace --tests` and
  `cargo test --workspace` on macOS and in the Linux container, with and
  without `--features muster-desk/sim`.
- `cargo fmt --all --check`.
- The combined branch with the sibling slices: the ADR index row, the
  `MODULES.md` lines for the engine, one `docs/third-party/flowbar-MIT.txt`,
  and the shim slice's record and status codes against `shim.rs`.

### Device acceptance

Nothing here runs on a device by itself. With the shim and platform slices on
Mac-A, Mac-B and Mac-C: the heartbeat under real drain load and a frozen
process (R83, R101, D16); the chord and the watchdog restoring a dissociated,
hidden cursor; tap-disabled and re-enable retries under real load (R86,
R87); Secure Input from a password field at the source and the target
(R133–R135); lock, Locked Use, sleep and display changes on real consoles
(R91–R95, R73); lock spreading with real idle and power events; crash
recovery after killing `musterd` with keys and a button held; and a Remote
REPLACE while a desk visitor holds input (R146).
