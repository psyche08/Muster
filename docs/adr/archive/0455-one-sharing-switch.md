# ADR 0455: One sharing switch for keyboard and mouse, the clipboard and displays

- Date: 2026-12-11
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; built and tested on macOS; other platforms and device
  acceptance pending)
- Domain: desk
- Related:
  - [ADR 0421](0421-desk-displays-and-menu-bar-design.md): owner decisions
    D5 and D12, superseded here for rights.
  - [ADR 0426](0426-receiver-owned-desk-grants.md): receiver-owned grants,
    kept.
  - [ADR 0428](0428-desk-v1-service-over-peerlink.md): the CLI.
  - [ADR 0431](0431-desk-clipboard-sharing.md): `send_clipboard`, removed
    here.
  - [ADR 0450](0450-share-keyboard-and-mouse-by-default.md): sharing on by
    default and the Flowbar hold, kept.
  - ADR 0433 (S13): display control between Macs, not built.
  - ADR 0436 (S16): the app's rows, intents and text for this change.
  - [desk-and-displays](../../architecture/desk-and-displays.md) §1, §4.4,
    §5.1, §6, §7.7 and §13 A2; [menu-bar-ui](../../architecture/menu-bar-ui.md)
    §2.3, §3.3, §4.3, §4.4, §4.10, §4.12, §6.6 and §9.4.

## Context

The desk had five switches where the owner wants two:

- **This Mac.** "Share keyboard and mouse on this Mac"
  (`DeskPolicy.sharing`), on by default since ADR 0450, and beside it
  "Send this Mac's clipboard" (`DeskPolicy.send_clipboard`, ADR 0431),
  off by default.
- **Each added Mac.** Three rights, keyboard and mouse, clipboard and
  displays (`DeskGrant {input, clipboard, displays}`), with defaults on,
  off, off (D12).

On 2026-12-11 the owner decided to merge the switches at both levels:

- U-a. This Mac has one switch, "Share with other Macs", which governs
  keyboard and mouse, the clipboard and displays. Each added Mac has one
  right, "Share with {mac}". Add and Allow have no checkboxes and share
  everything.
- U-c. Turning one Mac's share off stops both directions: that Mac cannot
  come here, this Mac does not move onto it, and no clip goes either way.
  One-way desks are no longer possible.
- U-e. When musterd migrates a stored policy in which the clipboard was
  not being sent (`send_clipboard` off, or any entry whose clipboard right
  was off) and at least one entry now shares, the app shows a notice once.

The owner accepted that the clipboard is now shared by default along with
sharing. Items a password manager marks as concealed are never shared.

Facts that shaped the change:

- `DeskGrant` on main at 3bd135c3 and on 1.7.0-beta1 requires every key
  (`input`, `clipboard`, `displays`, `pairing`), and musterd refuses to
  start on a policy it cannot read. A rollback must still find all four.
- Every save before this change wrote `send_clipboard`, so a stored
  `false` does not say whether the owner chose it.
- An older peer walls a Mac whose `Status.rights_for_you.input` is false,
  and its receiver refuses a clip unless its own clipboard right for the
  sender is on; on 1.7.0-beta1 that right starts off.
- Nothing asks for `DeskRight::Displays` yet: display control between Macs
  is S13 (ADR 0433).

## Decision

### 1. One right per Mac (`muster-core`)

- `DeskGrant` is `{ share, pairing }`. It is stored through a private
  `StoredDeskGrant { input, clipboard, displays, pairing }`
  (`#[serde(from, into)]`): read, `share = input` (`clipboard` and
  `displays` default and are ignored); written, all three equal `share`,
  so the builds before this one still parse it.
- `DeskGrant::new_entry` shares. `DeskPolicy::shared_with(peer)` and
  `shares_with_any()` replace `holds()`.
- `DeskPolicy.send_clipboard` is gone. A stored key is read and dropped,
  and never written again, so a rollback reads the older build's own
  default, off.
- `DeskRight` keeps its four arms; they differ in their lock, run and cover
  conditions. Every arm first needs `grant.share && shares(held) &&
  !covered`; then `Input` and `Clipboard` need `run_active && !locked`,
  `PointerPlacement` needs `run_active && locked`, and `Displays` needs
  nothing more (display control rides the monitors RPC, not the desk run).

### 2. Reading what earlier builds stored

