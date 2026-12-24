# ADR 0425: Desk arrangement, layout document and run register

- Date: 2026-12-09
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; source and narrow checks only, coordinator checks and device acceptance pending)
- Domain: desk
- Related: [ADR 0421](0421-desk-displays-and-menu-bar-design.md) (desk and
  displays design, the umbrella record; on its own branch at the time of
  writing), [ADR 0422](0422-portable-desk-input-model-and-geometry.md)
  (`muster-desk` foundation and `geometry`), ADR 0423 (the desk engine and
  its `sim` harness, on its own branch), ADR 0428 (the `desk.v1` service that
  carries these values, planned), [DESK_INPUT_SPEC](../../DESK_INPUT_SPEC.md);
  the Flowbar MIT notice
  [`docs/third-party/flowbar-MIT.txt`](../../third-party/flowbar-MIT.txt)

## Context

Universal Control moves from Flowbar into Muster without a coordinator Mac
(owner decision 3 of 2026-12-09: paired PeerLink members, no coordinator
setting). Flowbar's coordinator owned the desk layout and the
running/paused state; in Muster every Mac admits visitors to its own seat,
so the layout and the run state must be replicated among the desk members
with no arbiter, and still:

- each Mac stays authoritative about its own displays, so no member can
  add, drop or resize another Mac's displays;
