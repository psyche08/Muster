# ADR 0432: Control display brightness through the monitors helper

- Date: 2026-12-09
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; source and narrow checks only, coordinator checks and device acceptance pending)
- Domain: desk
- Related: slice S12 of the desk and displays design
  ([desk-and-displays](../../architecture/desk-and-displays.md) §4.4, §7, §10;
  [desk-plan](../../architecture/desk-plan.md) S12); umbrella
  [ADR 0421](0421-desk-displays-and-menu-bar-design.md) (the pure
  `muster-monitors` crate); [ADR 0427](0427-macos-session-signals.md) (the
  session signals this slice consumes);
  [ADR 0223](0223-locked-use-blackens-displays-with-a-gamma-table.md) (why
  the Locked Use cover must be the only gamma writer, and why DDC stays
  quiet around lock and wake). Desk-wide dim and remote control follow in S13
  (ADR 0433); the display configuration in S14 (ADR 0434).

## Context

Muster takes over display brightness from Flowbar. `muster-monitors`
(ADR 0421) decides everything: the method order (DisplayServices, DDC/CI,
gamma), verification, the DDC breaker, the quiet rules, the restore record and
the dim and restore step machines. It touches no display, clock or file.
Something must make the calls, keep the records and the clock, and respect
the Locked Use cover, which resets every gamma table when it is released.

musterd's main thread serves the window server (ADR 0164), DDC over
`IOAVService` I2C can hang, and a hung display call must not take musterd or
the cover with it. Flowbar may still run on a Mac with its own brightness
sync on, and two writers would fight.

## Decision

### The helper (first commit of this slice)

`muster-panel --monitors` is a long-lived helper process.

- Its main thread lists displays (names, sizes, refresh rate, physical size,
  main flag), holds the reconfiguration callback, answers pings, and makes
  the DisplayServices and gamma calls. Whether a display has a DDC/CI
  channel is looked up in the I/O Registry alone
  (`muster_monitors_ddc_found`): the main thread never creates or uses an
  `IOAVService`, so a wedged I2C bus cannot make it miss a ping.
- DDC/CI runs on one serial worker thread with a deadline per operation (its
  own sleeps plus 2 s). A DDC operation past its deadline fails and counts in
  the breaker; the display is marked wedged until the helper restarts, and
  the helper is not killed, so gamma levels on other displays survive.
- It reports every DDC/I2C transaction with a monotonic and a wall-clock
  time, the display UUID, read or write, and the result.
- `muster-platform::monitors_wire` is the JSON-lines protocol and needs no
  OS; `macos::monitors_client` is musterd's side.

### musterd: one actor per Mac

`musterd::monitors` is a single-writer actor. It owns the `Controller`, the
`Quiet` gate, the restore `Record`, the `Inventory` and the helper, and it is
the only writer of the monitors records (§7.8). It runs on a listening
Desktop on macOS. Every other build compiles it, phones included, but never
starts it (`Daemon.monitors` is `None` there), and its `mod` allows dead
code off macOS; see the departures below.

- **Supervision** (`monitors/helper.rs`). Every 1 s musterd pings the
  helper's main thread. The deadline is 2 s, or 10 s while a display
  configuration request runs (`configuring`, for S14). A missed echo SIGKILLs
  the helper and takes the crash path:
  - `Controller::helper_lost`: a DDC request in flight, the controller's or a
    run's, counts as a breaker failure (`Deadline`) and is not replayed;
  - a restore being finished ends there, as a step past its deadline would
    (`RESTORE_UNVERIFIED`, §7.2): nothing more of it is sent, its record
    entry stays as it was, and it is tried again after 30 s;
  - `Record::reverted`, persisted before anything is written again; what it
    reports is logged (`after the gamma revert <uuid> needs <need>`), and
    each `Reapply::Dim` is queued;
  - the musterd DDC log marks the request in flight `Deadline`;
  - a restart after 1 s, doubling to 30 s; a helper that ran for 60 s
    restarts after 1 s again.

  An exit the actor did not ask for takes the same path.
- **Records** (`monitors/record.rs`):
  - kv `monitors.desired`: `muster_monitors::control::Saved` per display.
    This is the desired level and the per-display "Use DDC/CI" switch
    (`set_ddc`), and it also records whether the breaker tripped.
  - kv `monitors.restore`: the restore record.
  - kv `monitors.ask_before_dim`: a JSON boolean, on by default.

  The records are read back one entry at a time, so an entry this build
  cannot read is dropped alone.
