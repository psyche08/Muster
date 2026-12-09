# ADR 0429: Keyboard and mouse sharing on macOS: the input adapter, permissions, update deferral and the Flowbar guard

- Date: 2026-12-10
- Status: Proposed; source and narrow checks only, coordinator checks and device acceptance pending
- Related: slice S9 of the desk plan
  ([desk-plan.md](../architecture/desk-plan.md)) and
  [desk-and-displays.md](../architecture/desk-and-displays.md) §4.4,
  §5.5, §5.7, §5.8, §5.9, §10, §14 items 14 and 16;
  [menu-bar-ui.md](../architecture/menu-bar-ui.md) §4.11;
  [DESK_INPUT_SPEC.md](../DESK_INPUT_SPEC.md) R32, R37, R73, R79, R87,
  R94, R102–R105, R120, R143, R144; umbrella ADR 0421; ADR 0424 (the
  macOS input shim and its binding), ADR 0427 (session signals), ADR 0428
  (the `desk.v1` service with a fake adapter). It extends ADR 0417's
  update deferral set.

## Context

ADR 0428 runs the `desk.v1` service over PeerLink with a fake input
adapter and advertises `desk.v1` only under test. ADR 0424 binds the macOS
input shim to the clean-room engine on its own engine thread. ADR 0427
reports sleep, lock, console and screen signals. Nothing yet connected
them, so a real Mac could not take part in a desk:

- the daemon never started the macOS adapter or advertised `desk.v1`;
- availability ignored the session and the shim's displays;
- nothing released injected input before a sleep, or recovered input a
  crash left down;
- musterd reported no input permission and could not ask for one;
- nobody on the driven Mac was told who was using it;
- the hourly updater (ADR 0417) could restart musterd in the middle of
  someone's typing on another Mac;
- Flowbar's Universal Control could run its own tap on the same Mac.

The slice landed in two commits. The first wired the adapter, availability,
will-sleep, the crash record and the readiness hand-offs. The second
(this record's commit) adds the permissions, the first-admission notice,
the update deferral and the Flowbar guard. This record covers both.

## Decision

### 1. The macOS adapter in musterd (part 1)

- **Which adapter runs.** `desk::adapter::Adapter` is either the fake
  adapter in the desk engine's task (`Adapter::Fake`, every platform's
  tests and the only adapter off macOS) or an engine thread
  (`Adapter::Thread`, `desk::mac::ThreadSide`). On macOS the daemon binary
  sets `DaemonConfig.desk`; a desktop that listens then starts the service
  with `Spec::Mac` (`muster_platform::macos::desk_input::EngineThread`) and
  advertises `desk.v1` (`DeviceInfo.services`). Tests and embedded daemons
  never start it. Tests drive the same wiring with the fake adapter on an
  engine thread of the same kind (`Spec::FakeThread`).
- **Jobs and hand-offs (R32, R37).** The target engine and the shim handle
  live on the engine thread; the desk engine reaches them through jobs
  (`Runner`, `mac::call` with a timeout). Inbound input is buffered per
  stream in an `InboundQueue` and moved with one job when the buffer goes
  from empty to non-empty.
- **Readiness (R143).** The thread starts with the service whether or not
  sharing is on, so the Mac's displays are known. Its first job replays the
  crash record, applies a recorded inhibit and measures the capabilities,
  which make it ready. Five seconds without readiness are reported once. A
  failure ends the thread (which destroys the handle and restores local
  control); only the owner restarts it, by turning sharing off and on.
- **Tap retry (R87).** `TAP_REENABLE_FAILED` stops the tap and starts it
  again after 3 s, at most three times a minute; then it is an adapter
  failure. (The tap runs only once this Mac's capture is armed; see
  Departures.)
- **Availability (§5.8, R73).** `desk::session::Feed` turns the session
  signals into `Availability` suspensions. The adapter adds `Displays`
  without a usable display (R72) and a failed adapter for one that cannot
  post (R103). The engine thread re-reads displays while the desk is
  active.
- **Will-sleep (ADR 0427).** A will-sleep hook releases everything the
  target engine injected before the sleep is acknowledged, within 900 ms of
  the 1 s hook bound; the visitor is revoked with `ASLEEP` at the next tick.
- **Crash record (R144).** `desk.held` in musterd's state directory follows
  the injected modifiers and buttons (atomic rename, no fsync), is replayed
  when the adapter starts, before anything is armed, and is emptied after a
  recovery and after an orderly stop. An orderly stop joins the engine
  thread, which calls `muster_input_destroy`.
- **Inhibit (R94).** Locked Use's inhibit fence and its clearing are
  answered through `Reach`, on the engine thread within 2 s, or recorded
  and applied when the adapter starts.

### 2. Permissions (R102–R105)

