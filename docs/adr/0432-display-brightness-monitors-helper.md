# ADR 0432: Control display brightness through the monitors helper

- Date: 2026-12-09
- Status: Proposed; source and narrow checks only, coordinator checks and device acceptance pending
- Related: slice S12 of the desk and displays design
  ([desk-and-displays](../architecture/desk-and-displays.md) §4.4, §7, §10;
  [desk-plan](../architecture/desk-plan.md) S12); umbrella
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
  the DisplayServices and gamma calls.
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
Desktop on macOS. Elsewhere the OS-free actor is built only for its tests,
and its `mod` allows dead code there.

- **Supervision** (`monitors/helper.rs`). Every 1 s musterd pings the
  helper's main thread. The deadline is 2 s, or 10 s while a display
  configuration request runs (`configuring`, for S14). A missed echo SIGKILLs
  the helper and takes the crash path:
  - `Controller::helper_lost`: a DDC request in flight, the controller's or a
    run's, counts as a breaker failure (`Deadline`) and is not replayed;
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
    `gamma_written`.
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
  - `muster device debug monitors-ddc-log` prints the ring.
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
    (`Controller::drop_reapplies`), dims are not put back, and pending
    restores wait. What a person asks for is still written.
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
  Use and blackout).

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
- Covers take up to 2 s longer to rise while the helper exits; the wait is
  bounded and the cover rises either way.
- Every listening Desktop musterd on macOS starts `muster-panel --monitors`
  and reads Flowbar's preferences every 5 s.
- There is no UI yet. The Displays section and the menu bar consume
  `MonitorsStatus` in later slices.

## Verification

### Run by the slice author (2026-12-09, this Mac, serial under the build lock)

- Before the checks, `cargo clean -p muster-monitors -p muster-proto -p
  muster-platform -p musterd -p muster-app-core -p muster-i18n`. Then `cargo
  check -p muster-monitors -p muster-platform -p musterd --tests`: clean.
- `cargo clippy --no-deps -p muster-monitors -p muster-platform -p musterd
  -p muster-app-core --tests -- -D warnings` (clippy 0.1.98): no finding in
  a changed file. Findings already in unchanged files stop the musterd and
  app-core test targets: `musterd/src/build_info.rs:37`,
  `musterd/src/locked_use/mod.rs:87`, `musterd/src/desktop_session/host.rs:420`,
  `musterd/src/service_access.rs:151` and `:152`, `musterd/src/desktop_tasks.rs:120` and
  `muster-app-core/src/desktop_startup.rs:511`. Without `--no-deps`,
  `muster-agent/src/service/projection.rs:240` stops the build first.
- `cargo test -p musterd --lib monitors::`: 9 passed, eight runs in a row
  after the last change.
  The actor tests run on tokio's paused clock against an in-process fake
  helper:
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
  - `ddc_transaction_log_records_every_request`: a refresh read, a write and
    a failed write are each logged in order, with both clocks, the
    generation, the cause and the result.
  - `flowbar_brightness_sync_shows_conflict`: with the sync on, the status
    carries the conflict and a stored software level is not put back. A
    person's level is still written. Turning the sync off clears the flag.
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
- `cargo test -p muster-monitors dropped_reapplies`,
  `cargo test -p muster-platform --lib macos::flowbar` (reads Calculator's
  bundle identifier and this Mac's Flowbar preference without asserting
  it), and `cargo test -p muster-app-core --lib monitors::`: each 1 passed.
- `rustfmt --edition 2024` on the changed Rust files. `cargo fmt --check`
  still reports `muster-app-core/src/update/tests.rs`,
  `musterd/examples/local-dev.rs` and
  `musterd/src/desktop_session/occupancy.rs`. None is changed here, so they
  were not reformatted.
- Swift: `src/native/apple/MusterApp/scripts/gen-protos.sh` with the pinned
  `protoc-gen-swift` 1.38.1. Only `muster.pb.swift` changed. Then
  `swift build --target MusterCore`: complete.
- HarmonyOS: `src/native/harmonyos/muster/scripts/gen-protos.sh` with the
  cached protobufjs-cli 1.3.3 (offline). `git diff --histogram` shows only
  additions for the new messages, plus the changed oneof field lists.
- `scripts/check-adr.sh origin/main`, `python3 scripts/check-public-content.py`,
  `python3 scripts/check-i18n.py`, `(cd src/muster && python3
  scripts/check-layers.py)`: pass.

### Coordinator checks still to run

- C: `cargo fmt --all --check`; `cargo clippy --workspace --tests` and
  `cargo clippy -p musterd -p muster-platform` with `RUSTFLAGS='-D warnings'`.
- R: `cargo test -p muster-monitors -p muster-platform -p musterd`, including
  the existing `blackout::tests`, which now passes `None` for the monitors.
  Also the Locked Use and handler tests, which run with no monitors actor.
  Then `cargo build --workspace && cargo test --workspace --no-fail-fast`.
- G: the pinned generator's `git diff --exit-code` on `Generated/`, then
  `cargo build -p muster-ffi` and `swift test`.
- X+ios, since the generated Swift changed; L+apple+swift. The Linux job is
  the first non-macOS build of `musterd::monitors` (dead code allowed
  there), and it runs its tests.

### Not shown by the tests

- Real helper timing: whether a 1 s ping with a 2 s deadline is quiet enough
  while DisplayServices or the display configuration holds the main thread.
- What the real Locked Use cover sees when the helper exits 300 ms before it:
  the order is tested only against the fake.
- cfprefsd delivering Flowbar's change to another process within 5 s.

### Device acceptance (owner; Mac-A built-in, Mac-B DDC and non-DDC): pending

- M1, M2, M3 and M5 of desk-and-displays §13. For M2, compare musterd's log
  (`musterd::monitors::ddc`, or `muster device debug monitors-ddc-log`) with
  the helper's records.
- With Flowbar running and its brightness sync on, the status carries
  `flowbar_brightness_sync` and no stored level is put back; with it off,
  the flag clears within 5 s.