| Stored | Reads as |
|---|---|
| entry with `input: true` (any `clipboard`, `displays`) | shared |
| entry with `input: false` (any `clipboard`, `displays`) | not shared |
| `send_clipboard` (any value) | dropped |
| `sharing`, or `enabled` from before ADR 0450 | as ADR 0450 says |

`share := input` never widens keyboard and mouse. An entry with input off
and clipboard on (only `--no-input --clipboard` made one) loses the
clipboard, and this Mac stops moving onto that Mac.

**The notice (U-e).** `DeskPolicy.clipboard_notice` (stored only while
true, `serde(default)`) is set when a policy in the older form is read
(`send_clipboard` stored, or an entry whose three rights differ) and some
entry that now shares had input on without already sending and receiving
the clipboard (`send_clipboard` and its clipboard right both on). A fresh
install never sets it. `DeskPolicy.clipboard_notice` shows it to the local
app, and `DeskRequest.dismiss_clipboard_notice` clears it. The row is ADR
0436's.

This is a deliberate refinement of U-e, not its literal condition: the
notice shows only where the clipboard newly crosses. U-e as worded also
asks for it when an entry that does not share had its clipboard right off
while another entry already had the clipboard both ways (for example
`send_clipboard` on, Mac-B on with the clipboard on, Mac-C off): nothing
that crosses changes there, so no notice is shown. An older policy that
shares with no Mac sets nothing either. The coordinator is to confirm
this refinement against U-e (see Alternatives).

