# ADR 0450: Share keyboard and mouse by default

- Date: 2026-12-10
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; built and tested on macOS; other platforms and device
  acceptance pending)
- Domain: desk
- Related: [ADR 0421](0421-desk-displays-and-menu-bar-design.md) (owner
  decision D12, overridden here for this switch only);
  [ADR 0426](0426-receiver-owned-desk-grants.md) (`DeskPolicy` and its
  authorization); [ADR 0429](0429-macos-keyboard-and-mouse-sharing.md) (the
  Flowbar guard and the interruption limit);
  [desk-and-displays](../../architecture/desk-and-displays.md) §5.9, §13 (A1);
  [menu-bar-ui](../../architecture/menu-bar-ui.md) §2.3, §3.3, §4.2, §4.10,
  §4.12

## Context

"Share keyboard and mouse on this Mac" (`DeskPolicy.enabled`) started off
on every Mac (ADR 0426, owner decision D12). A fresh pair could not cross
until each owner ran `muster desk sharing on`, and the panel switch that
would make this easy is not built yet (S16). The owner decided that sharing
is on by default. Sharing on admits nobody: each Mac still has to add the
other, and the receiving Mac's entry carries the rights.

Three facts shaped how the default is stored and read:

- The switch was a plain `bool` with `#[serde(default)]`, and every policy
  save wrote it. Development builds of 2026-12-09 and 2026-12-10 therefore
  stored `"enabled": false` whether or not anyone chose off. Releases
  v1.6.0 and v1.6.1 stored no desk key at all.
- An off on such a build is still likely to be the owner's when that Mac
  already holds entries. Reading it as on would let those Macs in with no
  command run (critic U1-2).
- The Flowbar guard (ADR 0429) listed every process every 2 s while
  sharing was on. With sharing on by default that would run on every Mac,
  although nearly none has Flowbar installed (critic U1-3). Its stop is
  sticky, so a `FlowbarInput` seen once on an upgraded Mac would turn the
  default off until someone turned sharing on by hand (critic U1-1).

## Decision

### The stored choice

- `muster-core` `DeskPolicy.enabled: bool` becomes
  `sharing: Option<bool>`, stored as `"sharing"` and absent while `None`.
  `None` means the owner never chose, and reads on. `stopped_reason` is
  unchanged.
- Methods replace direct use of the field:
  - `enabled()`: `stopped_reason` is empty and `sharing` is not
    `Some(false)`;
  - `shares(held)`: `enabled()`, except that `held` turns a default the
    owner never chose off (below);
  - `choose(on)`: records the owner's choice and clears `stopped_reason`;
    it reports whether anything changed;
  - `stop(reason)`: a sticky stop, only while `enabled()`; it never touches
    `sharing`.
- `TargetState` gains `held`. `allows` uses `shares(target.held)`, so
  authorization refuses keyboard, pointer placement and clipboard while
  Flowbar holds a default, as it does while sharing is off. Displays need
  no switch, as before. (Superseded by [ADR 0455](0455-one-sharing-switch.md):
  displays need the switch too.)
- Owner decision D12 is overridden for this switch only. Relay stays off,
  and a new entry still starts with input on, clipboard off and displays
  off. (Superseded by ADR 0455: a new entry shares, and the clipboard
  follows the switch.)

### Reading what earlier builds stored

`DeskPolicy` deserializes through a private `StoredDeskPolicy`
(`#[serde(from)]`), which still accepts the old `"enabled"` key:

| Stored desk policy | Reads |
|---|---|
| no desk key (v1.6.0, v1.6.1) | never chosen: on |
| `"sharing"` present | as stored; an `"enabled"` beside it is ignored |
| `"enabled": true` | never chosen: on |
| `"enabled": false` with no entry | never chosen: on |
| `"enabled": false` with at least one entry | the owner's off |
| `"enabled"` with a `stopped_reason` | the owner's on, stopped: off until the owner turns it on |

