# ADR 0434: Disconnect and reconnect displays through the monitors helper

- Date: 2026-12-09
- Status: Proposed; source and narrow checks only, coordinator checks and device acceptance pending
- Related: slice S14 of the desk and displays design
  ([desk-and-displays](../architecture/desk-and-displays.md) §4.4, §7.1,
  §7.6, §7.7, §7.8, §11 (DD 1, DD 7, DD 8), §13 (M6);
  [desk-plan](../architecture/desk-plan.md) S14);
  [ADR 0432](0432-display-brightness-monitors-helper.md) (the monitors
  helper, its supervision and the actor this slice extends);
  [ADR 0421](0421-desk-displays-and-menu-bar-design.md) (the pure
  `muster-monitors::disconnect` module);
  [ADR 0223](0223-locked-use-blackens-displays-with-a-gamma-table.md) (the
  covers no display change may come under); menu-bar-ui §4.9 (the Disconnect
  confirmation, the disabled last display and the reconnect failure, drawn
  in a later slice).

## Context

Flowbar can take a display out of the window server's layout as if its
cable were pulled, and put it back. Muster takes this over from Flowbar.
The call is private CoreGraphics API, it runs inside a display configuration
transaction, and it can leave a Mac with no display if the last active one
is removed. Flowbar keys its list of disconnected displays by display ID,
but a disconnected display may no longer resolve from UUID to ID, and IDs
are reused (desk-and-displays §7.1). Flowbar also checks the last-display
guard against a list it read earlier, so a display that went inactive in
between does not count.

ADR 0432 already runs every display call in `muster-panel --monitors`, a
helper musterd can kill, and allows its main thread 10 s per ping while a
display configuration runs. `muster-monitors::disconnect` (ADR 0421) already
holds the guard and the keep / mark gone / forget bookkeeping.

## Decision

### The helper makes the call, after its own guard

- `Monitors.m` looks up `CGSConfigureDisplayEnabled` with
  `dlsym(RTLD_DEFAULT, …)` when it loads its symbols.
  `muster_monitors_configure` begins a display configuration, enables or
  disables the display, cancels the transaction if that fails, and
  completes it with `kCGConfigureForSession`, so a logout or a restart
  brings every display back. It returns the `CGError` and the step that
  failed. New adapters read the active list, map an ID to its UUID, and
  resolve a UUID whether or not its display is online. `Monitors.m` decides
  nothing.
- `muster-platform::monitors_wire` gains `Op::Configure(Configuration)`.
  `Configuration` carries `uuid`, `enabled`, `last_id` (the ID the display
  had when it was disconnected) and `gone` (the UUIDs musterd has already
  disconnected). The answer is `Configured { display }`,
  `NotConfigured { step, error }`, or `Refused` with `LastDisplay`,
  `UnknownDisplay` or `NoControl`. `Event::Ready` gains `configuration`
  (whether the symbol was found), and `PROTOCOL` becomes 2. The ping
  deadline for the request is `CONFIGURATION_PING_DEADLINE` (10 s).
  `configured()` turns an answer into `Result<u32, ConfigureError>`.
  `ConfigureError::may_have_changed` is true when the completion step
  failed or no answer came, and false for a refusal or an earlier step.
- `monitors_helper::configure` runs on the main thread in one turn, so
  nothing else the helper does comes between the check and the call:
  - Without the symbol: `Refused(NoControl)`.
  - A disconnect resolves the online display by UUID. It then reads the
    active list now and maps each ID to its UUID; an active display with no
    UUID still counts as staying. It calls
    `muster_monitors::disconnect::guard`, which counts the displays in
    `gone` as already away. If nothing would stay, the answer is
    `Refused(LastDisplay)` and no call is made.
  - A reconnect resolves the display by UUID. If the UUID does not resolve,
    it uses `last_id`, unless another display has that ID now
    (`disconnect::reconnect_id`). A display that is already active gets no
    call and is answered `Configured`.
- `muster-monitors::disconnect` gains `guard` (the active list less `gone`,
  then `check`) and `reconnect_id`. Both are pure additions.

### musterd keeps the list and serializes the calls

- **kv `monitors.disconnected`**: `disconnect::encode` of the
  `Disconnected` entries (UUID, last ID as a hint, name, built-in,
  `seen_gone`). It is read entry by entry, as `monitors.desired` is, and
  written only by the monitors actor (§7.8).
- **`disconnect` (a UUID).** It is queued and answered later. Nothing is
  sent while a cover is up (`Conflict`, ADR 0223), without a running helper
  (`Unavailable`), or before the first display list. Configurations run one
  at a time. When its turn comes, musterd checks:
  - the helper found the call (`Unavailable` otherwise);
  - the display is listed (`NotFound`) and not disconnected already
    (`Conflict`);
  - another display stays active, by `disconnect::check` against the
    active listed displays less the disconnected ones (`Conflict`, with no
    helper call).

  It then **records the entry before asking the helper**. The request
  carries `last_id` and every other disconnected UUID as `gone`.
