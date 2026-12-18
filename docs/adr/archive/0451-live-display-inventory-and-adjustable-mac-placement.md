# ADR 0451: Live display inventory and adjustable Mac placement

- Date: 2026-12-10
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; built and tested on macOS; other platforms and device
  acceptance pending)
- Domain: desk
- Related: [ADR 0424](0424-macos-desk-input-adapter.md) (the engine
  thread's cadence); [ADR 0425](0425-desk-arrangement-layout-document-and-run-register.md)
  (the replica, the applied layer and re-arrange);
  [ADR 0428](0428-desk-v1-service-over-peerlink.md) (`Status` and
  admission); [desk-and-displays](../../architecture/desk-and-displays.md) §3,
  §5.10, §11, §13 (A4, A19, A20);
  [menu-bar-ui](../../architecture/menu-bar-ui.md) §4.6

## Context

The first two-Mac run on the installed build showed two problems with the
shared layout.

**Display changes on a paused Mac did not reach its peer.** The clean-room
engine thread polls displays every second and Secure Input every 200 ms only
while its `active` flag is set. musterd set it to "sharing on and the desk
running". The display reconfiguration notice comes from the tap thread,
which exists only while this Mac's capture is armed. So with sharing off,
after a chord stop or after a Flowbar stop, nothing read the displays again
until sharing turned on: a display plugged in, unplugged or rearranged on
that Mac stayed invisible to the other Mac. The rest of the path (links to
entries, `Inventory` frames, re-arrange and broadcast) already ran while
paused.

**Which Mac went on which side depended on timing.** Each Mac first writes
a layout with only its own displays. On the first `Inventory` from the
other Mac it re-arranges from that single-Mac layout: its own Mac is the
anchor, and Flowbar's `join` puts the other Mac against its rightmost
display. Each Mac therefore put itself on the left, and last-writer-wins on
the layout stamp decided which survived. Nothing in the code prefers a
side, but nothing let the owner choose one either, short of writing a whole
layout file for `muster desk layout --apply`.

Three more gaps showed up while reading the path:

- An inventory never said which display is built in (`built_in` was always
  false), so nothing could tell a laptop's own screen from an external one.
- After an Apply, a source that crossed at once under the old revision was
  refused with `STALE_GEOMETRY` and then held that Mac off for the full 2 s
  refusal hold, although the new revision was already there.
- When this Mac refused a newer layout and re-arranged from it, the layout
  it held was not used as a source, so an arrangement of three Macs could
  be lost to a newer layout written by one Mac alone.

## Decision

### Live displays

- musterd keeps the engine thread's `active` flag true for the whole run of
  the engine thread: `ThreadSide::tick` sends `set_active(true)` once per
  run (`forget()` already resets what was sent, so a restarted thread is
  told again). `Adapter::tick` drops its `active` argument. No clean-room
  module, `desk_input.rs` or `DeskInput.m` changes.
- R73's "at least once per second while the desk is active" and R133's
  "at least every 200 ms" still hold; the reads while paused are extra.
  Every read still goes through the engine's own display read, so R73's
  release-before-use order is kept, and while paused nothing is armed or
  seated anyway.
- Cost: one display list read per second and one Secure Input read per
  200 ms on a thread that already wakes every 200 ms for its heartbeat. A
  paused Mac now also reports Secure Input, which is accurate.
- A failed adapter has no engine thread, as before: its inventory is the
  last read until the owner turns sharing on again.

### Built-in displays

- `mac.rs` keeps a display UUID to built-in map, read on the engine thread
  through the shim's display list (`Shim::displays`, the same handle and
  thread). `start()` waits up to 1 s for the first answer, as it waits for
  the first display read, so the first inventory is right.
- After every display change the inventory is reported at once with the
  flags known, so nothing waits on the read, and a refresh is queued. The
  inventory is reported again only if a flag changed (a lid opened from
  clamshell).
- `Inventory` panels carry `built_in` on the wire (`desk.proto`
  `Panel.built_in = 4`, unchanged). A peer older than this ADR sends false.
- A flag that changes alone (read late, or a lid opened) goes out in the
  next `Inventory` but writes no layout revision: `Replica::rearrange_due`
  compares this Mac's displays with the basis its tiles were laid out
  against by UUID and native rectangle only, in any order, so a new flag
  or name moves no tile. The same holds for the first start after this
  ADR, whose stored basis has every flag false.

### Deterministic automatic placement