**Once at start.** `desk::note_stored_policy` replaces
`note_stored_switch`. When the stored JSON is in the older form, it logs
one line for ADR 0455 (beside ADR 0450's lines) and stores the policy once
in the new form, so the next start reads it as written.

### 3. One Mac's share off

An entry with `share` off refuses that Mac every right. Its visit here is
revoked by the lease recheck within 250 ms (`GRANT_REVOKED`). In the same
tick budget, a crossing of this Mac's onto that Mac comes home: the engine
sends `ReleaseAll` and `Leave` with `GRANT_REVOKED` and recalls the
captured source engine, as it does when the desk stops or a link is lost.
This Mac's capture counts only shared entries (`desk::policy::shared`), so
that Mac is a wall from then on. Removing the entry does the same. No clip
goes either way: this Mac's sender gate needs `authorize(peer, Clipboard)`,
its receiver fence refuses the same, and the peer's own sender gate sees no
clipboard right in this Mac's `Status`. The entry, its colour slot, its
placement and its lane binding stay, so turning it on again needs no new
invite.

### 4. The clipboard gate

- **Sender.** `SendGate` loses `send_clipboard` and also needs the peer's
  last `Status.rights_for_you.clipboard`, so no clip goes to a Mac that
  has not shared back, or to an older Mac whose fence would refuse it. On
  a relayed PeerLink path (a lane is never relayed) it also needs the
  peer's `rights_for_you.relay`.
- **Receiver.** The fence also refuses, with `RELAY_PATH`, a clip that came
  over a relayed PeerLink path while this Mac's `allow_relay` is off, at
  the header, at every chunk and at each tick.
- **Helper.** It runs while this Mac shares, runs, has no stop and shares
  with some Mac; it reads the pasteboard only while some route is allowed.
- **Concealed items.** Items a password manager marks as concealed are
  never shared, whatever any switch says (ADR 0431). Pasteboards marked
  transient, auto-generated or remote are not shared either.

### 5. The local API (`muster.proto`)

- `DeskGrant` field 2, `input`, is renamed `share`, with
  `reserved 3, 4; reserved "clipboard", "displays";`. The binary wire is
  unchanged: an older CLI's `add` sends `true`, its `--no-input` sends
  `false` and is stored as sent, never widened.
- `DeskPolicy` gets `reserved 4; reserved "send_clipboard";` and
  `clipboard_notice = 9`; `enabled = 1` is "Share with other Macs".
- `DeskOptions` gets `reserved 3; reserved "send_clipboard";`.
- `DeskRequest` gets `dismiss_clipboard_notice = 17`. Its comment now says
  fields 12-13 are free for later desk slices.
- `DeskRights` (`rights_for_you`) keeps all four fields.
- The Swift and HarmonyOS copies are regenerated; no Swift or ArkTS code
  reads these fields. `app.proto` is unchanged (ADR 0436 owns it).

### 6. Between Macs (`desk.proto`)

No frame, field, feature bit or `Hello.version` changes. A Mac with this
change reports `input` and `clipboard` as `authorize(Input)` and
`authorize(Clipboard)`, which now have the same conditions, so it sends an
older peer `input == clipboard == share` for any Mac it can admit;
`displays` stays false until S13, and `relay` is `allow_relay`.

With an older Mac (1.7.0-beta1 up to main at 3bd135c3):

- Keyboard and mouse cross both ways as before.
- The clipboard goes from this Mac only once the older Mac's owner turns on
  its clipboard right for this Mac, and comes to this Mac only once that
  owner also turns on `send_clipboard`.
- **Blind spot.** This Mac cannot see the older Mac's `send_clipboard`: its
  `Status` carries only the clipboard right. A peer that reports the right
  but keeps `send_clipboard` off receives this Mac's copies and sends none.
- **Telling them apart.** An available peer that lets this Mac's keyboard
  and mouse in but not its clipboard may run an older Muster. The CLI says
  so as a possibility, never as a promise; a newer Mac in an unexpected
  state could report the same.

### 7. Displays before ADR 0433

The stored right covers displays and the `Displays` arm needs it and this
Mac's switch, but nothing asks for it yet, so nothing changes at runtime.
No text names displays until S13 makes them reachable. S13 keeps `restore`
off this switch (desk-and-displays §7.7).

### 8. CLI (`muster desk`)

- `add <mac>` and `allow <mac>` take no right flags and send
  `share: true`.
- `sharing on|off [--with <mac>]`: without `--with` it sets this Mac's
  switch; with it, `set_rights {device_id, share}` for that Mac.
- `rights`, `options --send-clipboard` and the `--no-input`,
  `--clipboard` and `--displays` flags of `add` and `allow` are removed,
  not kept as aliases; they shipped only in the 1.7.0-beta1 prerelease.
  Hidden stubs that only fail remain, so a script written for it gets
  "removed in ADR 0455: each added Mac has one share right, and the
  clipboard follows sharing; use `muster desk sharing on|off [--with
  <mac>]`" before musterd is reached, instead of clap's generic error.
- `status` prints `<mac>: shared` or `<mac>: not shared`, drops
  `send clipboard`, shows "waiting for <mac> to allow this Mac" only for a
  shared entry, and for an available peer that grants keyboard and mouse
  but not the clipboard prints "<mac> lets in keyboard and mouse but not
  the clipboard: it may run an older Muster".
- `daemon_errors.keyboard_mouse_sharing_off_mac` is renamed
  `sharing_off_mac`: "sharing with other Macs is off on this Mac" /
  "这台 Mac 已关闭与其他 Mac 的共享".

## Alternatives

- **Keep three fields and write them together.** The code would still
  model rights nobody can set apart, and a hand-edited or older entry could
  disagree with itself.
- **Read `share := input && clipboard`.** Almost every entry had clipboard
  off (D12), so every desk would stop after the upgrade.
- **Write `send_clipboard` equal to sharing.** After a rollback the older
  build would stream every copy under rules the owner never saw.
- **Add `share = 5` beside `input`.** Two fields would have to agree, and
  an older CLI would send only one.
- **One-way desks (a per-Mac off refuses only that Mac coming in).** The
  switch reads "Share with {mac}", which would be false while this Mac
  still moves onto that Mac (owner decision U-c).
- **Keep the removed CLI flags as hidden aliases.** They would suggest
  separate rights that no longer exist. Hidden stubs that only fail, with
  the replacement named, are kept instead.
- **The notice exactly as U-e words it.** It would also show where nothing
  that crosses changes (an unshared entry with its clipboard off beside a
  shared one that already had the clipboard both ways). The refinement in
  §2 shows it only where the clipboard newly crosses; it needs the
  coordinator's confirmation against U-e.

## Consequences

- One switch per Mac and one per added Mac. Adding or allowing a Mac
  shares; turning sharing off stops everything; turning one Mac off stops
  both directions with that Mac.
- Upgraded Macs with entries share the clipboard with every Mac that shares
  back, with no command run. Items a password manager marks as concealed
  are never shared; one that does not mark its items would now share them.
- The pasteboard helper runs on every Mac with sharing on and a shared
  entry. Whether macOS 26 shows a pasteboard prompt for a helper that only
  polls the change count is still unverified (ADR 0431, desk-and-displays
  §14 item 5).
- Rollback to main at 3bd135c3 or to 1.7.0-beta1: musterd starts and keeps
  every entry, each right equal to the share; clipboard sending is off until
  `muster desk options --send-clipboard on` there, and on 1.7.0-beta1
  sharing also reads off, as after ADR 0450.
- `muster desk status --json` shows `share` per grant and
  `clipboard_notice`, and no longer `send_clipboard`, `input`,
  `clipboard` or `displays` per grant.
- Notes were added to ADRs 0421 (D5, D12 and the 0346 row), 0426, 0428
  (the CLI), 0431 and 0450. desk-and-displays §1, §4.4, §5.1, §6 (the
  `restore` path of §7.7 included, which does not go through the switch)
  and §13 A2, and menu-bar-ui's "sharing is on" condition (§2.3, §3.3,
  §4.10, §4.12, §9.4), §4.3, §4.4 and §6.6 follow it. The S16 sketch in
  menu-bar-ui §9.3 and desk-plan S16–S18 are ADR 0436's to amend.
