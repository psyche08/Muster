# ADR 0426: Receiver-owned desk grants

- Date: 2026-12-09
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; source and narrow checks only, coordinator checks and device acceptance pending)
- Domain: desk
- Related: slice S6 of the desk and displays design (umbrella ADR 0421, in
  flight); [ADR 0277](0277-paired-desktop-host-offer.md) and
  [ADR 0287](0287-desktop-service-authorization.md) (pairing-bound remote
  desktop grants, the precedent),
  [ADR 0120](0120-locked-control-without-a-per-operation-signature.md)
  (`allow_locked_control`),
  [ADR 0404](0404-linux-controlled-only-with-tpm.md) (controlled-only
  devices), [ADR 0171](0171-mobile-display-blackout.md) and
  [ADR 0223](0223-locked-use-blackens-displays-with-a-gamma-table.md)
  (covers), [ADR 0412](0412-display-strings-in-english-and-chinese.md)
  (codes, not text, on the wire)

> **Note (2026-12-11).** [ADR 0455](0455-one-sharing-switch.md) merges the
> three rights into one per Mac, `DeskGrant { share, pairing }`, on for a
> new entry, and folds `send_clipboard` into this Mac's switch. Every arm,
> `Displays` included, now needs the entry's share and this Mac's switch.
> Receiver-owned grants, the pairing binding and invites that never grant
> stay as decided here.

## Context

Muster is taking over keyboard-and-mouse sharing and display control from
Flowbar (owner decisions D2–D5). Flowbar admitted a Mac to its desk with a
shared pairing code. Muster already authenticates every paired device over
PeerLink, so the question is only who may come in.

The owner decided (D5, D12):

- Macs are added to the desk one by one from the paired roster. Each target
  Mac holds its own grant for each Mac that may come in, revocable at any
  time, with keyboard and mouse, clipboard and displays as separate rights.
- A new entry starts with keyboard and mouse on, clipboard and displays off.
- A locked Mac accepts only pointer entry (cursor placement), never typing.

Three things in the existing authorization would get this wrong if desk were
"just another scope":

- A roster scope is signed by the network admin, so any admin could grant
  typing into every Mac. The grant must belong to the receiving Mac.
- `allow_locked_control` (Agent Halo, ADR 0120) lets members act on a locked
  Mac. It must never let keys into one.
- The Access page saves the whole `Policy` (`PolicySet`). A stale draft there
  must not drop or forge desk grants.

This slice (S6) adds the grants and their authorization only. The `desk.v1`
service that uses them, invite frames, the run register and the input
adapter arrive in later slices.

## Decision

### Grant shape (`muster-core::policy`)

- `Permission::Desk(DeskRight)` with `DeskRight::{Input, PointerPlacement,
  Clipboard, Displays}`. `PointerPlacement` is derived from the entry's
  `input`; it has no switch, no stored field and no wire field of its own.
- `LocalPolicy.desk: DeskPolicy` (`#[serde(default)]`, so a policy stored
  before this change reads as the default): `enabled`, `follow_desk_locks`,
  `allow_relay`, `send_clipboard`, `grants: BTreeMap<DeviceId, DeskGrant>`
  and `stopped_reason`. All switches start off: a Mac whose owner has not
  turned sharing on is a wall. (ADR 0450 replaces `enabled` with the
  owner's choice `sharing: Option<bool>`: a Mac shares by default until its
  owner turns sharing off. The other switches still start off.)
- `DeskGrant { input, clipboard, displays, pairing: DesktopPairing }`.
  `DeskGrant::new_entry` carries the D12 defaults (on, off, off).
- `TargetState` gains `covered`, `host: Option<DeviceId>` and `run_active`.
  All default to off/`None`, which refuses every desk right, so
  `authorize_port`, the vnet filter and muster-net are unchanged.

### Rules in `authorize`

1. `Permission::Desk(_).granted(..)` is `false` for every scope set and
   role. No `Scope` is added, so the roster encoding does not change, and
   `ServiceGrants` has no desk category.
2. After the existing active-member and controlled-only checks, `Desk` takes
   its own branch, before the scope check. It denies unless the subject is a
   `Desktop` member (never a phone), `target.host` is set, this Mac holds an
   entry for the subject, and the entry's pairing equals
   `DesktopPairing::current(state, host, subject)`. A member that was
   removed and added again, or a new network, voids the entry until the owner
   adds the Mac again. This Mac is never its own member.