A stop was written only while sharing was on, so a stored stop reads as the
stop of an owner's on. This keeps it sticky, and keeps `"flowbar"` with no
choice on the wire meaning only a hold.

At daemon start, `desk::note_stored_switch` looks at the raw stored policy.
If its desk object has `"enabled"` and no `"sharing"`, it logs once what
that reading gave (stays stopped, stays off with Macs added, or on by
default now) and stores the policy again in the new form. The next start
reads the owner's choice as stored. The old key is never written again.

### Requests

- `DeskRequest.set_enabled(on)` is `choose(on)`. An off on a Mac sharing by
  default is now written; either choice clears a stop that came by itself.
  `set_enabled(true)` and `resume` are still refused with `CONFLICT` while
  Flowbar's Universal Control is connected (ADR 0429).
- An explicit off survives restarts, upgrades and reinstalls: it is
  `"sharing": false` in the store's `policy` record. The install script
  never removes the store. The Access page's whole-policy save, multica and
  the permissions migration all carry the desk policy over.

### Stops that come by themselves

- **The interruption limit** (R87, §5.9) uses `stop("interrupted")`. It is
  sticky whether the owner chose on or never chose, and it keeps the choice
  as it was. The owner's next on is then a choice.
- **Flowbar, after the owner chose on:** the guard and the arm's own check
  write `stop("flowbar")`, sticky until the owner turns sharing on, as in
  ADR 0429.
- **Flowbar, while the owner never chose:** sharing is held off. The hold is
  runtime state, `Desk.held` in musterd; nothing is written. It starts
  when the guard or an arm finds the helper, and ends when the guard no
  longer finds it, when the owner chooses, or when the desk service stops.
  Every musterd reader asks `desk::shares` or `desk::target`, or
  `DeskPolicy::shares(daemon.desk.held())` under its own lock. Those
  readers are the engine's tick, Resume, its status, the pasteboard helper
  and clipboard routes, and the admission conditions. Turning sharing on
  stays refused during the hold.

### The guard's cost

- The guard lists processes only while sharing is `enabled()` and Flowbar
  is installed. When the desk service starts with sharing on, it looks up
  whether Flowbar is installed; only if it is does it list them at once,
  and then every 2 s. Where Flowbar is not installed, a round lists
  nothing unless it watches a hold (below).
- `ProcessLister::installed(bundle_id)` answers "installed". The macOS
  daemon asks Launch Services (`automation::installed`), which launches
  nothing and asks for no permission. An answer it cannot give counts as
  installed. The guard caches the answer for 60 s (`INSTALLED_EVERY`)
  rather than following Launch Services notifications. It asks again at
  once when the lister changes, so a lister a test injects after the
  service started is never answered from the one before it.
- A hold is watched until the helper ends, even where Flowbar read as not
  installed: while one is held, every round lists the processes.