- Platform scope (owner, 2026-12-11): the switch, the share right and the
  clipboard gate are macOS only, as all of Universal Control is for now.
  Windows and Linux desk support is future work and is not built yet.
  iOS, Android and HarmonyOS have no Universal Control; the `muster.proto`
  change only has to keep them compiling.

## Verification

Built and run on macOS (Apple silicon), in five commits that each
compile:

1. 83765aa8, `muster-core`: one share right, the stored form and the
   notice flag, with the musterd and `muster-desk` call sites (the
   pasteboard helper and the sender gate without `send_clipboard`).
2. 7655b8fa, `muster.proto` (`share`, the reserved fields,
   `clipboard_notice`, `dismiss_clipboard_notice`), the notice op in
   musterd, the CLI and the regenerated Swift and HarmonyOS copies.
3. 843983f5, musterd and `muster-desk`: the symmetric per-Mac off, the
   relay rule for the clipboard and the migration at start.
4. 4d938bc8: the `daemon_errors` rename and these documents.
5. The review findings: a crossing onto a Mac no longer shared comes home
   within the tick budget, the removed CLI forms fail naming their
   replacement, the `DeskRights` comment, the tests below, and the
   documents.

The messages of commits 1, 2 and 4 do not list their checks, and that of
commit 3 lists only its tests; the checks below were run on the branch as
a whole after commit 5, which lists its own.

**Tests added or changed:**

- `muster-core`: `desk_one_share_right`, `desk_arms_follow_the_switch`,
  `pointer_placement_only_when_locked_and_shared`,
  `desk_defaults_and_storage`, `desk_grant_reads_every_stored_form` (all
  eight stored combinations, with `send_clipboard` either way),
  `desk_clipboard_notice_on_merge` and
  `desk_policy_parses_in_older_builds` (what this build stores parses
  under the grant and policy shapes of main at 3bd135c3 and 1.7.0-beta1).
- `muster-desk`: `header_epoch_and_run_active_fence` covers the relay
  fence (`RELAY_PATH`, and a relayed path passing once allowed) and the
  sender's share-back and relay checks.
- musterd `desk::tests`: `stored_rights_merged_once`,
  `stored_rights_without_a_new_clipboard_set_no_notice`,
  `beta1_policy_read_once` (a policy exactly as 1.7.0-beta1 wrote it),
  `split_entry_alone_read_once` (an entry whose rights differ, with no
  `send_clipboard` stored), `clipboard_notice_shown_until_dismissed`,
  `older_cli_rights_read_as_the_share` (an older CLI's binary `DeskGrant`
  and `DeskOptions`, decoded and applied: `send_clipboard` alone writes
  nothing and keeps the generation) and the notice op refused from a
  member.