- `Replica::rearrange` uses the sources `[base.applied, base.tiles]`,
  followed by `[held.applied, held.tiles]` when the base is a newer layout
  this Mac refused.
- A source that places fewer than two Macs is left out. A layout one Mac
  wrote alone records nothing about where the other Macs go.
- Two Macs that meet with layouts of their own are therefore both new to
  the arranger. `arrange` sorts Macs by `DeviceId`: the lower one keeps its
  native coordinates and the other joins it through Flowbar's `join`. Both
  Macs compute the same layout whichever solo layout won, so they converge.
  A lone Mac re-arranges to its native coordinates.
- This placement is only a starting point. No side is preferred or
  expected, and the owner changes it in one step.

### Placement, the one arrangement action

- CLI: `muster desk place <mac> --right-of|--left-of|--above|--below <mac>`
  (exactly one side), run on any member. Names resolve as for the other
  desk commands. `muster desk layout --apply FILE [--force]` stays for any
  other arrangement.
- Wire: `DeskRequest.place = 16`, `DeskPlace { device_id = 1; DeskSide
  side = 2; of = 3 }`, `enum DeskSide { UNKNOWN, RIGHT, LEFT, ABOVE, BELOW
  }`, answered with `DeskStatus`. The engine command `Place` calls
  `Replica::place`.
- `arrange::place` (Muster's own, not from Flowbar):
  - **Anchor.** A Mac's only built-in display; else its display at native
    (0,0), its main display; else its first display by (y, x).
  - **Translation.** Every other Mac keeps its desk frame. The moved Mac
    keeps its native arrangement and moves as a whole so that its anchor
    touches the other Mac's anchor: right and left align the tops, above
    and below align the left edges.
  - **Overlap.** If a moved display overlaps a fixed one, the moved Mac
    slides further away along the same axis by the smallest distance that
    clears every overlap. The distance is logged.
- `Replica::place` checks that both Macs' displays are known (live, or
  cached for a disconnected member) and that the other Mac is on the
  layout, builds the draft, refuses one that would leave a display no edge
  reaches, and commits it through `apply_layout`. The placement is an
  Apply: validated, written one lamport above everything seen, with the
  applied layer recorded for every Mac in it, so later hotplugs, scale
  changes and arrangement changes keep it.
- Errors: displays not synced yet answer `UNAVAILABLE`; a Mac not on the
  layout, a Mac beside itself, an unknown side or an unreachable result
  answer `INVALID`.
- **Keeping it (critic U3-1).** Another Mac that had not seen the
  placement may re-arrange the layout before it in the same round. That
  layout has the placement's lamport and wins on the author alone, and
  adopting it would undo the placement after the command reported
  success. For 2 s after a placement, the Mac that wrote it checks every
  layout it adopts. It places again, once, and logs it, only over such a
  re-arrange: a layout no newer than the placement (a Mac that saw it
  writes above it) whose applied layer is the one held before the
  placement (a re-arrange copies its base's applied layer; an Apply or a
  placement writes its own). A second undo in the window is logged and
  left. Any other layout that moves the placed Mac, one written above the
  placement or another Mac's Apply or placement at the same time, stands
  by last-writer-wins and ends the watch: placing over it would undo a
  command that reported success on that Mac. A local Apply ends the watch
  too.

### Status after a new revision

- When this Mac's layout revision changes (adopted, written, re-arranged,
  applied or placed), the next tick sends `Status` again on every inbound
  link, even unchanged. A source that was refused with `STALE_GEOMETRY`
  lifts its refusal hold on the next `Status`, so a crossing right after an
  Apply or a placement waits about one 50 ms tick and a round trip, not
  2 s.
- That `Status` may leave before an `Enter` under the older revision
  arrives. So a `Refuse{STALE_GEOMETRY}` for an `Enter` whose layout stamp
  is not this Mac's also makes the next tick send `Status` again on that
  link, after the `Refuse`. A refusal for an entry point off this Mac's
  displays does not, so a source with a bad point still waits out its
  hold.

### Showing the layout

- `DeskTile` gains `bool built_in = 5`. Layout tiles in `DeskDocSummary`
  also carry `local`, from the newest inventory known.
- `muster desk status` prints the layout in this Mac's coordinates (origin
  at its display at native (0,0)), each tile labelled built-in or external,
  this Mac first.
- The menu bar editor's future "Put Mac-B on the Right of Mac-A" action
  sends the same request (menu-bar-ui §4.6; not built here).

## Alternatives

- **Change the clean-room cadence** so displays are polled while paused.
  Not needed: setting the existing flag from open code gives the same
  result without touching a clean-room module.