3. The looked-up entry is passed to the desk arm of `LocalPolicy::allows`,
   which returns before the locked tail, so `allow_locked_control` plays no
   part:
   - `Input`, `Clipboard`: the right held, `enabled && run_active &&
     !locked && !covered`;
   - `PointerPlacement`: `input` held, `enabled && run_active && locked &&
     !covered`;
   - `Displays`: the right held and `!covered`. Locked handling is per display
     operation and the restore path is separate; both belong to later slices.

### musterd

- `desk::target(daemon, locked)` builds every `TargetState` in musterd:
  `covered` is the privacy cover, an open Locked Use window or the blackout;
  `host` is this Mac; `run_active` is `false` until the desk service brings
  the run register, so no input right can pass yet. Every `TargetState`
  literal in musterd (`handler.rs` browser-while-locked, agent receipt,
  `admit`, `AgentVisibility`; `web.rs`; Locked Use receipt and actor; Multica;
  remote desktop permissions) now uses it. `web::grant` takes a `TargetState`
  instead of a `locked` flag. `locked_use::Owner::active()` uses `try_lock`,
  so it can be called from code that already holds the Locked Use state and
  reads as covered while that state is being changed (fail-closed for desk;
  no other permission reads `covered`). `desk::covered_by` takes the three
  covers as parts, so each is tested on its own.
- `Policy.desk = 10` shows this Mac's desk policy without the pairing
  binding, **to the local principal only**. `Daemon::policy_view_for`
  leaves it out for every other member, a network admin included, in the
  `DeviceWatch` stream and the `PolicyGet` and `PolicySet` replies: the
  receiver's grants are read where they are written. **`set_policy` carries
  the stored `desk` over** whatever the client sends, exactly as it carries
  remote desktop grants over, and does not bump the desk lease generation.
- `Request.desk = 346` (`DeskRequest`) answered by `Response.desk = 346`
  (`DeskStatus`); `Event.desk = 346` streams `DeskStatus` while
  `DeskRequest.watch` is `true`, on every change and when an invite expires,
  and the call ends with `Ack` on cancel. Every operation is `LocalOnly`.
  `muster-proto/build.rs` boxes `Policy.desk`, so the desk policy does not
  size every `Req` through `PolicySet` (inline, it grew the oneof to 288 bytes
  and tripped clippy's `large_enum_variant` on `musterd`'s Locked Use queue).
  Operations in this slice:
  - `watch` (`false` answers once);
  - `add_member`: the peer must be another active desktop of this network;
    the entry is stored with the given rights and bound to the current
    pairing (an existing entry is replaced and re-bound); a colour slot is
    assigned; a pending invite from that Mac is answered. Sending the
    `Invite` frame is the desk service's (S8);
  - `set_rights`: an existing entry's rights; its pairing is kept;
  - `remove_member`: drops the entry and frees its colour slot;
  - `accept_invite`: needs a pending, unexpired invite from that Mac and
    grants **that Mac only**, with the rights the owner chose;
  - `decline_invite`: deletes the invite and grants nothing.