- a display that is unplugged and plugged back in returns to where the
  person put it (Flowbar's saved panels);
- Macs that re-arrange concurrently converge;
- the release chord stops the whole desk and only the owner's Resume
  restarts it, in a new activation (R14 epoch) that fences every older
  stream;
- stamps are bounded, so a stale or hostile one cannot wedge a register.

This is slice S5 of the delivery plan. It is an open slice: its author read
the design (architecture §5.9, §5.10 and the arranger test map), and its
modules sit beside the clean-room modules of ADR 0422 in `muster-desk`. It
was written on a base that holds ADR 0422 only (S1 and S3 are on their own
branches); it reads `geometry`, `event` and `validate` and changes none of
the clean-room modules.

## Decision

Add three open modules to `src/muster/crates/muster-desk`, exported from
`lib.rs`. They stay pure: no OS calls, no I/O, no clock, no randomness.

- `arrange` — the deterministic arranger, ported from Flowbar's MIT
  `DeskArranger.swift` (file header cites `docs/third-party/flowbar-MIT.txt`):
  `arrange(peers, remembered)`, `is_connected`, `seam`. Peers are sorted by
  device, ties follow Swift's `min(by:)`/`max(by:)` (first wins) and stable
  sorting, and the floating-point operations keep Flowbar's order, so the
  port gives the same layouts. The nine Flowbar tests are ported one-to-one
  with the Macs renamed Mac-A, Mac-B and Mac-C.
- `doc` — `DeskDoc` (layout stamp, tiles, applied layer, run value),
  `Stamp`, `Inventory`, `Replica`, this Mac's copy with the inventories
  and membership it is checked against, and `Stored`, what the store keeps
  of a replica across restarts.
- `run` — `Run`, `RunRegister`, `Delivery`, `mint_epoch`.

Rules, as the design states them:

- **LWW.** The layout and the run value are each last-writer-wins on
  `(lamport, author)`; `Stamp`'s derived order is that order. Every local
  write takes `highest seen + 1` with `checked_add` and is refused rather
  than written at `2^62`. Received stamps need `lamport < 2^62` and an
  author of exactly `size_of::<DeviceId>()` bytes (`Stamp::from_wire`); a
  document outside its bounds (also more than 64 tiles or applied tiles, more
  than 16 Macs, an invalid applied tile) is a protocol error and is dropped
  whole without raising the highest seen value. The author is a tie-break,
  never an identity.
- **Inventory authority.** A received layout is adopted only if it is newer,
  passes `geometry` validation (tiles as panels) and, for every accountable
  member whose inventory arrived on the current link, has exactly that
  member's displays (same UUIDs, same sizes). A member is accountable if
  this Mac holds an entry for it or the layout places it (decision 2). Tiles
  of non-members are dropped from the effective topology. The most recent
  inventory a device sent on its current link replaces the cache whatever
  its `rev`; within a link a `rev` not above the last one is a duplicate; an
  inventory from another link is ignored.
- **Applied layer.** Only `apply_layout` replaces it, and only for the Macs
  in the draft, each with its native rectangle at the time (Flowbar
  `applyLayout`, MIT). Automatic re-arranges copy it unchanged. It is exempt
  from the inventory and overlap checks, keeps the bounds and the 64 cap, and
  applied tiles of non-members are ignored when used and dropped at the next
  Apply.
- **Re-arrange.** `rearrange` calls `arrange(peers, remembered: [applied,
  tiles])` and publishes one lamport above everything seen. It is due when
  this Mac's own displays changed or are misrepresented (decision 3), or
  when this Mac refused a newer layout (decision 9). (Since ADR 0451 the
  held layer follows the refused one's as a source, and a source that
  places fewer than two Macs is left out, so two Macs that meet with
  layouts of their own arrive at the same layout whichever was newer. A
  placement, `Replica::place`, is the owner's one-step Apply.)
- **Run register.** The chord writes `active = false`, reason `Chord`, and
  keeps the epoch. Resume writes `active = true` in a new epoch above the
  highest lamport seen, so a stale or hostile stop never outranks it. Adopting
  a value reports whether streams end (stop or new epoch); `admits(epoch)`
  answers the `STALE_EPOCH` check. The register remembers who delivered
  its value (`Delivery`), for "stopped by" and "via" attribution.

Points the design left open, decided here:

1. **The two registers merge independently.** Bounds apply to the whole
   frame; validation and inventory authority apply to the layout only. A
   run value needs only the gate and the bounds (architecture §5.9), so a
   stop is never held back by a layout that does not match a member's
   displays yet.
2. **Members and entries are two sets.** `Replica::set_members` takes the
   roster's desk candidates: whose tiles may appear (a Mac reachable only
   through another one still shows) and whose inventories are kept.
   `Replica::set_entries` takes the candidates this Mac's owner added, this
   Mac's half of each pair. Only *accountable* members, those this Mac holds
   an entry for plus those the layout in question places, must appear with
   their live displays in a layout this Mac adopts, and only they are placed
   by a re-arrange. A candidate that is merely connected (it added this Mac,
   or this Mac declined its invite) neither blocks a layout nor is added to
   the desk (D5: Macs are added one by one). Once a layout places it, its
   tiles are checked like any connected Mac's, and re-arranges keep it. The
   per-frame gate (a candidate holding an entry here) stays the caller's
   (S8); `receive` also refuses a sender that is not a member.
3. **This Mac's own tiles** are exempt from the authority check: a newer
   layout that misrepresents this Mac is adopted, and `rearrange_due()`
   then asks the daemon to re-arrange. A re-arrange is also due while this
   Mac's own inventory differs in any field (native origins included) from
   the one it last wrote the layout against. Because a tile carries no
   native rectangle, the replica keeps that inventory, the *own basis*, and
   remembers its tiles with it, as Flowbar remembered its previous topology.
   The basis is part of what the store keeps (`Replica::stored`, restored by
   `Replica::restore`), so a native change made while musterd was down is
   still followed after a restart. A replica restored without a basis takes
   its first own inventory as the basis.
4. **A connected member that has not sent its inventory on the current link
   yet** is neither checked nor shown in the effective topology; Apply refuses
   to place it (`NotSynced`).
5. **Members without a live inventory keep their tiles in a re-arrange.** A
   disconnected or not-yet-synced member enters the arranger with the tiles
   the layout has for it, its native rectangles taken from the cache when the
   cache matches every tile and from the tiles' own frames otherwise. So a
   re-arrange never drops or resizes a display of a Mac whose live inventory
   this Mac does not have, which another member would refuse. The effective
   topology shows a disconnected member's tiles the same way (offline tiles).
6. **Apply** takes the whole layout and meets the check peers apply. The
   draft must place every display this Mac knows live and must show: its
   own and those of every connected, synced entry; a draft that leaves one
   out is refused with `Misrepresents`, as Flowbar refuses an Apply whose
   display list changed. While an entry is connected but not synced yet, the
   Apply is refused with `NotSynced`, because its displays cannot be placed.
   Each Mac in the draft must be placed with exactly its displays: this
   Mac's and synced members' live ones, a disconnected member's as the
   layout has them (or, when it has none, its cached inventory). A Mac with
   no displays at the time is not in the draft and keeps its applied tiles,
   so its display returns to its applied place. More than 64 applied tiles
   after the Apply are refused. An empty arrangement is never written.
7. **Run register details.** The value nobody has written is running, in the
   nil epoch, with the zero stamp. Resume is refused while running and with
   the current or nil epoch. The epoch comes from the caller's randomness
   through `mint_epoch` (a version 4 UUID, never nil), keeping the crate free
   of OS calls. A chord at the ceiling is refused like any write; the chord's
   local half (ending streams, revoking visitors) never depends on it. Reason
   codes this version does not write are kept as `RunReason::Other`. Who
   delivered the value is a `Delivery`: `Here` (the initial value or this
   Mac's write), `Peer(device)`, or `Unknown`, which a restore uses when the
   store did not keep it. `Unknown` is never shown as this Mac, whatever the
   stamp's author, because the author is unauthenticated.
8. **Arranger test 9** tests `arrange::seam` and cross-checks it with
   `Topology::moved`: the geometry has no separate adjacency function, and the
   test only reads `geometry`.
9. **A refused newer layout is this Mac's to correct.** When this Mac
   refuses a newer layout because an accountable member's live displays are
   not on it, nobody else may correct it: on a chain Mac-A, Mac-B, Mac-C
   where only Mac-B sees both ends live, two concurrent changes at the ends
   would otherwise leave three different layouts. So the replica keeps the
   newest such layout and `rearrange_due()` holds until this Mac writes or
   adopts a layout at least as new. The re-arrange starts from the refused
   layout, not the held one: it is newer, and it carries what its writer saw
   live of Macs this Mac only knows from the layout. Every such rewrite then
   adds what the rewriting Mac sees live, and the replicas converge. A layout
   refused as invalid makes nothing due.

No protobuf schema changes; no field numbers are used. No user-visible text
is added: errors are typed and their `Display` is diagnostic.

**Deviation from the plan.** Plan S5 also adds a self dev-dependency,
`muster-desk = { path = ".", features = ["sim"] }`, so that later tests run
the `sim`-gated engine tests. This slice's base has no `sim` feature (it
comes with ADR 0423), so the dev-dependency is not added here; the
coordinator adds it when rebasing this branch onto ADR 0423. None of this
slice's modules or tests use `sim`.

## Alternatives

- **An elected coordinator that owns the layout,** as in Flowbar: rejected
  by the design (no coordinator, no failover, fewer parties see input).
- **Rejecting the whole document when its layout fails a check:** a chord
  stop piggybacked on a stale layout would never reach that Mac. The
  registers merge independently instead (decision 1).
- **Arranging only the Macs with a live or cached inventory:** a re-arrange
  would then drop or reshape the tiles of a Mac only another member can see,
  that member would refuse the result, and the desk would stop converging.
  Kept tiles stand in instead (decision 5).
- **Re-arranging only when the layout misrepresents this Mac's displays:** a
  changed native arrangement (a new main display) with unchanged sizes would
  never be followed, unlike Flowbar. Any change of the own inventory makes a
  re-arrange due (decision 3).
- **Every connected candidate accountable:** one Mac adding this one without
  being added back would freeze this Mac's layout, and this Mac's next
  re-arrange would put that Mac on everyone's desk. Entries and placed Macs
  only (decision 2).
- **Re-arranging whenever the held layout misrepresents any connected Mac:**
  every neighbour of a Mac whose displays change would race that Mac's own
  re-arrange, without the native basis only the owner has. Only a refused
  newer layout makes a neighbour write (decision 9).
- **Correcting a refused layout from the held one:** with two Macs that each
  see a different end of the desk live, each would write the other's stale
  tiles back, for ever. The rewrite starts from the refused layout
  (decision 9).
- **Random epochs inside the crate:** would need OS randomness in a crate
  that has none; the caller passes random bytes to `mint_epoch`.

## Consequences

- S8 (`desk.v1`) converts frames with `Stamp::from_wire`, gates each frame,
  keeps `set_members` (roster candidates) and `set_entries` (this Mac's desk
  entries) current, calls `Replica::receive`/`receive_inventory`/`link_up`/
  `link_down`, re-arranges whenever `rearrange_due()` holds after an event,
  publishes what `rearrange`, `apply_layout`, `chord` and `resume` return,
  and sends every layout it writes or adopts to its connected peers. It
  persists `stored()` (the document, the own basis and the run register's
  `Delivery`) after every change and `cached_inventory()` per Mac in kv,
  restores with `Replica::restore`, pins `layout_stamp()` at `Enter`, and
  routes with `topology()` and `disconnected()`.
- S8 should answer a received document whose layout comes back `Older` with
  this Mac's own document, so a sender that missed a newer layout catches
  up before the next `Hello`. A `Rejected(Misrepresents)` needs no answer:
  this Mac re-arranges from it and publishes above it (decision 9). A
  `Rejected(Invalid)` must not be answered with this Mac's document: the
  sender would answer with its own again, for ever.
- A Mac that leaves the desk graph while it stays a roster candidate keeps
  its tiles: re-arranges keep every Mac a layout places. Removing its tiles
  when the last entry for it goes is left to the entry-removal path in S8: a
  layout written without that Mac is adopted by every Mac that holds no
  entry for it, and a Mac that still holds one and sees it live refuses that
  layout and puts it back (decision 9), as it should.
- A member can still publish a misleading arrangement of other Macs'
  displays, or a high lamport: authors are unauthenticated (architecture §14
  item 21). A lamport just below `2^62` leaves no room for later writes;
  local writes then fail with `CeilingReached` instead of wrapping.
- The applied layer grows with each Mac's displays at its last Apply; a desk
  whose applied tiles would exceed 64 refuses the Apply until a Mac with
  stale applied tiles is applied again or leaves the desk.
- Shared registries left to the coordinator: `docs/MODULES.md` (the
  `muster-desk` row should list `arrange`, `doc`, `run` and ADR 0425), the
  `muster-desk` `Cargo.toml` description, and the `sim` dev-dependency above.

## Verification

### Source and narrow checks — 2026-12-09 (build Mac, serial under the build lock)

Each cargo run started with `cargo clean -p muster-desk` inside the same
lock, because other worktrees share the target directory.

- `cargo check -p muster-desk --tests`: clean (no `--features sim`; the base
  has no such feature).
- `cargo clippy -p muster-desk --tests -- -D warnings`: the first run failed
  with three lints in `arrange.rs` (`unnecessary_sort_by`, twice
  `neg_cmp_op_on_partial_ord`); fixed, keeping the "a NaN distance never
  wins" meaning of Flowbar's `guard distance < best`; the second run is clean.
- `cargo test -p muster-desk`: 57 passed. The first run had one failure, a
  test fixture of `doc::inventory_authority` that overlapped and so was
  refused as invalid instead of as misrepresenting; fixed. New tests:
  - arranger, ported one-to-one from Flowbar's `DeskArrangerTests.swift`:
    `external_joins_where_macos_puts_it`,
    `collision_moves_to_nearest_free_edge`, `new_mac_joins_against_edge`,
    `from_scratch`, `lost_display_closes_gap`,
    `grown_display_pushes_neighbour`, `hand_split_keeps_places`,
    `idempotent`, `seams_need_shared_stretch` (with the `Topology::moved`
    cross-check);
  - `doc::inventory_authority`, `doc::lww_converges`,
    `doc::lamport_ceiling_and_author_length_rejected`,
    `doc::owner_restart_with_lower_rev_replaces_cache`,
    `doc::auto_rearrange_keeps_applied_layer`,
    `doc::only_apply_replaces_applied`;
  - `run::epoch_change_kills_old_streams` (through `validate::StreamState`),
    `run::chord_writes_inactive`, `run::resume_mints_new_epoch`,
    `run::resume_writes_above_highest_seen_stamp`.
- `cargo fmt -p muster-desk`: changed only this slice's files.
- `scripts/check-adr.sh origin/main`, `python3 scripts/check-public-content.py`,
  `python3 scripts/check-i18n.py`, `python3 src/muster/scripts/check-layers.py`
  (28 crates follow the layer map): pass.

### Review fixes — 2026-12-09 (build Mac, serial under the build lock)

Two reviews found: every connected candidate was accountable (decision 2
now separates entries); a refused newer layout was never corrected, so a
chain desk could diverge (decision 9); Apply accepted a draft without a live
member (decision 6); a restored run value was reported as this Mac's
(decision 7, `Delivery`); the own basis did not survive a restart
(decision 3, `Stored`); no test covered the document bounds or a restore;
and the crate doc in `lib.rs`, which clean-room authors read, described the
open modules (now one line).

- `cargo check -p muster-desk --tests`, `cargo clippy -p muster-desk --tests
  -- -D warnings`: clean, first run.
- `cargo test -p muster-desk`: 63 passed, first run. New or rewritten tests:
  `doc::candidate_without_entry_is_not_required`,
  `doc::refused_layout_is_rewritten_on_a_chain` (three replicas, Mac-A and
  Mac-C changing displays at once, all converge),
  `doc::rewrite_starts_from_the_refused_layout` (four replicas),
  `doc::doc_bounds_drop_the_whole_frame` (64 tiles of 16 Macs pass; 65
  tiles, 17 Macs in the tiles and 17 in the applied layer each drop the
  frame, its stop included, and raise nothing),
  `doc::restore_round_trip`, `run::restore_keeps_who_delivered_the_value`,
  and `doc::only_apply_replaces_applied` (a draft without a synced member or
  without this Mac is refused; an unsynced entry makes Apply wait; a Mac
  with no displays keeps its applied tile and its display returns there).
- Mutation check: undoing each fix in turn (every candidate accountable; no
  re-arrange after a refusal; rewriting from the held layout; no Apply
  completeness check) makes the matching test above fail; restored after.
- `cargo fmt -p muster-desk`, `scripts/check-adr.sh origin/main`,
  `python3 scripts/check-public-content.py`, `python3 scripts/check-i18n.py`,
  `python3 src/muster/scripts/check-layers.py`: pass.

### Coordinator checks still to run

- After rebasing onto ADR 0423: add the `sim` self dev-dependency, then
  `cargo test -p muster-desk` (runs the `sim` tests through it) and
  `cargo check -p muster-desk` (library without `sim`).
- Block C: `scripts/check-adr.sh origin/main`,
  `python3 scripts/check-public-content.py`, `python3 scripts/check-i18n.py`,
  `cargo fmt --all --check`, `scripts/check-layers.py`,
  `cargo clippy --workspace --tests` and
  `cargo clippy -p musterd -p muster-platform`, with
  `RUSTFLAGS='-D warnings -C force-frame-pointers=yes'` on macOS.
- Block L in the Linux container and the macOS
  `cargo build --workspace && cargo test --workspace --no-fail-fast`.
- The ADR number scan of plan §0.2 before opening and before merging.

### Device acceptance

Nothing here runs on a device by itself. Arrangement against real macOS
display arrangements and hotplug (step A4: a display unplugged and plugged
back returns to its applied place on every Mac; a new main display is
followed) runs with the adapter wiring in S9 on Mac-A, Mac-B and Mac-C.