- **Levels.**
  - A committed level is recorded when it arrives (`Record::slider_committed`,
    latest wins by arrival): it ends a dim's origin and drops a pending
    restore.
  - A gamma level verified after a revert sets `gamma_applied` again.
  - At start musterd runs `Record::reverted`, because the old helper's gamma
    tables went with it.
  - The first list attaches displays as `Appeared::AtStart`, so only software
    levels go back. Later additions, and displays whose capabilities changed,
    attach as `Plugged`.
- **Restores and dims after a revert.**
  - Once the displays have settled, a restore the record still holds finishes
    through `RestoreRun`. DDC-only restores wait for `DdcReach::Ready`. A
    person's level waiting for the same display goes first. A restore that
    is deferred or unverified is tried again after 30 s.
  - Each `Reapply::Dim` puts gamma 0 back, unless the entry is no longer a
    dim in effect.
  - Every run step that reaches the display is reported to the controller:
    DDC reads and writes are bracketed by `ddc_started` and `ddc_finished`,
    a run's DDC write waits for `ddc_write_at`, and gamma writes go through
    `gamma_written`. The controller hears about a step's reply even after
    its run ended, as long as the helper that answered is still the current
    one.
  - A run's DDC step is checked against the quiet rules and the breaker
    (`Controller::ddc_reach`) when it would go, not only when the run
    started: a lock, sleep or reconfiguration that comes during the gamma
    step or the 250 ms spacing holds it. Such a step is answered as not
    written, so the run keeps the restore in the record and finishes it
    after the quiet window. The spacing wait is the actor's own timer, and
    the check runs again when it ends.
  - A run lives only as long as the helper it started with. When that helper
    stops for a cover, the run ends and the record keeps the restore, which
    finishes after the cover (§7.4 step 3).
  - A person's committed level for a display whose restore is running ends
    that run: none of its steps follow, it commits nothing, and it is not
    tried again (§7.8). As a guard, a run commits only over the record entry
    it started from.
- **Quiet rules.** The session signals sink (ADR 0427) feeds the actor:
  - locked = off the console, or login not done, or the screen locked;
  - asleep = system asleep or every screen asleep.

  The baseline reading is applied once the signals thread starts. A
  reconfiguration callback with interesting flags signals `Reconfigured`
  and schedules a coalesced re-read. Each list signals `Screens`. Waking and
  screens waking re-read the list.
- **DDC log.** Every DDC request musterd sends is logged under
  `musterd::monitors::ddc` and kept in a ring of 256 entries. Each entry has
  musterd's monotonic and wall-clock time, the helper generation, the UUID,
  read or write, the cause (`Level`, `Refresh`, `Restore`) and the result.
  - The helper's own per-transaction records are logged under the same
    target. A helper transaction while `Quiet::ddc` pauses is logged as a
    warning for device step M2.
  - `muster debug monitors-ddc-log` prints the ring.
- **Covers** (§7.4). `Monitors::raise(cover)` stops the helper (stdin close,
  SIGKILL after 300 ms) and waits for it to exit, at most 2 s, before the
  cover goes up.
  - The revert is recorded, and nothing is written while any cover holds.
  - Dropping the returned hold releases the cover. Once every cover is gone
    and the displays have been steady for 3 s, the helper restarts and
    levels, queued writes, dims and restores go back.
  - Call sites:
    - Locked Use, before `os.guard` starts the watchdog and cover; the hold
      lasts until the transaction's actor returns;
    - the blackout supervisor, before the panel starts; held until the owner
      turns the blackout off, across the panel's retries;
    - the privacy cover, in `Daemon::set_privacy_cover` (`DeviceSetCover`).
      The app draws this cover as a window and writes no gamma table, so the
      cover is recorded first, in arrival order, and gates access at once;
      the helper is stopped after. Requests take the monitors hold one at a
      time under an async lock, each matching it to the cover as it is by
      then, so the last request decides both the cover and the hold.
