# ADR 0422: Portable desk input model and geometry

- Date: 2026-12-09
- Status: Proposed; source and narrow checks only, coordinator checks and device acceptance pending
- Related: [DESK_INPUT_SPEC](../DESK_INPUT_SPEC.md) (the clean-room specification; R.. below
  are its requirement numbers), [MODULES](../MODULES.md),
  [ADR 0115](0115-target-scoped-local-input.md),
  [ADR 0164](0164-the-daemons-main-thread-serves-the-window-server.md),
  [ADR 0349](0349-remote-key-forwarding-and-input-capture.md),
  [ADR 0412](0412-display-strings-in-english-and-chinese.md); the Flowbar MIT notice
  `docs/third-party/flowbar-MIT.txt` (added by a sibling slice of this migration)

## Context

Flowbar's Universal Control (one keyboard and pointer across several Macs) and
its display management move into Muster, and Flowbar is then retired. The
owner decided (decision list of 2026-12-09, referred to as `decisions.md` in
the specification): Flowbar's input helper is GPL-2.0-only and derived from
Deskflow, so it is rewritten clean-room under Apache-2.0 (item 1); there is no
wire interoperation with Flowbar (item 2); a locked Mac accepts pointer entry
only, and each target Mac holds a receiver-owned desk grant (item 5);
Flowbar's own Swift code is MIT, so logic ported from it carries an MIT notice
in `docs/third-party` (item 7); ADR numbers start at 0417 (item 8).

The clean-room process (R1–R3): a separate session wrote the functional
specification from allowed sources only (Flowbar's MIT Swift files, Muster's
own code and ADRs, Apple's public SDK headers and documentation, the USB HID
Usage Tables). This slice was then written only from that specification and
the sources its R2 allows. Its author opened the specification, the owner's
decision list, exactly two allowed Flowbar MIT files
(`Sources/Flowbar/Universal/DeskTopology.swift` and
`Tests/FlowbarTests/UniversalControlTests.swift`), Muster code in this
worktree, and the macOS SDK 27.2 headers `HIToolbox/Events.h`,
`HIToolbox/Keyboards.h`, `IOKit/hidsystem/IOLLEvent.h`,
`CoreGraphics/CGEventTypes.h` and `IOKit/hid/IOHIDUsageTables.h`. It did not
open Flowbar's `Sources/FlowbarInput/` or `LICENSES/`, any Deskflow, Synergy,
Barrier or Input Leap source or report, nor the coordinating session's
analysis notes, quarantined material or architecture drafts.

The specification splits the macOS adapter into Shared Rust policy (R8) and a
thin Objective-C shim that only performs OS calls (R9). This is the first
slice: the platform-independent foundation every later slice (shim, engine,
wire encoding, menu bar) builds on.

## Decision

Add the pure Rust crate `src/muster/crates/muster-desk` (layer 3, Services;
depends only on `muster-core` for `DeviceId`). It has no OS calls, I/O or
runtime, so it builds and tests on Linux CI as well (R7).

- `event` — the portable event model of R12–R16 with the normative names of
  R14: `DeskPoint`, `LocalPoint`, `Delta`, `SourceTime`, `Epoch`, `Button`,
  `ScrollPhase`, `MomentumPhase`, `KeyCode`, `Modifiers`, `Locks`,
  `LayoutClass`, `KeyboardType`, `DeskEvent`, `DeskBody`. These typed values
  are the only form in which desk input crosses processes or machines; no
  serialized `CGEvent` bytes and no Flowbar helper or peer protocol (R5).
  `Modifiers` bits 0–7 follow the HID usages `0xE0..=0xE7` (left Control,
  Shift, Alt, GUI, then the right sides) and bit 8 is Fn (R19).