- **Order the automatic placement by Mac name or by who invited whom.**
  Names can change and are not authenticated, roster lag can make two Macs
  disagree, and the arranger does not see invites. `DeviceId` is stable and
  the same on both Macs.
- **Make `join` align built-in or main displays.** It would break parity
  with Flowbar's arranger and its ported tests, and still not let the owner
  choose a side.
- **Store a left/right relation in `DeskDoc`.** It needs a `desk.proto`
  change. The applied layer with `settle` and `connect` already keeps the
  placement through display changes in every case checked.
- **Wait after a placement and report failure instead of placing again.**
  The owner asked for one command; a bounded retry keeps it one command in
  the race the critic found.

## Consequences

- A display plugged in, unplugged, resized or rearranged on a Mac whose
  sharing is off or stopped reaches its peers within about 1 s, plus one
  round trip and the 100 ms apply step.
- The automatic placement is the same on both Macs and does not depend on
  timing. Layouts written before this change that place both Macs keep
  their arrangement: they are two-Mac sources.
- The owner sets any side in one command, and every Mac shows it within
  one apply round.
- A crossing right after an Apply or a placement is no longer held for 2 s.
- Two placements, or a placement and an Apply, run on different Macs at the
  same moment resolve by last-writer-wins, as concurrent Applies do: the
  guard never places over another Mac's deliberate write, and one command
  of the two is undone although it reported success.
- Known limit: a member removed and added again is arranged from scratch,
  because no layout places it any more, so the automatic placement comes
  back. Running `place` again restores the owner's choice.
- With three or more Macs a placement that would leave a Mac unreachable
  (for example moving the middle Mac of a row away) is refused; the owner
  moves the Macs in another order or uses `layout --apply`.
- The `DeskTile` and `DeskSide` additions are append-only. The Swift and
  HarmonyOS copies are regenerated; no Swift or ArkTS code reads them yet.

## Verification

### Built and tested (2026-12-10, one Mac, after main was merged in)

ADRs 0449 to 0452 were built and tested together on macOS at the branch
head, with main merged in. The tests listed below as written, not run, ran
in this round.

- `cargo check --workspace --all-targets`: no warnings.
- `cargo clippy --no-deps --all-targets` on muster-core, muster-proto,
  muster-desk, muster-net, muster-platform, musterd and muster-cli: only
  the lints main already has.
- `cargo fmt --all -- --check`: only the three files main already has.
- Tests passed: muster-core 132, muster-proto 33, muster-desk 202,
  muster-platform 145, muster-net 118, muster-cli 17, the musterd library
  333, musterd's `desk_service` 96 in each of five runs, and musterd's
  other integration tests 39. The ignored tests are the existing device
  and manual ones; none is new.
- The Swift `MusterCore` target builds with the regenerated copy, and
  regenerating the Swift and HarmonyOS copies again changes nothing.
- Not covered here: Linux, Windows, Android and HarmonyOS builds, signed
  builds and device acceptance.

### Checked by the author (2026-12-10, this Mac, without compiling)

The owner's rule for this round allows no compiler. Nothing was built and
no test was run; build, tests and device acceptance are pending the
coordinator's round.

- Read for compilation: every caller of `Adapter::tick` and
  `ThreadSide::tick`, the `Kind` match in `mac.rs`, every `v1::DeskTile`
  literal (the new `built_in` field), every `DeskRequest` op match in
  `musterd` (`apply()`'s engine-answers arm lists `Place`), the
  `DocError` `Display` arms, the callers of `muster-cli`'s `names()`, and
  the test helpers in `musterd/tests/desk_service.rs`, whose signatures are
  unchanged.
- The expected layouts in the new `arrange` and `doc` tests were worked
  through by hand, for every side in both Mac orders.
- No clean-room module, `desk_input.rs` or `DeskInput.m` was edited.
- `rustfmt --edition 2024 --check` on each touched Rust file.
- `protoc-gen-swift` 1.38.1 and pbjs regenerated the Swift and HarmonyOS
  copies; the diffs are the new message, enum and fields.
- `scripts/check-public-content.py`, `scripts/check-i18n.py`,
  `src/muster/scripts/check-layers.py` and `scripts/check-adr.sh
  origin/main`.

### Review findings (2026-12-10, checked by reading, without compiling)

- **The guard placed over the owner's writes on another Mac** (two
  reports). Confirmed by tracing `place_reaches_both_macs_at_once`: a
  `place` on Mac-B within 2 s of one on Mac-A made Mac-A place again and
  Mac-B answer, three revisions instead of one; a `layout --apply` on
  Mac-B would have been undone outright. Fixed: `PendingPlace` keeps the
  placement's stamp and the applied layer held before it, and
  `keep_placement` places again only over a layout no newer than the
  placement with that applied layer; anything else ends the watch. A
  local Apply clears the watch. `apply_doc` takes the adopted layout's
  stamp and applied layer before a re-arrange can write over it.