- **Flowbar** (§10, `muster-platform::macos::flowbar`).
  - The adapter reads `followBuiltInBrightness` in the `local.flowbar.Flowbar`
    preferences domain (`CFPreferencesAppSynchronize`, then
    `CFPreferencesCopyAppValue`). Only when that is true does it look for a
    running process inside an app bundle whose `CFBundleIdentifier` is
    `local.flowbar.Flowbar`.
  - musterd checks once at start, before anything is written, and then every
    5 s.
  - While the conflict holds, `MonitorsStatus.flowbar_brightness_sync` is
    true. Stored levels waiting to go back are dropped
    (`Controller::drop_reapplies`). Dims are not put back and pending
    restores do not run, but both stay in the record and go back once the
    sync stops, so a row never says dimmed for a dim that will not return.
    What a person asks for is still written.
  - The notice text is `muster_app_core::monitors::notice`, from the catalog
    key `monitors.flowbar_brightness_sync`: "Flowbar is also changing
    brightness" / "Flowbar 也在调整亮度".

### Protocol (local owner only)

| Message | Field | Number |
|---|---|---|
| `Request.req` | `MonitorsRequest monitors` | 347 |
| `Response.resp` | `MonitorsStatus monitors` | 347 |
| `Event.ev` | `MonitorsStatus monitors` (the watch) | 347 |
| `MonitorsRequest.op` | `watch` 1, `list` 2, `set_level` 3, `refresh` 11, `set_ddc` 12, `set_ask_before_dim` 13; 4-10 left for S13/S14 | |
| `MonitorSetLevel` | `uuid` 1, `level` 2 (0..1), `commit` 3 (false = preview) | |
| `MonitorDdc` | `uuid` 1, `enabled` 2 | |
| `MonitorPanel` | 1-22: uuid, name, built_in, main, method, has_level, level, has_target, target, write, block, dimmed, ddc_available, ddc_enabled, points_w/h, pixels_w/h, refresh_hz, width_mm, height_mm, read_unix_ms | |
| `MonitorsStatus` | `panels` 1, `ask_before_dim` 3, `rev` 5, `flowbar_brightness_sync` 6; 2 and 4 left for later slices | |
| enums | `MonitorMethod` (NONE, DISPLAY_SERVICES, DDC, SOFTWARE), `MonitorWrite` (IDLE, PENDING, DEFERRED, FAILED, STALE), `MonitorBlock` (NONE, LOCKED, COVERED, ASLEEP, NO_CONTROL) | |

No branch used 347 in `muster.proto`, or any `Monitor*` message name, when
this was written. `watch: true` streams on `Event` 347 and answers `Ack` when
cancelled. Every other operation answers the status. `list` and `refresh`
answer after the next display read; a refresh then makes the DDC reads that
the quiet rules, the breaker and the 60 s budget allow. All operations are
`Access::LocalOnly`, and a device without the actor answers `Unavailable`.

### Departures from the plan's wording

- `muster-monitors` gains `Controller::drop_reapplies`, which is additive.
  Without it the actor could not skip stored-level writes and keep a person's.
- `MonitorPanel.method`, `write` and `block` are proto enums, not integers.
  `set_level` takes a display UUID and a 0..1 fraction, the controller's own
  terms. `MonitorsStatus.flowbar_brightness_sync` (6) is new.
- The plan says Flowbar is read "before automatic writes". The actor reads it
  before its first write and then every 5 s, so as not to block on cfprefsd
  and libproc. A sync turned on less than 5 s before a stored level goes back
  can still lose to that one write.
- The privacy cover stops the helper too, as §7.4 says (the plan names Locked
  Use and blackout). It is recorded before the helper has exited, not
  after: it draws no gamma, and a cover that waited up to 2 s would leave
  Remote and desk admission open meanwhile.
- desk-and-displays §2.3 excludes `musterd::monitors` from the phone builds
  (iOS, Android, HarmonyOS) with
  `#[cfg(not(any(target_os = "ios", target_os = "android", target_env = "ohos")))]`.
  This slice does not: the module, the `Daemon` fields `monitors` and
  `privacy_monitors`, the `Req::Monitors` dispatch and the cover call sites
  compile on every target, and the actor never starts off macOS.
  `musterd::desk` (ADR 0426) does the same today. Gating both is one change
  that needs the phone builds (X+ios and the Android and HarmonyOS builds)
  to verify, which slice authors do not run; it is left to the
  coordinator or a later slice.

## Alternatives