- Every desk write that changes an entry persists the whole `LocalPolicy`
  and bumps the desk lease generation (`desk::Desk`, like the remote
  desktop's `Permissions::changed`). Unchanged writes do neither: an
  `add_member` or `accept_invite` with the rights and pairing the entry
  already has is no policy write, so a repeated Add never revokes a visitor.
  `daemon.changed` fires when any desk record changed (an entry, a colour
  slot or an invite).
- **One desk write at a time.** `desk::Desk` holds a write lock; `apply`
  takes it for the whole operation (checks, policy write and kv records),
  and every kv writer in `store.rs` needs its `Edit` token, so S8's invite
  receiver takes it too. Reads (`status`, the watch) take nothing and never
  write. Without it, two requests' read-modify-writes of one kv record
  could lose a colour slot or bring an answered invite back.
- `musterd/src/desk/store.rs` keeps the kv records that are not grants:
  `desk.invites` (one per Mac, a newer one replaces it, hidden 24 hours
  after it arrived and dropped by the next write) and `desk.color_slots`
  (the lowest free slot, assigned when a Mac is added and freed only when it
  is removed, so colours never shift when another Mac joins). Receiving
  invites is the desk service's (S8); the store already keeps them.
- `DeskStatus` carries values and codes only (no display text). Field
  numbers 2–4 and 6–8 of `DeskStatus` and 2 and 8 onwards of `DeskRequest`
  are left for later desk slices.
- The Swift (`muster.pb.swift`) and HarmonyOS (`ets/proto/muster.{js,d.ts}`)
  bindings are regenerated with the pinned generators.
- `docs/SECURITY.md` §5 states the desk branch of `authorize`.

### Proto numbers

Checked on 2026-12-09 against `origin/main` (`6f4a3db5`) and every local
and `origin` branch (41 refs): `Request`/`Response`/`Event` 346 and
`Policy` 10 were unused on all of them. New messages: `DeskPolicy`,
`DeskGrant`, `DeskInvite`, `DeskRequest`, `DeskStatus`.

## Alternatives

- **A `desk.*` roster scope.** Rejected: the admin, not the receiving Mac,
  would decide who types into it, and D5 asks for per-Mac, receiver-owned
  grants.
- **A `ServiceGrants.desk` category.** Rejected: it has an `all_devices`
  blanket rule and is edited through the whole-policy `PolicySet`, so a
  stale Access draft could drop grants. Desk has no blanket rule.
- **Desk through the generic `allows` tail.** Rejected: the tail lets
  `allow_locked_control` admit anything on a locked Mac.
- **A stored `pointer_placement` switch.** Rejected: pointer placement is
  what `input` means on a locked Mac (D5); a separate switch could grant it
  without keyboard and mouse, or the reverse.
- **Re-binding the pairing on `set_rights`.** Rejected: a voided entry
  should come back only through a deliberate add, not through a switch the
  owner may toggle without noticing the Mac was paired again.
- **Locking Locked Use's state to read `active()`.** Rejected: some callers
  of `authorize` run while that state is held; `try_lock` cannot deadlock.
- **Pruning expired invites as they are read.** Rejected: the watch reads on
  every change, and a read that writes can overwrite a concurrent answer.
  Reads filter by time instead.
- **Showing `Policy.desk` to network admins.** Rejected: every
  `DeskRequest`, its status included, is local-only, and nothing remote
  needs the grants. A member's admin cannot write them either way.

## Consequences

- No scope, role, service rule or invite grants a desk right; only this
  Mac's owner does, one Mac at a time, and a pairing change voids the entry.
- A locked Mac can only receive pointer placement, whatever
  `allow_locked_control` says; a covered Mac receives nothing.
- The Access page can never drop or forge desk grants. It shows them read
  only (S18), for this Mac only: another Mac's policy reaches the app
  without them.
- Until the desk service lands, `run_active` is `false`, so `Input`,
  `Clipboard` and `PointerPlacement` are refused everywhere; `Displays`
  passes only for a held right on an uncovered Mac, and no request asks for
  it yet.
- `enabled`, `follow_desk_locks`, `allow_relay`, `send_clipboard` and
  `stopped_reason` are stored and shown but have no writer yet (S8–S11).
- No display text is added. The new musterd error strings follow musterd's
  existing English convention, which ADR 0412 lists as not yet adopted.
- The UC 12 and UC 23 replacements are new tests, not ports of Flowbar code,
  so they carry no MIT notice.

## Verification

### Run by the slice author (2026-12-09, macOS build Mac)

- `cargo check -p muster-core -p muster-proto -p musterd --tests`: pass, no
  warnings. `cargo check -p muster-app-core -p muster-cli -p muster-ffi
  -p muster-vnet --tests` (consumers of the new proto and policy fields):
  pass.
- `cargo clippy -p muster-core -p muster-proto -p musterd --tests`: no
  warnings in the changed code. Warnings remain in untouched code
  (`muster-agent` `projection.rs:240`, musterd `build_info.rs`,
  `locked_use/mod.rs` `enum Command`, `desktop_session/host.rs`,
  `service_access.rs` tests, `desktop_tasks.rs`, `tests/access.rs`); with
  `-- -D warnings` the run stops at the `muster-agent` one.
- `cargo test -p muster-core --lib desk` and `... pointer_placement`
  (10 tests): pass —
  `policy::desk_not_granted_by_any_scope`,
  `policy::desk_grant_void_on_pairing_change` (both replace Flowbar
  UniversalControlTests 12),
  `policy::desk_without_grant_refused` (replaces UC 23, policy half),
  `policy::desk_members_are_desktops_only`,
  `policy::desk_exempt_from_allow_locked_control`,
  `policy::desk_rights_independent`,
  `policy::pointer_placement_only_when_locked_and_input_granted`,
  `policy::desk_denied_without_host`, `policy::desk_arms_need_run_active`,
  `policy::desk_defaults_and_storage`.
- `cargo test -p musterd --lib desk::` (8 tests): pass —
  `desk::tests::set_policy_preserves_desk`,
  `desk::tests::desk_requests_write_grants_and_bump_generation`,
  `desk::tests::accept_invite_grants_the_inviting_mac_only`,
  `desk::tests::desk_watch_streams_changes_and_ends_with_ack`,
  `desk::tests::desk_requests_refused_from_a_member`,
  `desk::tests::target_names_this_mac_and_follows_the_cover`,
  `desk::store::tests::colour_slots_are_stable_and_reused_only_after_removal`,
  `desk::store::tests::invites_keep_one_per_peer_and_expire_after_a_day`.
- `cargo fmt -p muster-core -p muster-proto -p musterd`; the two
  pre-existing formatting differences it touched outside this change were
  left as they are on `origin/main`.
- `scripts/gen-protos.sh` with protoc-gen-swift 1.38.1: only the desk
  additions changed in `muster.pb.swift`. `swift build --target MusterCore`:
  pass.
- `scripts/check-adr.sh origin/main`: pass. `scripts/check-public-content.py`:
  0 findings. `scripts/check-i18n.py`: pass (musterd text is reported as
  pending, not checked). `src/muster/scripts/check-layers.py`: pass, no new
  layer edge.
- Every cargo run above followed `cargo clean -p` of the changed crates and
  their workspace dependents, because other worktrees share the target
  directory.

### Run after the review fixes (2026-12-09, macOS build Mac)

- `cargo check -p muster-core -p muster-proto -p musterd --tests`: pass, no
  warnings. `cargo clippy -p muster-core -p muster-proto -p musterd
  --tests`: no warnings in the changed code; the same warnings in untouched
  code as above.
- `cargo test -p musterd --lib -- desk::
  locked_use::tests::active_from_challenge_to_end_and_while_being_changed`
  (13 tests, five runs): pass. Added or extended:
  `desk::tests::concurrent_desk_writes_keep_every_record` (it fails in its
  first round when `apply` is given an unshared lock: an answered invite
  comes back), `desk::tests::desk_watch_pushes_when_an_invite_expires`,
  `desk::tests::desk_policy_shown_to_the_local_owner_only`,
  `desk::tests::any_cover_keeps_the_desk_out`,
  `locked_use::tests::active_from_challenge_to_end_and_while_being_changed`;
  `desk_requests_write_grants_and_bump_generation` and
  `accept_invite_grants_the_inviting_mac_only` now assert that an identical
  add or accept leaves the lease generation alone; the store tests cover
  the read-only expiry and the `Edit` token.
- `src/native/harmonyos/muster/scripts/gen-protos.sh` with protobufjs-cli
  1.3.3 and protobufjs 7: only desk additions and the `Request`, `Response`
  and `Event` oneof lists changed. The HarmonyOS app was not built.
- `scripts/gen-protos.sh` (protoc-gen-swift 1.38.1) after the `Policy.desk`
  comment change: only that comment changed. `swift build --target
  MusterCore`: pass.
- `cargo fmt -p muster-core -p muster-proto -p musterd --check`: only the two
  pre-existing differences. `scripts/check-public-content.py`,
  `scripts/check-i18n.py`, `src/muster/scripts/check-layers.py` and
  `scripts/check-adr.sh origin/main`: pass.

### Coordinator checks still to run

Plan block C (including `cargo clippy --workspace --tests` with
`RUSTFLAGS='-D warnings'`), R (`cargo test -p muster-core -p muster-proto
-p musterd`, then the workspace build and tests), G (filter
`MusterCoreTests`), X+ios and L+swift. The existing tests whose
`TargetState` literals changed (`policy` locked tests, `web.rs` window
grants, Locked Use, Multica, remote desktop permissions) were compiled but
not run here, nor were the existing `DeviceWatch` and `PolicyGet` tests in
`musterd/tests` and `muster-app-core`. The HarmonyOS build (`hvigor`) with
the regenerated bindings is not run by any slice author.

### Devices

None in this slice: nothing reads a desk right yet. Persistence of desk grants
across a real upgrade of an installed daemon is unverified. Device step A2
runs with keyboard-and-mouse sharing (S9).