- **Who reads.** musterd reads its own grants (R102): the shim's
  `permissions` and `request` run on the engine thread. The thread reads
  them when it prepares, every 5 s (`PERMISSIONS_EVERY`) and after a
  request, and keeps the last read in a slot `Reach` shares. The fake
  adapter in the task is read on demand. Nothing prompts automatically.
- **`DeviceState.input_monitoring = 22` and `post_event = 23`.** On macOS,
  "granted" or "missing" (denied or never asked) from that read; "" off
  macOS or while no adapter has read them, as for `screen_recording`.
- **`Request.device_request_input_monitoring = 348`** (local owner only,
  like the other permission prompts) asks Input Monitoring through the
  adapter and answers `DeviceInfo` with the values read again. Off macOS it
  is `UNAVAILABLE`.
- **`DeskRequest.request_permission = 14`** takes the input-spec
  `mi_request` value (0 Accessibility, 1 Input Monitoring, 2 Listen Event,
  3 Post Event), asks once on the owner's explicit action (R105) and
  answers `DeskStatus`. Another value is `INVALID`; without a desk service
  it is `UNAVAILABLE`.
- **`DeskStatus.permissions = 7`** is a `DeskPermissions` message: the four
  R104 `Access` values (`DeskAccess`: unknown, granted, denied, not
  determined) and `restart_required`. That is true when the adapter
  measured a failed tap or cleared key bits under a granted preflight
  (`InputCapabilities.restart_required`), or measured no injection while
  Post Event now reads as granted: macOS caches grants per process, so
  only a restarted musterd (the ADR 0227 full restart) sees them. Absent
  while no adapter runs.

### 3. The first-admission notice (menu-bar-ui §4.11 item 2)

- When this Mac admits a visitor, the engine asks
  `desk::notice::first_today`: the first admission of that source Mac on
  this local calendar day. kv `desk.noticed` keeps the day per source Mac,
  so a restarted daemon or desk service does not repeat it; only the
  current day's records are kept.
- Only the macOS adapter's daemon shows it, through the existing notice
  helper (`muster_platform::macos::notice::Notice`, ADR 0087, 0128), off
  the desk engine's task, for about 10 s: title "Mac-A is using this Mac's
  keyboard and mouse", body "Press ⌃⌥⇧X on it to return." Test adapters
  record the decision (`DeskSnapshot.notices`) and show nothing.
- The text is the muster-i18n catalog's `desk` domain (en, zh-Hans):
  `admission_notice_title` and `admission_notice_body`. musterd now
  depends on muster-i18n (`check-layers.py`, MODULES.md).

### 4. Updates while sharing (extends ADR 0417's deferral set)

- `Daemon::update_deferral` keeps ADR 0417's reasons (a Remote desktop
  session, CLI turns) and adds the desk's: "keyboard and mouse are being
  shared with Mac-B" (`t!(desk::UPDATE_DEFERRED, mac = …)`, the roster
  name). It applies while `Desk::sharing_with` names a Mac.
- The desk engine publishes `sharing_with` every tick (50 ms) and clears
  it when it stops:
  - this Mac's source is Sending: the Mac its input is on;
  - otherwise, the visitor admitted here, if its input was seen in the
    last 5 minutes (`OCCUPANT_IDLE`). The admission itself counts as
    input; heartbeats do not, so a pointer parked here stops holding the
    update back after 5 minutes (A16).
- "Or that holds anything" (§5.5) is covered by the same rule: a source
  that holds a key or button sends `Held` at least every 250 ms (R120),
  which is input, and this Mac releases what a stream holds after 1 s
  without input. So a visitor that holds anything always had input in the
  last second.
- As in ADR 0417, only the unattended lease is refused (`BUSY` with the
  reason); the attended lease from Settings is granted.

### 5. The Flowbar guard (D2; desk-and-displays §14 item 16)

- `desk::flowbar` matches a running process whose executable is named
  `FlowbarInput` **and** that runs inside an app bundle whose identifier
  is `local.flowbar.Flowbar`. Flowbar's main app has the same identifier
  and is never matched, so Flowbar may keep running; a `FlowbarInput` in
  any other bundle, or outside one, is not matched either.
- The processes come from a `ProcessLister`. The macOS daemon binary uses
  libproc (`muster_platform::macos::procs::executables_named`,
  `bundle_for_executable`) and Core Foundation
  (`flowbar::bundle_identifier`). Every other daemon, tests included, lists
  nothing unless a test injects a lister
  (`Daemon::set_desk_processes`); no test looks at real processes.
- **Refusal.** `DeskRequest.set_enabled(true)` and `resume` are refused
  with `CONFLICT` "Disconnect Universal Control in Flowbar"
  (`t!(desk::DISCONNECT_FLOWBAR)`) while the helper runs, and write
  nothing. The text never says to quit Flowbar.