- **Run the display calls in musterd.** A hung DDC or DisplayServices call
  would hang musterd, and gamma tables would outlive no process that could
  revert them. Rejected for a helper that can be killed.
- **Restart the helper as soon as a cover is released.** §7.4 wants the
  displays steady first, and the cover's ColorSync restore must finish.
  Rejected.
- **Poll `locked_use.active()` and the blackout's state instead of explicit
  holds.** It would race the cover: the helper might still be writing when
  the cover rises. Rejected for holds taken before each cover starts.
- **Read Flowbar's preference before every automatic write.** It blocks the
  actor on cfprefsd and a process scan. Polled instead (above).

## Consequences

- Brightness is a musterd service with one writer. A helper hang or crash
  costs at most the levels in software, and those go back after the
  restart. Hardware levels are never replayed blindly.
- The Locked Use cover and the blackout take up to 2 s longer to rise
  while the helper exits; the wait is bounded and the cover rises either
  way. The privacy cover is recorded at once.
- Every listening Desktop musterd on macOS starts `muster-panel --monitors`
  and reads Flowbar's preferences every 5 s.
- There is no UI yet. The Displays section and the menu bar consume
  `MonitorsStatus` in later slices.

## Verification

### Run by the slice author (2026-12-09, this Mac, serial under the build lock)

The first round ran with the two commits of this slice; the review round
(the third commit) re-ran everything below except where it says "first
round".

- Before the checks, `cargo clean -p` of the crates checked and changed
  (`muster-monitors`, `muster-proto`, `muster-platform`, `musterd`; in the
  first round also `muster-app-core` and `muster-i18n`). Then `cargo check
  -p muster-monitors -p muster-platform -p musterd --tests`: clean, no
  warnings.
- `cargo clippy -p muster-platform -p musterd --tests -- -D warnings` and
  `cargo clippy --no-deps -p muster-monitors -p muster-platform -p musterd
  --tests -- -D warnings` (clippy 0.1.98): no finding in a changed file.
  Findings already in unchanged files stop the builds, and C will stop on
  them until the baseline accepts or fixes them:
  `muster-agent/src/service/projection.rs:240` (without `--no-deps`, first),
  `musterd/src/build_info.rs:37`, `musterd/src/locked_use/mod.rs:87`,
  `musterd/src/desktop_session/host.rs:420`,
  `musterd/src/service_access.rs:151` and `:152`, and
  `musterd/src/desktop_tasks.rs:120`; in the first round also
  `muster-app-core/src/desktop_startup.rs:511`.
- `xcrun clang -fsyntax-only -mmacosx-version-min=14.0 -fobjc-arc
  src/native/apple/MusterMacShim/Sources/Display/Monitors.m`: exit 0.
- The helper, its protocol and its client (first commit), by name filter:
  - `cargo test -p muster-platform --lib monitors`: 15 passed. These are
    `monitors_wire::tests` (7: round trips, decoding, refusals, deadlines,
    the records `muster-monitors` keeps), `macos::monitors_client::tests`
    (4: reply matching, a stuck main thread missing the ping, a helper that
    never says ready, notices) and `macos::monitors_helper::tests` (4: DC 5
    `reconfiguration_callback_registered_once_and_removed`, DDC write
    verification and transaction records, a DDC operation past its deadline
    wedging only its display, gamma ratios).
  - `cargo test -p muster-platform --test monitors_helper`: 2 passed, DC 4
    `enumerates_live_displays` and DC 7
    `reports_name_and_point_size_for_every_online_display`. They spawn the
    built `muster-panel --monitors` and list this Mac's displays (no DDC
    request, no gamma write); with `--nocapture` neither printed its skip
    line, so they ran against real displays. DC 4, DC 5 and DC 7 skip on a
    host with no display online, so a container run passes without them.