- A round changes the hold only on its own look. A live helper holds (or
  stops an owner's on); a helper gone ends only a hold that was there when
  the round began. A hold an arm set during the round came from a newer
  look, and a round that did not list (Flowbar not installed) leaves the
  hold as it is. With sharing not `enabled()`, a round lets any hold go.
- Every arm still lists the processes itself, whatever the lookup says.

### Wire and CLI

- `muster.proto` `DeskPolicy.enabled` (1) is the effective value: whether
  this Mac shares now. A new `bool enabled_by_default = 7` is
  `sharing.is_none()`.
- A hold shows as `enabled = false`, `enabled_by_default = true` and
  `stopped_reason = "flowbar"`. That combination means "on again by itself
  once Universal Control is disconnected"; with `enabled_by_default` false
  the same reason is the sticky stop.
- The Swift and HarmonyOS copies are regenerated. A later change that adds
  a desk interface field takes `DeskPolicy` field 8.
- `muster desk status` prints `sharing: on (default)`, `on`, `off`,
  `off (flowbar connected)` or `off (stopped: <reason>)`. With mode `OFF`
  its first line adds "no desk service on this device". On Linux and
  Windows the policy reads on, but no desk service runs.

### What does not become automatic

- No event tap until the first arm. An arm needs an entry here for a peer
  and that peer's input grant for this Mac.
- No visitor without an entry here.
- No clipboard: it needs the entry's clipboard right and `send_clipboard`,
  and both start off. (Superseded by ADR 0455: the clipboard goes with
  keyboard and mouse to every Mac that is shared both ways.)
- No permission prompt (R105).

## Alternatives

- **Keep the default off and print a hint.** The first run would still need
  a command on every Mac, which the owner rejected.
- **Make the Flowbar stop sticky for the default too** (the first design).
  A `FlowbarInput` seen once, for example while the owner upgrades with
  Universal Control still connected, would turn the default off for good.
  It would also fail device step A1 with no command listed for it. The
  arm's own check and the guard already keep the two taps apart while the
  helper runs, so stickiness adds nothing for the default.
- **Read every legacy `"enabled": false` as never chosen.** That would
  silently admit Macs a tester had added while keeping sharing off on
  purpose.
- **Store the hold in `DeskPolicy`** (a skipped field). Every whole-policy
  save would have to carry or drop it, and a stored policy would no longer
  be the owner's alone.
- **A separate wire field for the hold.** `stopped_reason` "flowbar" with
  `enabled_by_default` already tells the two apart, and field 8 is kept for
  the interface field.
- **Watch Launch Services for Flowbar's install.** A 60 s lookup is simpler
  and bounds how late a newly installed Flowbar is guarded. The arm's own
  check covers that minute.

## Consequences

- A fresh or upgraded Mac shares as soon as its owner adds a Mac and that
  Mac allows it back; no `sharing on` is needed.
- A Mac without Accessibility now reads `UNAVAILABLE`/`ADAPTER_DOWN`
  instead of `PAUSED`. So that a fresh Mac stays quiet, menu-bar-ui's
  permission row, PROBLEM badge, empty states and Quit caption now ask for
  sharing on *and* at least one Mac added (docs only; S16 is not built).
  (ADR 0455: at least one Mac shared.)
- Development-build owners who kept sharing off with no Mac added read on
  after the upgrade. Nobody is admitted until a Mac is added, and
  `muster desk sharing off` keeps it off from then on.
- The guard lists processes only on Macs with Flowbar installed, and
  while it watches a hold an arm found. A Flowbar installed while musterd
  runs is guarded by the arms at once and by the guard within a minute.
- `DeskPolicy.enabled` is gone from `muster-core`. Code that set it now
  calls `choose`, and code that read it calls `enabled()` or `shares()`.
- Tests that relied on the old off default were audited. Those that mean a
  Mac shares call `share()` (`choose(true)`), whose behaviour is unchanged.
  Single Macs and Macs without entries arm nothing either way.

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
no test was run here; build, tests and device acceptance are pending the
coordinator's round.

- Read for compilation: every user of `DeskPolicy.enabled`, `TargetState`
  literals (each has `..`), `v1::DeskPolicy` literals (each has
  `..Default::default()` or all fields), `desk::view`'s callers,
  `ProcessLister` implementations, and the test helpers in
  `musterd/tests/desk_service.rs`, whose signatures are unchanged.
- `rustfmt --edition 2024 --check` on each touched Rust file. The only
  diff is the known baseline in `desktop_session/occupancy.rs`, reached
  from `lib.rs`.
- `protoc-gen-swift` 1.38.1 and pbjs regenerated the Swift and HarmonyOS
  copies; the diffs are the new field and the comments. No Swift or ArkTS
  code reads `DeskPolicy`.
- `scripts/check-public-content.py`, `scripts/check-i18n.py`,
  `src/muster/scripts/check-layers.py` and `scripts/check-adr.sh
  origin/main`.

### Written, not run

- `muster-core`: `policy::tests::desk_sharing_default_and_storage`
  (new); `desk_arms_need_run_active` and `desk_defaults_and_storage`
  (extended).
- `musterd` unit: `desk::tests::view_shows_the_default_and_flowbar_hold`,
  `desk::tests::stored_switch_read_once` (new);
  `target_names_this_mac_and_follows_the_cover` (extended).
- `musterd` `desk_service`: `fresh_daemon_shares_by_default`,
  `explicit_off_survives_restart`,
  `interrupted_stop_is_sticky_with_default_sharing`,
  `flowbar_holds_default_sharing_until_it_ends`,
  `flowbar_guard_lists_only_with_flowbar_installed`,
  `flowbar_hold_found_by_an_arm_ends_with_the_helper` (new);
  `flowbar_input_helper_blocks_arm` and the restart test (extended).
- `muster-cli`: `desk::tests::status_prints_sharing_and_no_service`.

### After review (2026-12-10, this Mac, without compiling)

Still no compiler under the owner's rule; build and tests stay pending the
coordinator's round. The review found:

- Three existing `desk_service` tests (`flowbar_input_helper_blocks_arm`,
  `capture_not_armed_while_off_stopped_unready_or_flowbar`,
  `capture_rearm_checks_flowbar_before_the_guard`) inject their lister
  after `pair()` started the service. The guard's first round had already
  cached "not installed" from the default lister for 60 s, so it never
  listed within the tests' 20 s. The guard now keeps the lister with its
  cached answer and asks again when `Desk::processes` returns another one
  (`Arc::ptr_eq`). The tests are unchanged.
- A round that read no hold at its start, and then did not list (Flowbar
  read as not installed), could still end a hold an arm set meanwhile; no
  later round would find the helper again, and the Mac read on with its
  capture not armed. A round now changes the hold only on its own look:
  a live helper holds or stops, a helper gone ends only a hold read at the
  round's start, and with sharing not `enabled()` any hold goes.
- `flowbar_hold_found_by_an_arm_ends_with_the_helper` now keeps the helper
  live for longer than a guard round and checks that the hold and the
  disarmed capture stay, and that the guard itself listed.
- No test covered `stop_service` ending the hold; one does now.
- This record, ADR 0429's note and the `flowbar` module docs said the guard
  always checks at once at service start. They now say it first looks up
  whether Flowbar is installed and lists only if it is, or while it
  watches a hold.
- The `muster.proto` comments on `DeskPolicy.enabled` (1) and
  `stopped_reason` (6) now name the Flowbar hold. Swift was regenerated
  with `protoc-gen-swift` 1.38.1 (comments only); pbjs regenerated the
  HarmonyOS copy with no change, since it carries no `//` comments.

Read for compilation: the guard's cache now holds an
`Arc<dyn ProcessLister>` across awaits, which is `Send` because
`ProcessLister: Send + Sync`; `flowbar::installed` takes the lister and
has the guard as its only caller; `std::sync::Arc` in `flowbar.rs` is now
imported on every target, since the guard uses it everywhere. No public
signature or test helper changed. Rerun: `rustfmt --edition 2024 --check`
on `desk/flowbar.rs` and `tests/desk_service.rs` (clean),
`scripts/check-public-content.py`, `scripts/check-i18n.py`,
`src/muster/scripts/check-layers.py` and `scripts/check-adr.sh
origin/main`.

Written, not run: `desk_service`
`flowbar_hold_outlasts_a_guard_round_that_did_not_look` and
`flowbar_hold_ends_with_the_desk_service` (new);
`flowbar_hold_found_by_an_arm_ends_with_the_helper` (extended).

### Pending

- `cargo check`/`clippy`/`test` for `muster-core`, `muster-proto`,
  `musterd` and `muster-cli`, and the Linux and Windows gates; the Swift
  and HarmonyOS builds with the regenerated copies.
- Device acceptance: desk-and-displays §13 A1 as rewritten (on by default
  with no command, an explicit off across restart and reinstall, the
  Flowbar hold ending by itself), how long the Launch Services lookup takes
  on a Mac with and without Flowbar, and the macOS adapter starting with
  sharing on by default.