- **Stop.** While a desk service runs, a guard task checks at once and
  then every 2 s while sharing is on. If the helper runs, it turns sharing
  off with `stopped_reason = "flowbar"`; the engine sends this Mac's input
  home and refuses visitors (Paused). The stop is sticky: sharing stays
  off until the owner turns it on, which checks again. `DeskStatus.mode`
  is now `INTERRUPTED` for any `stopped_reason` ("sharing stopped by
  itself"), not only `"interrupted"`.
- The check runs off the async runtime (`spawn_blocking`).

### Departures from the design

- **No Pointing state, no source capture.** Neither part wires this Mac's
  tap to a source engine: the engine thread runs no tap (`capture` stays
  false) and the desk's source side is still ADR 0428's minimal one, driven
  by the test handle. So the deferral's "Sending or Pointing" is Sending
  only, and "arm" means turning sharing on (and the service starting with
  it on). That source does not refuse an `Enter` while sharing is off; it
  goes Home with `PAUSED` at the next tick. The device acceptance below that moves a real pointer between
  Macs needs that wiring first.
- **`DeskStatus.permissions`** is one `DeskPermissions` message rather than
  the design sketch's `repeated PermissionState` (§4.4). The four R104
  values and `restart_required` are what app-core needs to build the
  menu-bar-ui `PermissionRow`s (`PermissionState` there is an app.proto
  ViewModel type).
- **Display language.** musterd never sets a muster-i18n locale, so the
  notice and the two reasons render in English even when the app shows
  Chinese. Passing the app's locale to musterd is a follow-up.
- **The R105 re-read cadence.** musterd re-reads every 5 s whenever the
  adapter runs, not only while Settings is open: the reads are preflight
  calls and never prompt.
- **The notice's duration** (about 10 s) is not in the design.

### Proto numbers

On 2026-12-10 every local and `origin` branch and `HEAD` (54 refs) were
checked: none used these numbers in these messages, and none defined the
new names.

- `DeviceState`: `input_monitoring = 22`, `post_event = 23`.
- `Request` (oneof `req`): `device_request_input_monitoring = 348`, with
  the new empty message `DeviceRequestInputMonitoringRequest`.
- `DeskRequest` (oneof `op`): `request_permission = 14`. 12 and 13 stay
  left for `remote_capture` (S10) and `restart_adapter`.
- `DeskStatus`: `permissions = 7`.
- New message `DeskPermissions` (1 `accessibility`, 2 `input_monitoring`,
  3 `listen_event`, 4 `post_event`, 5 `restart_required`) and new enum
  `DeskAccess` (0 unknown, 1 granted, 2 denied, 3 not determined).

## Alternatives

- **Read the permissions in `device_state` directly.** The shim's
  permission functions are handle-less (R37), but the Rust binding reaches
  them through the engine thread's `Shim`, and a TCC preflight on every
  device state build is wasteful. The engine thread's last read, at most
  5 s old and refreshed after every request, is enough.
- **Count heartbeats as occupant input.** A parked pointer would then hold
  updates for as long as the link stays up, which §5.5 and A16 rule out.
- **Track held keys separately for the deferral.** R120 already makes a
  holding source send input at least every 250 ms, so a second held-key
  tracker in musterd would only repeat the target engine's.
- **Stop the whole desk (the run register) for Flowbar.** The conflict is
  two taps on one Mac; stopping every Mac's desk would punish the others.
  Turning this Mac's sharing off is local and sticky.
- **Match Flowbar's bundle identifier alone.** That would also match
  Flowbar's main app, which stays installed and running where it hosts
  other services (D2).
- **Show the notice from the app.** The app may not run while musterd
  shares (menu-bar-ui §4.12); musterd decides and shows it.

## Consequences

- A macOS desktop that runs the daemon binary takes visitors from other
  Macs with the real adapter, and is unavailable while asleep, locked, off
  the console, with its screens asleep or without a usable display.
- The app can show permission rows from `DeviceState` and `DeskStatus` and
  offer "Request Access" and a restart; that UI is a later slice.
- Unattended updates wait while this Mac shares keyboard and mouse,
  extending ADR 0417's deferral set; ADR 0417 itself is unchanged. An idle
  parked pointer no longer holds them after 5 minutes.
- Flowbar can stay installed and running; only its Universal Control must
  be disconnected for Muster's sharing to run.
- musterd gains a muster-i18n dependency.

## Verification

### Run by the slice author (2026-12-10, macOS build Mac)

Part 1 (`302be1f0`) was checked when it was committed. The runs below are
on part 2's tree. Every cargo run followed `cargo clean -p muster-proto
-p muster-i18n -p muster-platform -p musterd` in the same build lock,
because other worktrees share the target directory.

- `gen-protos.sh` for Swift (`protoc-gen-swift` 1.43.0) and HarmonyOS (the
  cached protobufjs-cli 1.3.3), then `swift build --target MusterCore`:
  pass.
- `cargo check -p muster-platform -p musterd --tests`: pass, no warnings.
- `cargo clippy --no-deps -p muster-platform -p musterd --tests`: no
  finding in a changed file, the integration tests included. The findings
  it prints are existing ones in untouched files (`build_info.rs:37`,
  `desktop_session/host.rs:420`, `service_access.rs:151-152`,
  `desktop_tasks.rs:120`, `tests/access.rs:719-724`), so `-- -D warnings`
  stops there. Without `--no-deps` it stops earlier, at the existing
  `muster-agent` `projection.rs:240` `clone_on_copy`.
- `cargo fmt --check` on the two packages: only the untouched
  `musterd/examples/local-dev.rs` and `desktop_session/occupancy.rs`
  differ, as before.
- `cargo test -p musterd --test desk_service`: 36 pass, three runs in a
  row, with these 5 new:
  - `update_deferred_while_sending_or_occupied`
  - `parked_visitor_stops_deferring_after_idle`
  - `flowbar_input_helper_blocks_arm`
  - `first_admission_noticed_once_a_day`
  - `input_permissions_reported_and_requested`

  The first run of the new tests failed once, in
  `flowbar_input_helper_blocks_arm`: it asserted that the test handle's
  `Enter` is refused while sharing is off, which ADR 0428's minimal source
  does not do (it goes Home at the next tick; Departures). That assertion
  was removed.
- `cargo test -p musterd --lib desk::`: 29 pass, including the new
  `desk::flowbar::tests::only_the_input_helper_in_flowbar_counts`,
  `desk::notice::tests::local_days_are_consecutive` and
  `desk::store::tests::first_admission_is_once_per_mac_per_day`, and
  `desk::tests::desk_requests_refused_from_a_member`, which now covers
  `request_permission`.
- `cargo test -p musterd --lib --
  setup_permission_tests::screen_recording_prompt_is_local_only` (now also
  Input Monitoring): pass.
- `cargo test -p muster-platform --lib -- lists_executables_by_file_name`
  (new): pass.
- `scripts/check-adr.sh origin/main`, `scripts/check-public-content.py`,
  `scripts/check-i18n.py` and `src/muster/scripts/check-layers.py`: pass.

### Coordinator checks still to run

The full checks for S9 in the desk plan:
- C (the check suite);
- R `-p muster-platform -p musterd` (whole-crate tests; only the
  `desk_service` binary and the named unit tests above were run here);
- G (generated bindings);
- O (`DeskInputTests.m` again);
- X+ios;
- L+apple+swift (the Linux container and native macOS checks, including
  the app targets that consume `muster.pb.swift`).

None of these were run here. Whole-crate tests of crates other than
muster-desk, `cargo test --workspace`, `swift test` and `xcodebuild` were
out of scope. muster-app-core and muster-cli were not rebuilt; they build
`DeviceState` and `DeskRequest` with `..Default::default()` or by variant
and should not need a change.

### Only devices can show

Nothing here was run on a device. On Mac-A, Mac-B and Mac-C, with grants
and Take Back through the `muster desk` CLI (desk-plan S9):

- input-spec D1–D6, D8–D14, D15, D16–D22, D24 and D25;
- desk-and-displays A1, A2, A3, A4, A5, A6, A11, A12, A13 and A16;
- A10, the input and desk-stop half: the desk stops, there is no
  automatic resume, and `muster desk resume` on Mac-B starts it again;
- the Flowbar guard: with Flowbar's Universal Control connected on Mac-A,
  turning sharing on is refused with "Disconnect Universal Control in
  Flowbar"; after Disconnect in Flowbar, with Flowbar still running, it
  succeeds; connecting Universal Control while sharing is on turns it off;
- the first-admission banner on the driven Mac, once per source Mac per
  day;
- record OPEN-2, OPEN-3, OPEN-4, OPEN-5, OPEN-7, OPEN-8, OPEN-9 and
  OPEN-11, and A13's numbers, which decide S21.

Most of the input items (every crossing, D1's capture half, A1–A6) also
need this Mac's capture wired to a source engine first (Departures).

**R102 TCC attribution is unverified.** R102 expects the grants to be
attributed to the Muster bundle, while today Settings asks the person to
enable musterd's own entry for Accessibility
(`src/native/apple/MusterApp/Sources/MusterUI/DesktopSetupView.swift:59-67`,
signed `dev.linsheng.musterd`). Which identity macOS attributes the
preflight and prompt answers to, and whether `restart_required` then
clears after a restart, only a device shows.