- **A built-in flag change alone wrote a layout revision.** Confirmed:
  `rearrange_due` compared whole `InventoryPanel`s. Fixed: it compares UUIDs
  and native rectangles only (`same_geometry`).
- **The engine half of the guard was untested.** Fixed with a pure test of
  `PendingPlace::unseen_rearrange` and a `desk_service` test in which the
  test plays Mac-B on a raw link.
- **`new_layout_sends_status_again` did not exercise a refusal hold.**
  Confirmed: the raw source keeps no hold, and the test hook
  `DeskHandle::enter` takes none either. Reading it also showed a race:
  the `Status` for a new revision can leave before an `Enter` under the
  older revision arrives, and then nothing follows the `Refuse`. Fixed: a
  `Refuse{STALE_GEOMETRY}` for an older stamp sends `Status` again on that
  link, and the test now checks that a `Status` follows the `Refuse`. A
  two-Mac test that crosses right after a placement was not added: whether
  the source has adopted the new layout before its `Enter` goes out is a
  race the test cannot set, so such a test passes with or without the
  change; the source half (`Holds::status` lifting a hold) is covered by
  the `capture.rs` unit tests.
- **Nothing tested `DeskTile.local` and `built_in` in `DeskStatus`.** Fixed
  with a `desk_service` test on both Macs, layout and applied tiles, which
  also covers the flag change above.
- **`muster desk place` help said "this Mac" for the named Mac.** Fixed:
  "Put it right of MAC" and so on, with a help-text assertion.
- Read for compilation: every use of `PendingPlace` and `self.placing`
  (no longer `Copy`), the `keep_placement` caller, the `AppliedTile`
  import, `Reason` and `Enter::layout` in `target_enter`, every
  `rearrange_due` caller, and the new test helpers' types. No clean-room
  module was edited, and no `.proto` changed. Rerun: `rustfmt --edition
  2024 --check` on the four touched Rust files, `check-public-content.py`,
  `check-i18n.py`, `check-layers.py` and `check-adr.sh origin/main`. Build
  and tests are pending the coordinator's round.

### Written, not run

- `muster-desk`: `arrange::place_tests::place_single_displays_on_every_side`,
  `place_mac_b_on_every_side_of_mac_a`, `place_mac_a_on_every_side_of_mac_b`,
  `place_follows_the_other_desk_frame`, `place_uses_the_anchor_named`;
  `doc::tests::solo_layouts_converge_with_the_lower_id_native`,
  `lone_mac_rearranges_to_native`,
  `refused_newer_solo_layout_keeps_the_held_pair`,
  `place_on_every_side_in_both_orders`,
  `place_falls_back_to_the_main_display`, `place_refusals`,
  `placement_survives_display_changes`,
  `placement_holds_until_a_concurrent_rearrange_undoes_it`,
  `flag_or_name_change_needs_no_rearrange`.
- `musterd` unit: `desk::mac::tests::inventory_carries_built_in` and
  `desk::mac::tests::paused_hotplug_is_reported` (macOS);
  `desk::tests::desk_requests_refused_from_a_member` (extended with
  `Place`); `desk::engine::tests::placement_guard_judges_only_unseen_rearranges`.
- `musterd` `desk_service`: `place_reaches_both_macs_at_once` (now also
  one revision per placement), `new_layout_sends_status_again` (now also
  a `Status` after a stale `Refuse`),
  `placement_guard_places_again_only_over_an_unseen_rearrange`,
  `status_tiles_carry_native_rectangles_and_built_in`,
  `pair_layout_converges_whatever_lamport`,
  `threaded_paused_hotplug_reaches_peer` (macOS).
- `muster-cli`: `desk::tests::desk_place_takes_one_side` (now also the
  help text), `desk::tests::layout_prints_in_this_macs_coordinates`.

### Pending

- Build and tests on macOS, Linux and Windows; Swift and HarmonyOS builds
  with the regenerated copies.
- The real shim's built-in flag on a laptop with an external display.
- Device acceptance A4, A19 and A20 (desk-and-displays §13).