- The musterd actor: `cargo test -p musterd --lib monitors::`: 14 passed,
  five runs in a row after the last change. The actor tests run on tokio's
  paused clock against an in-process fake helper:
  - `helper_stopped_before_cover`: `raise(LockedUse)` returns only after the
    helper was stopped, not killed. The record shows the revert. A level
    asked for under the cover is `DEFERRED` and nothing starts. After the
    release a new helper starts no sooner than 3 s later and writes the
    newer level.
  - `helper_hang_killed_and_restore_reported`: a dimmed gamma display's
    revert is recorded at start and the dim is put back after 3 s. A DDC
    write hangs while pings stop. The helper is killed within the interval
    plus the deadline. The write is logged `Deadline` and the row is
    `FAILED`. The revert is in the record before the restart, which comes
    after the 1 s backoff and puts the dim back. The DDC write is never sent
    to the new helper.
  - `restore_cut_by_a_crash_is_tried_again`: the helper is killed while a
    restore's gamma write is in flight. Nothing more of the restore is sent
    (no DDC request is logged), the record entry is unchanged, and the
    restore runs again on the new helper no sooner than 30 s after the kill
    and is removed from the record.
  - `persons_level_after_a_restore_cut_by_a_crash_is_written`: after the
    same crash, a person's DDC level is written on the new helper, the entry
    becomes the person's, and no restore write follows.
  - `persons_commit_during_a_restore_replaces_it`: a person's level arrives
    while the restore's DDC write is in flight; that write then fails. The
    record keeps the person's level with no pending restore, the person's
    level is written after the breaker's backoff, and no restore write
    follows.
  - `restore_ddc_step_waits_for_a_lock_that_came_mid_run`: a screen lock
    arrives during the restore's gamma step. No DDC request is sent while
    locked; the record keeps the restore with its gamma part done; the DDC
    write goes no sooner than 3 s after the unlock.
  - `ddc_transaction_log_records_every_request`: a refresh read, a write and
    a failed write are each logged in order, with both clocks, the
    generation, the cause and the result.
  - `flowbar_brightness_sync_shows_conflict`: with the sync on, the status
    carries the conflict and a stored software level is not put back. A
    person's level is still written. Turning the sync off clears the flag.
  - `flowbar_sync_holds_a_dim_until_it_ends`: with the sync on, a dim that
    the start's revert took away is not put back and the row still says
    dimmed; when the sync stops, the dim goes back and is marked applied.
  - `committed_levels_are_stored_and_software_levels_put_back_at_start`:
    `monitors.desired` and the record are written on commit. After a restart
    on the same store only the gamma level goes back, after the settle; the
    DisplayServices level does not.
  - `pending_restore_finishes_once_settled`: a DDC-only pending restore is
    written as its raw value after the settle. The log shows it as a
    `Restore` write, and the entry is removed.
  - `session_lock_holds_ddc_until_settled`: a screen lock holds a DDC write
    (`LOCKED`, `DEFERRED`). It goes no sooner than 3 s after the unlock. A
    baseline off the console reads locked.
  - `record::records_round_trip_and_default_to_asking`,
    `helper::configuration_gets_the_longer_deadline`.

  The five tests added in the review round were also run once against the
  actor before its fixes; all five failed there.