- `keymap` — the code space of R17–R18 and `keymap::macos`: the 120-row table
  of Appendix A (R24), forward and reverse mapping with the four inbound-only
  aliases (R25, R26), the flag bits of R20, injected flags (R22), intrinsic
  flags and their diagnostic comparison (R23), flags-changed decoding (R21),
  and the layout class of `KBGetLayoutType` (R27).
- `validate` — `StreamState::check`/`commit`/`admit`: every item of R28 for an
  inbound event, with the release exception of item 2, held-set bounds
  without heap growth (R28 item 8, R29), and per-reason counters. Also
  `RecordValidator` for shim records (R11): sequence gaps and regressions,
  enum values, numeric ranges, and mode generations Rust never published.
- `rate` — source coalescing (R30), the target's token buckets (R31, integer
  GCRA), and the bounded outbound and inbound queues (R32).
- `geometry` — `Rect`, `Panel`, `Topology`, `Position`: the panel mapping of
  R12, layout validation of R72 (1–64 panels, at most 16 per Mac, unique ids,
  valid rectangles of equal frame and local size, no overlap), and edge
  traversal of R109 (`moved`, `moved_avoiding`), ported from Flowbar's MIT
  `DeskTopology`; the file header cites `docs/third-party/flowbar-MIT.txt` (R4).

Points the specification left to the implementation, decided here:

1. Shim record codes, which the shim slice's `DeskInput.h` must mirror:
   `MI_REC_EVENT` 0, `MI_REC_NOTICE` 1; origin Ours 0, Hardware 1, Other
   synthetic 2; dispositions `PASSED` 0, `SUPPRESSED` 1, `PASSED_PREHELD` 2;
   notices 1–9 in the order R54 lists them (0 = none). Ring records carry
   `seq` from 1; a sticky notice that `drain` emits from the bitmask carries
   `seq` 0 and is exempt from the sequence check. Shim records must also meet
   R28's numeric bounds.
2. The policy gates of R28 item 10 let releases and `Held` through, as R31
   does for rate limits and R63 for a locked console: neither can act on the
   Mac, and dropping a release could leave a key stuck. A `Lock` (Caps Lock)
   counts as keyboard input for the keyboard gate.
3. A scroll in phase `MayBegin` opens a gesture for validation, so its
   `Cancelled` is accepted.
4. Sequences keep counting across generations within an epoch; a new epoch
   (`rearm`) restarts the fence.
5. A full inbound queue drops a keepalive; a release that finds no motion or
   mid-gesture scroll to replace resets the stream (`release_all` covers it);
   momentum `Continue` merges like `Changed`. A full outbound queue drops a
   keepalive like motion.
6. Layout validation additionally refuses two panels of one Mac that overlap
   in that Mac's local coordinates, so a local point maps to one desk point.
   A `Position` names its panel by index, and `moved_avoiding` takes the
   devices another stream reserves instead of a filtered topology.