- musterd `desk_service`:
  - `share_off_for_one_mac_stops_both_ways` (Mac-A, Mac-B and Mac-C):
    Mac-A's `Status` gives the clipboard with keyboard and mouse, locked
    and unlocked; "Share with Mac-B" off on Mac-A while Mac-B is on Mac-A
    and a clip is in flight each way ends the visit with `GRANT_REVOKED`
    within 250 ms and drops both clips; each Mac walls the other; with
    Mac-A's helper running for Mac-C, Mac-A's copies reach Mac-C and open
    no stream to Mac-B, Mac-B's reach Mac-C and not Mac-A, and a clip
    Mac-B sends anyway is refused at its header; Mac-C still crosses both
    ways; on again, both ways resume with no new invite; off again while
    Mac-A is on Mac-B, Mac-A comes home within 250 ms;
  - `older_peer_without_clipboard_gets_no_clip_stream`: a peer that
    declares CLIP and grants input without the clipboard is a destination,
    `DeskStatus` shows those rights, and a copy opens no clip stream to it;
  - `add_member_keeps_share_as_sent`: `AddMember` with the share off is
    stored as sent, with its colour, and still sends the invite;
  - `clipboard_waits_until_the_peer_shares_back`: between Add and Allow
    no copy is read and no clip stream is opened;
  - `clipboard_refused_over_relay_unless_allowed`: the sender's half and
    the receiver's half of the relay rule;
  - `streams_follow_their_links_carrier` now also checks that a lane is
    never relayed: with relaying refused on both Macs and their PeerLink
    paths read as relayed, copies cross the lane both ways unrefused;
  - `older_policy_read_once_with_a_notice`: a restart rewrites an older
    policy, shows the notice, and after the dismiss a second restart does
    not bring it back.
- `muster-cli`: `desk_share_is_one_right` (the removed flags, `rights`
  and `options --send-clipboard` fail with the message naming `sharing
  --with`, and none shows in the help) and
  `entry_not_shared_and_older_peer`.

Each new or extended `desk_service` check was seen to fail with the code
it guards changed: the clipboard gate or fence reading entry presence
instead of the share, either lane term of the relay rule dropped, and the
outbound recall removed.

**Run:**

- `cargo check --workspace --all-targets`;
- `cargo clippy --no-deps --all-targets` on `muster-core`,
  `muster-proto`, `muster-desk`, musterd, `muster-cli` and `muster-i18n`:
  only the known warnings outside this change;
- `cargo test` for `muster-core`, `muster-proto`, `muster-desk`,
  `muster-cli`, `muster-i18n`, musterd (the library and every integration
  test), and `musterd --test desk_service` a second time (101 tests each
  run);
- `rustfmt --check` on the changed Rust files;
- the Swift and HarmonyOS `gen-protos.sh`, run again with no diff;
- `swift build --target MusterCore`;
- `scripts/check-i18n.py`, `scripts/check-adr.sh`,
  `scripts/check-public-content.py` and
  `src/muster/scripts/check-layers.py`.

`muster-app-core` does not read `DeskGrant` or `send_clipboard`, so it is
unchanged.

**Pending (coordinator):**

- confirming the notice's refinement of U-e (§2);
- compile checks only (shared protos), not feature acceptance: the
  Android Gradle proto build and the Windows build, which compile
  `muster.proto` from source, and the Linux, iOS and HarmonyOS builds;
- signed builds;
- device acceptance on Mac-A, Mac-B and Mac-C:
  1. Upgrade a desk whose entries were on, off, off: the notice shows
     once, copies cross both ways with no command, and a copy a password
     manager marks as concealed does not.
  2. Turn sharing off on Mac-A: nothing crosses either way; on again,
     crossing resumes.
  3. `muster desk sharing off --with Mac-B` on Mac-A, once with Mac-B's
     pointer on Mac-A and once with Mac-A's on Mac-B: each comes home
     within 250 ms, each Mac walls the other from then on, no clip
     crosses between them, and Mac-C is unaffected.
  4. Pair Mac-C on 1.7.0-beta1 with Mac-A: keyboard and mouse cross both
     ways, Mac-A opens no clip stream to Mac-C, and Mac-C's copies arrive
     once its owner turns on both its clipboard right and
     `send_clipboard`.
  5. Roll Mac-A back to main at 3bd135c3: musterd starts and keeps every
     entry.
  6. On macOS 26, check for a pasteboard prompt before and after a peer
     shares back.
  7. `muster desk rights Mac-B --input off` and `muster desk options
     --send-clipboard on` print the removal message and change nothing.

Future work, not built yet: Windows and Linux desk support. No acceptance
is planned on iOS, Android or HarmonyOS, where Universal Control does not
apply.