- `cargo test -p muster-monitors dropped_reapplies` and `cargo test -p
  muster-platform --lib macos::flowbar` (reads Calculator's bundle
  identifier and this Mac's Flowbar preference without asserting it): each
  1 passed. First round: `cargo test -p muster-app-core --lib monitors::`,
  1 passed.
- `rustfmt --edition 2024` on the changed Rust files only. `cargo fmt
  --check` also reports `muster-app-core/src/update/tests.rs`,
  `musterd/examples/local-dev.rs` and
  `musterd/src/desktop_session/occupancy.rs`, which this slice does not
  change, so they were not reformatted.
- Swift: `src/native/apple/MusterApp/scripts/gen-protos.sh` with the pinned
  `protoc-gen-swift` 1.38.1. In the first round only `muster.pb.swift`
  changed; in the review round nothing changed. Then `swift build --target
  MusterCore`: complete.
- HarmonyOS (first round): `src/native/harmonyos/muster/scripts/gen-protos.sh`
  with the cached protobufjs-cli 1.3.3, offline. The script compiles
  `muster.proto` and `app.proto` into one module, and the base's module
  predated ADR 0435's `app.proto` additions, which that slice chose not to
  regenerate. So besides this slice's `Monitor*` messages, enums and the
  347 fields of the `Request`, `Response` and `Event` oneofs, the
  regenerated `muster.js` and `muster.d.ts` also gain every message and
  enum ADR 0435 added to `app.proto` (`app.MenuBarView`, `MenuPanel`,
  `MenuAction`, `PanelAction`, `Confirm`, `MenuAttentionRow`,
  `MenuSessionRow`, `MenuDeviceRow`, `MenuHostNotice`, `RightOption`,
  `AllowForm`, `More`, and enums such as `Tone`, `ActionRole`,
  `DeskRightCode` and `MenuBarMode`), `Intent` fields 372 and 373
  (`menuPanel`, `menuAction`) and `ViewModel` field 372 (`menuBar`). With
  `git diff --histogram` the change is +5723/-12, the 12 being the changed
  oneof field lists. Once this merges, ADR 0435's "HarmonyOS protos are not
  regenerated" no longer holds; a HarmonyOS core that decodes `menuBar`
  still draws nothing for it.
- `scripts/check-adr.sh origin/main`, `python3 scripts/check-public-content.py`,
  `python3 scripts/check-i18n.py`, `(cd src/muster && python3
  scripts/check-layers.py)`: pass.

### For the coordinator

- C: `cargo fmt --all --check`; `cargo clippy --workspace --tests` and
  `cargo clippy -p musterd -p muster-platform` with `RUSTFLAGS='-D warnings'`.
  Both fail today on the unchanged files named above.
- R: `cargo test -p muster-monitors -p muster-platform -p musterd`, including
  the existing `blackout::tests`, which now passes `None` for the monitors.
  Also the Locked Use and handler tests, which run with no monitors actor.
  Then `cargo build --workspace && cargo test --workspace --no-fail-fast`.
  The DC 4, DC 5 and DC 7 ports need a macOS host with a display online;
  elsewhere they skip.
- G: the pinned generator's `git diff --exit-code` on `Generated/`, then
  `cargo build -p muster-ffi` and `swift test`.
- X+ios, since the generated Swift changed; L+apple+swift. The Linux job is
  the first non-macOS build of `musterd::monitors` (dead code allowed
  there), and it runs its tests.
- The HarmonyOS module now carries ADR 0435's `app.proto` additions (above).
  If they should wait, regenerate it at merge instead; merge order between
  ADR 0435 and this slice no longer matters for it, since both are in this
  base.
- `docs/third-party/flowbar-MIT.txt` is the coordinator's (desk-plan §0.3),
  so this slice leaves it as the base has it. Its S12 lines should name
  what the ported headers cite: under `Displays/DeskBrightness.swift`,
  `S12 muster-platform macos/monitors_helper.rs` (a software level as a
  scale of the live transfer table); under `Displays/DDC.swift`, `S12
  Monitors.m` (finding a display's IOAVService by its EDID identity) and
  `S12 monitors_helper.rs` (a DDC read tried twice, 60 ms apart); under
  `Displays/DisplayController.swift`, `S12 Monitors.m` (enumeration with
  NSScreen names and the reconfiguration callback); under
  `Displays/DisplayModel.swift`, `S12 Monitors.m` (each display's name,
  sizes, refresh rate and physical size); under `PrivateSymbols.swift`, `S12
  Monitors.m` (DisplayServices and IOAVService symbol lookup with
  fallback); and `DisplayControllerTests.swift` maps to S1 and S12
  (`muster-platform tests/monitors_helper.rs`).
- Phone builds: `musterd::monitors` is not cfg'd out there (see the
  departures).

### Not shown by the tests

- Private symbol availability (DisplayServices, `IOAVService`) on the
  owner's macOS, and the registry-only DDC lookup finding the same displays
  that opening a channel did.
- DDC on real monitors, and real I2C hangs.
- ColorSync, Night Shift and True Tone interaction with gamma
  (desk-and-displays §14 items 6 and 7).
- Real helper timing: whether a 1 s ping with a 2 s deadline is quiet enough
  while DisplayServices or the display configuration holds the main thread.
- What the real Locked Use cover sees when the helper exits 300 ms before it:
  the order is tested only against the fake.
- The privacy cover ordering and its serialized requests: compiled, not run
  against a daemon.
- cfprefsd delivering Flowbar's change to another process within 5 s.

### Device acceptance (owner; Mac-A built-in, Mac-B DDC and non-DDC): pending

- M1, M2, M3 and M5 of desk-and-displays §13. For M2, compare musterd's log
  (`musterd::monitors::ddc`, or `muster debug monitors-ddc-log`) with the
  helper's records.
- With Flowbar running and its brightness sync on, the status carries
  `flowbar_brightness_sync` and no stored level is put back; with it off,
  the flag clears within 5 s and a dim in effect goes back.