`docs/DESK_INPUT_SPEC.md` is the specification copied verbatim, except that
two references to the coordinating session's scratch folders were removed
(the decision list's path on the "Owner decisions" line, and the list of
scratch folders at the end of R3's forbidden sources).

No protobuf schema changes; no field numbers are used. No user-visible text
is added (errors are typed; a later UI slice maps them to catalog keys).

## Alternatives

- Reuse Flowbar's input helper, or any Deskflow-derived code: rejected by the
  owner (decision 1, GPL-2.0-only).
- Generate the key table from the SDK header at build time: rejected, Linux CI
  has no macOS SDK. Instead the table is literal, a unit test compares it row
  by row with Appendix A of the repository specification, and this slice
  cross-checked Appendix A once against the SDK 27.2 headers.
- Put the model in `muster-core` (foundation): rejected; `muster-core` is the
  trust model, and the foundation may not depend on another workspace crate.
- Put validation and the tables in `muster-platform`: rejected; AGENTS.md puts
  validation and state in Shared Rust, and the platform crate does not test on
  Linux.
- Floating-point token buckets: rejected for integer GCRA, which is exact and
  cannot drift.
- `serde` derives now: deferred to the wire-encoding slice in `muster-proto`.

## Consequences

- Later slices get one tested vocabulary: the shim adapter converts its
  records into these types after `RecordValidator`, the engine routes with
  `Topology::moved` and admits inbound input with `StreamState::admit`.
- The record codes above are an ABI contract with the shim slice; changing
  one needs both sides in one change.
- Until the sibling slice adds `docs/third-party/flowbar-MIT.txt`, the MIT
  reference in `geometry.rs` points at a file that is not yet in the tree; the
  two must land together.
- Not in this slice: the mode state machine, arbitration and claims (R8 items
  1, 3–5), the native-motion edge rule and park points (R108, R114), click
  counting, scroll binding, keepalive, Secure Input and lock policy, crash
  recovery, the C ABI and shim (R33 onward), the wire encoding, and the menu
  bar UI.

## Verification

### Source and narrow checks — 2026-12-09 (build Mac, serial under the build lock)

- `cargo check -p muster-desk --tests`: clean.
- `cargo clippy -p muster-desk --tests`: clean after fixing three warnings of
  the first run (`needless_range_loop`, `manual_checked_ops`,
  `type_complexity`).
- `cargo test -p muster-desk`: 37 passed, including R139 items 1–7
  (`keymap_forward_is_total_over_events_h`, `keymap_forward_is_injective`,
  `keymap_round_trip_identity`, `keymap_aliases_map_inbound_only`,
  `keymap_unmapped_codes` with `unknown_key_codes_are_rejected`,
  `intrinsic_flags_table`, `modifier_flags_compose`,
  `flags_changed_decoding`), item 10 (`validation_rules`; property tests
  `validation_never_panics` and `shim_record_validation_never_panics`), item 11
  (`rate_limits_never_drop_releases`, `motion_coalescing_preserves_deltas`),
  item 27 (`release_all_fences_in_flight_downs_and_late_releases_apply`), and
  the geometry subset of item 22, ported from Flowbar's MIT tests:
  `lost_corner_display_connects_remaining_arms`,
  `interleaved_panels_keep_native_origins`,
  `vertical_partial_edges_negative_coordinates`,
  `gaps_corners_large_deltas_do_not_teleport`,
  `invalid_and_overlapping_rejected`; plus queue, token bucket, mapping and
  layout-limit tests.
- `cargo fmt -p muster-desk`; `python3 src/muster/scripts/check-layers.py`
  (28 crates follow the layer map); `scripts/check-adr.sh origin/main`;
  `python3 scripts/check-public-content.py`; `python3 scripts/check-i18n.py`.
- Appendix A against macOS SDK 27.2: a one-off script compared all 120 names
  and virtual key codes with `HIToolbox/Events.h` and every keyboard-page
  usage with `IOKit/hid/IOHIDUsageTables.h`: no difference; the four alias
  usages (Non-US #, Help, Return, Locking Caps Lock) match too.

### Coordinator checks still to run

- `cargo check --workspace --tests`, `cargo clippy --workspace --tests` and
  `cargo test --workspace` on macOS and in the Linux container (the crate must
  build there: it reads `docs/DESK_INPUT_SPEC.md` with `include_str!` in a
  test and uses no macOS API).
- `cargo fmt --all --check` (three failures already on `main` are not from
  this slice).
- The combined branch with the sibling slices: `docs/third-party/flowbar-MIT.txt`
  present, ADR index order with 0418–0421, and `MODULES.md` merges.

### Device acceptance

Nothing in this slice runs on a device by itself. What only devices can show
comes with the shim and engine slices on Mac-A and Mac-B: the intrinsic-flag
table against real keyboards (R23 diagnostics), ISO and JIS rows and
keyboard-type carriage (OPEN-1, D3), traversal on real arrangements and
display changes (D2, D14), and end-to-end motion latency with coalescing and
the target's rate limits in place (D18).