- **`connect` (a UUID in the list).** It is sent with the entry's last ID.
  `NotFound` if the UUID is not listed.
- **While a configuration runs**, `configuring` is set before the request
  is sent and cleared when it is answered. The supervisor allows 10 s per
  echo in the meantime. The supervisor now reads `configuring` again when
  an echo is missed, so a ping sent just before the configuration started
  is not cut off at 2 s.
- **The answer**:
  - A disconnect that succeeded updates the entry's last ID. A reconnect
    that succeeded drops the entry. Both answer after the next display list.
  - A refusal, or a failure at the begin or enable step, removes the
    disconnect's entry. The display is unchanged.
  - A failure at the completion step, or no answer (the helper was killed
    or died), keeps the entry, because the display may be gone and must
    stay reconnectable. The answer is `UnknownOutcome`.
  - A failed reconnect keeps the entry for Try Again or Forget
    (menu-bar-ui §4.9).
  - Errors map as follows: `LastDisplay` to `Conflict`, `UnknownDisplay`
    to `NotFound`, `NoControl` and other failures to `Unavailable`. The
    text is a daemon diagnostic; app-core renders what people see.
- **`forget` (a UUID in the list).** It drops the entry only, with no
  display call, and answers after the next list. It is `Busy` while a
  configuration for that UUID is queued or running, and `NotFound` if the
  UUID is not listed.
- **Every list** reconciles the stored list against the active UUIDs:
  keep, mark gone, or forget a display that came back (Flowbar tests 4–6).
  It saves the list if it changed. Disconnected displays are then left out
  before the inventory is replaced, so they are not panels, not
  controlled, and not restored while away. A display that comes back
  appears like a new display.
- **The status.** `MonitorsStatus.disconnected` lists the entries (UUID,
  name, built-in). Each panel's `disconnect` says whether Disconnect is
  allowed, would remove the last display, or is unavailable.
- **Helper loss.** Queued configurations fail `Unavailable`. A
  configuration in flight ends with its call (`UnknownOutcome`, entry
  kept).

### Protocol (local owner only)

| Message | Field | Number |
|---|---|---|
| `MonitorsRequest.op` | `string disconnect` | 8 |
| `MonitorsRequest.op` | `string connect` | 9 |
| `MonitorsRequest.op` | `string forget` | 10 |
| `MonitorsStatus` | `repeated MonitorPanel disconnected` | 2 |
| `MonitorPanel` | `MonitorDisconnect disconnect` | 23 |
| enum `MonitorDisconnect` | `UNAVAILABLE` 0, `ALLOWED` 1, `LAST_DISPLAY` 2 | |

8, 9, 10 and `MonitorsStatus` 2 are the numbers in desk-and-displays §4.4.
`MonitorsRequest` 4–7 and `MonitorsStatus` 4 stay with S13 (ADR 0433). On
2026-12-09, `origin/main` had no `Monitor*` message. Every local branch that
had them (`desk-s8-desk-service-0428`, `desk-s12-monitors-helper-0432`,
`desk-wave2-integration`, `integration-2026-12-09e` and this one before the
change) used `MonitorsRequest` 1–3 and 11–13, `MonitorsStatus` 1, 3, 5 and 6,
and `MonitorPanel` 1–22, with no `MonitorDisconnect` name. The three
operations are `Access::LocalOnly` through the existing `Req::Monitors`
rule (§7.7).

### Departures from the plan's wording

- `MonitorPanel.disconnect` (23) and `enum MonitorDisconnect` are new. The
  §4.4 sketch has no field for whether a display may be disconnected, and
  menu-bar-ui §4.9 needs it to draw the last display's disabled Disconnect.
- The helper protocol is version 2. musterd and the helper ship in one
  bundle, and a mismatch already refuses to start.
- §7.6 has the helper re-read the active list. It also receives `gone`,
  because a display disconnected moments ago can still be listed active
  (Flowbar test 4). Two disconnects in a row would otherwise both pass.
- The entry is recorded before the call, and removed only when the display
  is known unchanged. The plan does not say when.
- A reconnect falls back to the last ID only when no other display has that
  ID now. A display that is already active gets no call.
- No configuration runs under a cover (ADR 0223). The plan does not mention
  covers for S14.
- The plan lists `muster-platform/src/bin/muster-panel.rs`. It already
  dispatches `--monitors` to `monitors_helper::run`, so it is unchanged.
- The supervisor's re-read of `configuring` changes ADR 0432's `watch`.

## Alternatives

- **Check the last display only in musterd.** A display can go inactive
  between musterd's list and the call, and Flowbar's guard had this gap.
  Rejected; §7.6 asks for the re-read in the helper.
- **Key the list by display ID, as Flowbar does.** A disconnected display
  may not resolve, and IDs are reused. Rejected for UUID plus a last-ID
  hint (§7.1).
- **`kCGConfigurePermanently`.** A mistake would outlive logout and reboot
  and could leave the Mac with no display. Rejected for `.forSession`.
- **Record the entry only after the call succeeds.** A helper killed during
  the call would leave a display away with nothing to reconnect it from.
  Rejected.
- **Run configurations in parallel or alongside other display calls.** Each
  guard must see the previous result. Rejected for one at a time, on the
  helper's main thread.

## Consequences

- A display can be disconnected and reconnected locally. The list survives
  a musterd restart, and a logout or reboot brings every display back.
- The last active display cannot be removed: musterd refuses first, and
  the helper refuses again against the active list it reads just before
  the call.
- If musterd never lists a display as gone after disconnecting it (it
  stopped between the call and the next read, or the outcome was unknown
  and nothing happened), a display that is active again stays listed as
  disconnected. Reconnect then answers without a call and drops the entry,
  and Forget drops it too.
- While a configuration runs, the helper's main thread answers no ping for
  up to 10 s. Brightness requests wait behind it.
- No UI or CLI yet. The Displays section and the menu bar draw
  `disconnected` and `disconnect` in S16 and S17.

## Verification

### Run by the slice author (2026-12-09 to 2026-12-10, this Mac, macOS 27.2.1)

Cargo, clang and Swift commands ran under `/usr/bin/lockf -k
/tmp/muster-local-build.lock`, with one exception: the first `xcrun clang
-fsyntax-only` of `Monitors.m` ran without the lock (exit 0) and was
repeated under it (below).

- Before the checks and again before the tests, `cargo clean -p
  muster-monitors -p muster-platform -p muster-proto -p musterd`. Then
  `cargo check -p muster-monitors -p muster-platform -p musterd --tests`:
  clean, no warnings.
- `cargo clippy -p muster-monitors -p muster-platform -p musterd --tests
  --no-deps -- -D warnings`: no finding in a changed file. Without
  `--no-deps`, `muster-agent/src/service/projection.rs:240` stops the build
  first. With it, findings in unchanged files stop `musterd`:
  `build_info.rs:37`, `desktop_session/host.rs:420`,
  `service_access.rs:151` and `:152`, `desktop_tasks.rs:120`. ADR 0432
  records the same findings.
- `rustfmt --edition 2024` on the changed Rust files only.
- `xcrun clang -fsyntax-only -mmacosx-version-min=14.0 -fobjc-arc
  src/native/apple/MusterMacShim/Sources/Display/Monitors.m`: exit 0, both
  runs.
- After the last edits (comments and license headers only), `cargo clean
  -p` of the same four crates and `cargo check` again: clean.
- New and changed tests, by exact name:
  - `cargo test -p muster-monitors --lib`:
    `disconnect::tests::guard_counts_displays_disconnected_here_as_gone`
    and `reconnect_tries_the_uuid_then_the_last_id`. 2 passed.
  - `cargo test -p muster-platform --lib`, 8 passed:
    - `monitors_wire::tests::requests_round_trip_one_per_line` (changed),
      `configurations_get_their_own_deadline_and_typed_answers` (new) and
      `replies_and_events_decode_from_one_line` (changed);
    - `macos::monitors_helper::tests::the_guard_rereads_the_active_list_before_the_call`,
      `a_reconnect_finds_the_display_by_uuid_then_by_its_last_id` and
      `a_missing_or_failing_configuration_call_is_reported`, all against a
      fake `Configurator`, so no display was touched;
    - `macos::monitors_client::tests::replies_are_matched_to_their_calls`
      and
      `a_stuck_main_thread_misses_the_ping_and_a_dead_helper_ends_every_call`,
      whose stand-in helper now says protocol 2.
  - DD 1, `cargo test -p muster-platform --test monitors_helper --
    --exact --nocapture monitors_helper::configuration_symbol_resolves`:
    1 passed, with no skip line, so it ran against this Mac's displays. It
    spawned the built `muster-panel --monitors`, which reported
    `configuration: true` (`CGSConfigureDisplayEnabled` resolves on macOS
    27.2.1). It then sent one disconnect and one reconnect for a UUID no
    display has (`last_id` 0, every listed display named in `gone`). Both
    were answered `Refused(UnknownDisplay)` before any display call.
  - `cargo test -p musterd --lib`, 8 passed, on tokio's paused clock
    against the in-process fake helper, whose configuration only flips its
    own `active` flag:
    - DD 7, `monitors::tests::disconnected_list_persists_by_uuid`. A
      stored entry whose last ID now belongs to a live display: that
      display stays a panel, and the entry is listed and marked seen gone.
      The entry survives a restart on the same store. Forget clears the
      status and the store with no helper call, and a second Forget is
      `NotFound`.
    - `disconnect_refused_for_the_last_active_display`: the panel says
      `LAST_DISPLAY`, and an online display that is not active does not
      count. The disconnect is `Conflict` with no helper call and nothing
      stored. Unknown and unlisted UUIDs are `NotFound`.
    - `disconnect_and_reconnect_round_trip`: the entry is stored before the
      helper is asked. A configuration holding the main thread for 6 s does
      not get the helper killed. The display moves from `panels` to
      `disconnected`. The next disconnect sends the first as `gone`, and the
      one display left is `LAST_DISPLAY` and refused. A reconnect sends the
      last ID and brings the panel back.
    - `the_helpers_refusal_undoes_the_record`: the helper's
      `LastDisplay` is `Conflict`, and the entry is removed.
    - `a_configuration_past_its_deadline_keeps_the_display_listed`: a
      configuration held past 10 s gets the helper killed within the
      deadline window. The answer is `UnknownOutcome` and the entry is
      kept. After the restart the display is still listed as disconnected,
      a second disconnect is `Conflict`, and Forget makes it a panel again.
    - `a_failed_reconnect_keeps_the_display_listed` and
      `no_configuration_call_means_no_disconnect`.
    - `monitors::record::tests::records_round_trip_and_default_to_asking`
      (changed: an empty store has no disconnected displays).
- Swift: `src/native/apple/MusterApp/scripts/gen-protos.sh` with the pinned
  `protoc-gen-swift` 1.38.1 changed only `muster.pb.swift`. Then `swift
  build --target MusterCore`: complete.
- HarmonyOS: `src/native/harmonyos/muster/scripts/gen-protos.sh` with the
  cached protobufjs-cli 1.3.3, offline. `muster.js` and `muster.d.ts`
  gained only this slice's fields and enum (+135/-3).
- `scripts/check-adr.sh origin/main`, `python3 scripts/check-public-content.py`,
  `python3 scripts/check-i18n.py`, `(cd src/muster && python3
  scripts/check-layers.py)`: pass.

### For the coordinator

- C: `cargo fmt --all --check`; `cargo clippy --workspace --tests`. Both
  fail today on the unchanged files named above.
- R: `cargo test -p muster-monitors -p muster-platform -p musterd`. The
  existing `monitors::` tests run against the changed fake helper: its
  display list is now behind a mutex and its ping waits for a held
  configuration. This slice ran only its new and changed tests.
- G: the pinned generator's `git diff --exit-code` on `Generated/`, then
  `cargo build -p muster-ffi` and `swift test`. X+ios, since the generated
  Swift changed; L+apple+swift.
- Re-check the field numbers above on `origin/main` and every branch
  before merging, S13 (ADR 0433) in particular.
- `docs/third-party/flowbar-MIT.txt` belongs to the coordinator, so this
  slice leaves it as the base has it. Its S14 lines should name what the
  ported headers cite. Under `Displays/DisplayController.swift`, replace
  `S14 Monitors.m and musterd monitors/: disconnect and reconnect` with
  `S14 muster-platform macos/monitors_helper.rs` (the active list read
  again just before a disconnect, and the call made only when another
  display stays) and `S14 musterd monitors/mod.rs` (a disconnected display
  left out of the display list and reconciled on every refresh, and dropped
  once its reconnect succeeds). The `DisplayConfigurator.swift` line
  (`S14 Monitors.m`) is right. `DisplayDisconnectTests.swift` maps to S1
  and S14 (`muster-platform tests/monitors_helper.rs` and
  `macos/monitors_helper.rs`, `musterd monitors/tests.rs`).

### Not shown by the tests

- Whether `CGSConfigureDisplayEnabled` with this signature actually
  disconnects and reconnects a display on current macOS. Only its presence
  was checked.
- Behaviour across logout and reboot: whether `kCGConfigureForSession`
  brings every display back.
- Whether a disconnected display stays online or resolves by UUID, which
  decides whether the last-ID fallback is used. How long the call holds the
  main thread, against the 10 s deadline.
- The reconfiguration callback, list and brightness of a display that
  really goes and comes back.

### Device acceptance (owner; Mac-A with one external display): pending

- M6 of desk-and-displays §13, which is also DD 8
  (`aRealDisplayDisconnectsAndComesBack`):
  - disconnect and reconnect an external display;
  - the last active display is refused;
  - the list survives a musterd restart and a logout;
  - a reboot brings the display back.
