# ADR 0434: Disconnect and reconnect displays through the monitors helper

- Date: 2026-12-09
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; source and narrow checks only, coordinator checks and device acceptance pending)
- Domain: desk
- Related: slice S14 of the desk and displays design
  ([desk-and-displays](../../architecture/desk-and-displays.md) §4.4, §7.1,
  §7.3, §7.6, §7.7, §7.8, §11 (DD 1, DD 7, DD 8), §13 (M2, M6);
  [desk-plan](../../architecture/desk-plan.md) S14);
  [ADR 0432](0432-display-brightness-monitors-helper.md) (the monitors
  helper, its supervision and the actor this slice extends);
  [ADR 0421](0421-desk-displays-and-menu-bar-design.md) (the pure
  `muster-monitors::disconnect` and `quiet` modules);
  [ADR 0223](0223-locked-use-blackens-displays-with-a-gamma-table.md) (the
  covers no display change may come under, and the DDC link resets behind
  the quiet rules); menu-bar-ui §4.9 (the Disconnect confirmation, the
  disabled last display and the reconnect failure, drawn in a later slice).

## Context

Flowbar can take a display out of the window server's layout as if its
cable were pulled, and put it back. Muster takes this over from Flowbar.
The call is private CoreGraphics API, it runs inside a display configuration
transaction, and it can leave a Mac with no display if the last active one
is removed.

Flowbar re-reads the active display list immediately before the call and
refuses when no other display would stay. Two gaps remain. First, a display
it disconnected moments ago can still be listed active, and Flowbar counts
it as staying, so two disconnects in a row can both pass. Second, Flowbar
keys its list of disconnected displays by display ID, but a disconnected
display may no longer resolve from UUID to ID, and IDs are reused
(desk-and-displays §7.1). Flowbar also records a display only after the
call succeeds, and drops it as soon as a reconnect call succeeds.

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
  had when it was disconnected) and `gone` (UUIDs of displays musterd has
  already disconnected). The answer is `Configured { display }`,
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
    active display IDs now, and finds the IDs of the `gone` displays in two
    ways: what each UUID resolves to, and every active display whose UUID
    matches one, ignoring case as the system's UUID parsing does.
    `muster_monitors::disconnect::guard` compares IDs, the handle the call
    takes: the call is made only if an active display other than the one
    being removed, and not gone, stays. So the display being removed never
    counts as staying, whatever case its UUID was sent in and whether or
    not its UUID can be read. An active display with no readable UUID still
    stays. If nothing would stay, the answer is `Refused(LastDisplay)` and
    no call is made.
  - A reconnect resolves the display by UUID. If the UUID does not resolve,
    it uses `last_id`, unless another display has that ID now
    (`disconnect::reconnect_id`). A display that is already active gets no
    call and is answered `Configured`.
- `muster-monitors::disconnect` gains `guard` (by display ID, as above) and
  `reconnect_id`. Both are pure additions.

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
  carries `last_id` and, as `gone`, the other disconnected displays that the
  latest display list showed. Only those can still be listed active without
  having come back: a remembered display the list did not show was away, so
  if the helper finds it active it is back and does stay. This keeps `gone`
  within the helper's limit (`MAX_DISPLAYS`, 32) however many displays are
  remembered.
- **`connect` (a UUID in the list).** It is sent with the entry's last ID.
  `NotFound` if the UUID is not listed.
- **DDC pauses for a configuration Muster issues** (§7.3). A Muster-issued
  lock pauses DDC from before it is issued, not from its callback, and a
  Muster-issued reconfiguration now does the same. From the moment a
  configuration is queued until the last one is answered, `quiet` holds
  `Pause::Reconfiguring` (`Signal::Configuring`): no DDC request goes out,
  a level asked for meanwhile is `Deferred`, and no level is reapplied. A
  configuration is sent only once no DDC request to the helper is
  unanswered, so no I2C transaction runs during the display configuration.
  When the last one ends, DDC and reapplies wait the 3 s settle, as after
  any reconfiguration.
- **While a configuration runs**, `configuring` is set before the request
  is sent and cleared when it is answered. The supervisor allows 10 s per
  echo in the meantime. The supervisor now reads `configuring` again when
  an echo is missed, so a ping sent just before the configuration started
  is not cut off at 2 s.
- **The answer**:
  - A disconnect that succeeded updates the entry's last ID.
  - A reconnect that succeeded does not drop the entry by itself, because
    the call succeeding does not prove the display came back (it may have
    gone by an ID the system no longer gives it). The entry is marked seen
    gone and gets the ID the call used. The next list drops it if it shows
    the display active (Flowbar test 6), and keeps it listed for Try Again
    or Forget if not.
  - Both answer after the next display list, with the status it gives. A
    reconnect answered while `disconnected` still lists the display did not
    bring it back yet; S16 decides how app-core shows that (menu-bar-ui
    §4.9, `RECONNECT_FAILED`).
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
  It saves the list if it changed, and records which UUIDs the list showed.
  Disconnected displays are then left out before the inventory is replaced,
  so they are not panels, not controlled, and not restored while away. A
  display that comes back appears like a new display.
- **The status.** `MonitorsStatus.disconnected` lists the entries (UUID,
  name, built-in). Each panel's `disconnect` says whether Disconnect is
  allowed, would remove the last display, or is unavailable.
- **Helper loss.** Queued configurations fail `Unavailable` and are never
  sent, not to the restarted helper either. A configuration in flight ends
  with its call (`UnknownOutcome`, entry kept).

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
  The helper's guard compares display IDs, not UUID text.
- The entry is recorded before the call, and removed only when the display
  is known unchanged. The plan does not say when.
- A reconnect falls back to the last ID only when no other display has that
  ID now. A display that is already active gets no call. A reconnect that
  succeeded drops the entry only once a list shows the display active,
  where Flowbar drops it at once.
- No configuration runs under a cover (ADR 0223). The plan does not mention
  covers for S14.
- §7.3 does not name a Muster-issued display configuration among the DDC
  pauses. This slice adds it, by analogy with a Muster-issued lock, and
  changes `muster-monitors::quiet` (ADR 0421, ADR 0432): `Signal::Configuring`
  and `Pause::Reconfiguring` are new, and `Quiet::settled` and
  `settles_at` also wait for a configuration.
- The plan lists `muster-platform/src/bin/muster-panel.rs`. It already
  dispatches `--monitors` to `monitors_helper::run`, so it is unchanged.
- The supervisor's re-read of `configuring` changes ADR 0432's `watch`.
- **M6 and logout.** desk-and-displays §13 (M6) and desk-plan §3.2 say the
  disconnected list survives a logout. With `.forSession` scope a logout
  brings every display back, so the first list after login shows the
  display active and drops its entry (Flowbar test 6). The expected result
  is therefore that the display is back and no longer listed (Device
  acceptance below). The coordinator should bring the M6 wording in those
  two documents in line.

## Alternatives

- **Check the last display only in musterd.** musterd's list can be out of
  date by the time the helper runs the call: another display may have gone
  inactive in between. Rejected; §7.6 asks for the re-read in the helper.
- **Compare UUID text in the helper's guard.** The system parses UUIDs
  without regard to case, and an active display may have no readable UUID,
  so the display being removed could pass for one that stays. Rejected for
  display IDs, the handle the call takes.
- **Key the list by display ID, as Flowbar does.** A disconnected display
  may not resolve, and IDs are reused. Rejected for UUID plus a last-ID
  hint (§7.1).
- **`kCGConfigurePermanently`.** A mistake would outlive logout and reboot
  and could leave the Mac with no display. Rejected for `.forSession`.
- **Record the entry only after the call succeeds.** A helper killed during
  the call would leave a display away with nothing to reconnect it from.
  Rejected.
- **Drop the entry as soon as a reconnect call succeeds, as Flowbar does.**
  A display that did not come back would no longer be listed, with nothing
  to reconnect it from until logout. Rejected; the next list decides.
- **Send every remembered display as `gone`.** The list grows with displays
  unplugged while disconnected, and past 32 entries the helper refuses
  every disconnect. Rejected for the displays the latest list showed.
- **Run configurations in parallel or alongside other display calls.** Each
  guard must see the previous result, and DDC must not run during a
  reconfiguration. Rejected for one at a time, on the helper's main thread,
  after any DDC request in flight is answered.

## Consequences

- A display can be disconnected and reconnected locally. While a display
  is away, the list survives a musterd restart. A logout or reboot brings
  every display back, and the first list after it drops their entries.
- The last active display cannot be removed: musterd refuses first, and
  the helper refuses again against the active list it reads just before
  the call.
- The guard holds at the moment of the call only. If the displays that
  stayed go away later (an external display unplugged after the built-in
  one was disconnected, or a lid closed), nothing in Muster reconnects the
  disconnected display. Disconnect and reconnect are local only, and with
  no display there is no menu bar to reconnect from. A logout brings it
  back. Whether the window server turns a display on again by itself in
  that case is not known (device step M6 below). An automatic recovery is
  an open decision for the owner (below).
- If musterd never lists a display as gone after disconnecting it (it
  stopped between the call and the next read, or the outcome was unknown
  and nothing happened), a display that is active again stays listed as
  disconnected. Reconnect then makes no call and marks the entry seen gone,
  and the list read before the answer drops it. Forget drops it too.
- A display unplugged while disconnected stays listed until Forget. The
  list may grow, but the disconnect request does not.
- While a configuration waits or runs, and for 3 s after, no DDC request
  goes out and no level is reapplied. A DDC request in flight delays the
  configuration until it is answered, within its own deadline.
- While a configuration runs, the helper's main thread answers no ping for
  up to 10 s. Brightness requests wait behind it.
- No UI or CLI yet. The Displays section and the menu bar draw
  `disconnected` and `disconnect` in S16 and S17.

## Open for the owner

- **Recovery when no display is left.** A possible rule: when a successful
  list shows no active display, no display or the system asleep, and the
  disconnected list is not empty, musterd reconnects the built-in entry
  first, else the newest. It is not implemented. It would change a display
  that nobody asked to change, and whether it is needed depends on what
  the window server does by itself (M6, last sub-step). Decide before S14
  merges, or record it as a follow-up.
  - 2026-12-10: the owner decided to recover automatically; implemented by
    [ADR 0448](0448-reconnect-a-display-when-none-is-left-active.md), with
    a stricter rule than the sketch above.

## Verification

### Run by the slice author (2026-12-09 to 2026-12-10, this Mac, macOS 27.2.1)

Cargo, clang and Swift commands ran under `/usr/bin/lockf -k
/tmp/muster-local-build.lock`, with one exception in the first round: the
first `xcrun clang -fsyntax-only` of `Monitors.m` ran without the lock
(exit 0) and was repeated under it.

First round (commit "Disconnect and reconnect displays through the
monitors helper"):

- `cargo clean -p muster-monitors -p muster-platform -p muster-proto -p
  musterd`, then `cargo check -p muster-monitors -p muster-platform -p
  musterd --tests`: clean, no warnings.
- `xcrun clang -fsyntax-only -mmacosx-version-min=14.0 -fobjc-arc
  src/native/apple/MusterMacShim/Sources/Display/Monitors.m`: exit 0.
- Swift: `src/native/apple/MusterApp/scripts/gen-protos.sh` with the pinned
  `protoc-gen-swift` 1.38.1 changed only `muster.pb.swift`. Then `swift
  build --target MusterCore`: complete.
- HarmonyOS: `src/native/harmonyos/muster/scripts/gen-protos.sh` with the
  cached protobufjs-cli 1.3.3, offline. `muster.js` and `muster.d.ts`
  gained only this slice's fields and enum (+135/-3).

Review round (commit "Address review findings"), after `cargo clean -p
muster-monitors -p muster-platform -p musterd` (no proto change in this
round):

- `cargo check -p muster-monitors -p muster-platform -p musterd --tests`:
  clean, no warnings.
- `cargo clippy -p muster-monitors -p muster-platform -p musterd --tests
  --no-deps -- -D warnings`: no finding in a changed file;
  `muster-monitors` and `muster-platform` are clean. Findings in unchanged
  files stop `musterd`: `build_info.rs:37`, `desktop_session/host.rs:420`,
  `service_access.rs:151` and `:152`, `desktop_tasks.rs:120`. Without
  `--no-deps`, `muster-agent/src/service/projection.rs:240` stops the build
  first. ADR 0432 records the same findings.
- `rustfmt --edition 2024 --check` on the changed Rust files only: clean.
  `cargo fmt --all --check` was not run.
- `xcrun clang -fsyntax-only` of `Monitors.m` (unchanged in this round):
  exit 0.
- Both `gen-protos.sh` scripts with the pinned generators: no change to the
  committed output. `swift build --target MusterCore`: complete.
- Tests of this slice, by exact name, all passed:
  - `cargo test -p muster-monitors --lib`, 3 passed:
    `disconnect::tests::guard_counts_displays_disconnected_here_as_gone`
    (changed to display IDs), `reconnect_tries_the_uuid_then_the_last_id`,
    and `quiet::tests::a_configuration_muster_asks_for_pauses_ddc_until_it_settles`
    (new).
  - `cargo test -p muster-platform --lib`, 6 passed:
    `monitors_wire::tests::requests_round_trip_one_per_line` (changed in
    the first round) and
    `configurations_get_their_own_deadline_and_typed_answers` (new in the
    first round; it also checks that a `Ready` without `configuration`
    still reads); `macos::monitors_helper::tests::the_guard_compares_display_ids_not_uuid_text`
    (new), `the_guard_rereads_the_active_list_before_the_call`,
    `a_reconnect_finds_the_display_by_uuid_then_by_its_last_id` and
    `a_missing_or_failing_configuration_call_is_reported`, all against a
    fake `Configurator` that, like the system, resolves a UUID in any case,
    so no display was touched.
  - In the first round only: `macos::monitors_client::tests::replies_are_matched_to_their_calls`
    and `a_stuck_main_thread_misses_the_ping_and_a_dead_helper_ends_every_call`,
    whose stand-in helper says protocol 2 (2 passed). That file did not
    change in the review round.
  - DD 1, `cargo test -p muster-platform --test monitors_helper --
    --exact --nocapture monitors_helper::configuration_symbol_resolves`:
    1 passed in both rounds, with no skip line, so it ran against this
    Mac's displays. It spawned the built `muster-panel --monitors`, which
    reported `configuration: true` (`CGSConfigureDisplayEnabled` resolves
    on macOS 27.2.1). It then sent one disconnect and one reconnect for a
    UUID no display has (`last_id` 0, every listed display named in
    `gone`). Both were answered `Refused(UnknownDisplay)` before any
    display call.
  - `cargo test -p musterd --lib`, 14 passed, on tokio's paused clock
    against the in-process fake helper, whose configuration only flips its
    own `active` flag and which, like the helper, refuses a request with
    more than 32 `gone` entries:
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
      last ID and, after the next list, the panel is back and the entry
      gone.
    - `the_helpers_refusal_undoes_the_record`: the helper's
      `LastDisplay` is `Conflict`, and the entry is removed.
    - `a_configuration_past_its_deadline_keeps_the_display_listed`: a
      configuration held past 10 s gets the helper killed within the
      deadline window. The answer is `UnknownOutcome` and the entry is
      kept. After the restart the display is still listed as disconnected,
      a second disconnect is `Conflict`, and Forget makes it a panel again.
    - `a_failed_reconnect_keeps_the_display_listed` and
      `no_configuration_call_means_no_disconnect`.
    - New in the review round:
      - `no_configuration_under_a_cover`: with the privacy cover up, a
        disconnect is `Conflict` and the helper is never asked.
      - `queued_disconnects_count_the_ones_before_as_gone`: three
        disconnects asked for together run one at a time. Forget is `Busy`
        for the one running and the one waiting. The first is answered
        while the fake still lists its display active, and the second is
        sent with the first as `gone`. The third would leave no display and
        is `Conflict` with no call.
      - `a_lost_helper_fails_the_configurations_waiting`: the helper is
        killed during a held configuration. That one is `UnknownOutcome`
        with its entry kept; the one waiting is `Unavailable` and is never
        sent to the restarted helper.
      - `a_completion_failure_keeps_the_display_listed`: `NotConfigured`
        at the completion step is `UnknownOutcome`, and the entry stays,
        not seen gone, after a list that still shows the display active.
      - `a_reconnect_stays_listed_until_a_list_shows_the_display`: a
        reconnect answered `Configured` while the display does not come
        back keeps the entry, seen gone; the first list that shows the
        display drops it and makes it a panel.
      - `many_remembered_displays_do_not_block_a_disconnect`: with 41
        remembered displays, a disconnect names as `gone` only the one the
        list showed, and goes through.
      - `a_configuration_pauses_ddc_until_it_settles`: a disconnect waits
        for a DDC write the helper has not answered. A DDC level asked for
        during the configuration is `Deferred` and is written only 3 s or
        more after the configuration ends.
    - With the reconnect bookkeeping and the DDC pause reverted on a
      scratch copy, `a_reconnect_stays_listed_until_a_list_shows_the_display`
      and `a_configuration_pauses_ddc_until_it_settles` failed; the copy
      was then discarded.
  - First round only: `monitors::record::tests::records_round_trip_and_default_to_asking`
    (changed: an empty store has no disconnected displays), 1 passed.
    `record.rs` did not change in the review round.
- `scripts/check-adr.sh origin/main`, `python3 scripts/check-public-content.py`,
  `python3 scripts/check-i18n.py`, `(cd src/muster && python3
  scripts/check-layers.py)`: pass.

### For the coordinator

- C, as desk-plan §0.5 defines it, with `RUSTFLAGS='-D warnings -C
  force-frame-pointers=yes'` on macOS: `cargo fmt --all --check`,
  `check-layers.py`, `cargo clippy --workspace --tests` and `cargo clippy
  -p musterd -p muster-platform`. Only clippy is known to fail, on the
  unchanged files named above. `cargo fmt --all --check` was not run here;
  formatting was checked on the changed files only, so a fmt failure is
  not expected baseline.
- R: `cargo test -p muster-monitors -p muster-platform -p musterd`. The
  existing `monitors::` tests (ADR 0432) run against the changed fake
  helper: its display list is behind a mutex, its ping waits for a held
  configuration, and it refuses an invalid configuration. The existing
  `quiet` and `control` tests run against the changed `Quiet`. This slice
  ran only its own new and changed tests.
- G: the pinned generator's `git diff --exit-code` on `Generated/`, then
  `cargo build -p muster-ffi` and `swift test`. X+ios, since the generated
  Swift changed; L+apple+swift.
- Re-check the field numbers above on `origin/main` and every branch
  before merging, S13 (ADR 0433) in particular.
- Bring the M6 wording in desk-and-displays §13 and desk-plan §3.2 in line
  with `.forSession` (Departures above).
- `docs/third-party/flowbar-MIT.txt` belongs to the coordinator, so this
  slice leaves it as the base has it. Its S14 lines should name what the
  ported headers cite. Under `Displays/DisplayController.swift`, replace
  `S14 Monitors.m and musterd monitors/: disconnect and reconnect` with
  `S14 muster-platform macos/monitors_helper.rs` (the active list read
  again just before a disconnect, and the call made only when another
  display stays) and `S14 musterd monitors/mod.rs` (a disconnected display
  left out of the display list and reconciled on every refresh). The
  `DisplayConfigurator.swift` line (`S14 Monitors.m`) is right.
  `DisplayDisconnectTests.swift` maps to S1 and S14 (`muster-platform
  tests/monitors_helper.rs` and `macos/monitors_helper.rs`, `musterd
  monitors/tests.rs`).

### Not shown by the tests

- Whether `CGSConfigureDisplayEnabled` with this signature actually
  disconnects and reconnects a display on current macOS. Only its presence
  was checked.
- Behaviour across logout and reboot: whether `kCGConfigureForSession`
  brings every display back.
- Whether a disconnected display stays online or resolves by UUID, which
  decides whether the last-ID fallback is used. How long the call holds the
  main thread, against the 10 s deadline.
- Whether the first list after a successful reconnect already shows the
  display active, or a later one does.
- Whether the window server turns a disconnected display on again by
  itself when no other display is left.
- The reconfiguration callback, list and brightness of a display that
  really goes and comes back, and whether a DDC display is steady 3 s after
  a configuration ends.

### Device acceptance (owner; Mac-A with one external display): pending

- M6 of desk-and-displays §13, which is also DD 8
  (`aRealDisplayDisconnectsAndComesBack`):
  - disconnect and reconnect an external display;
  - the last active display is refused;
  - while the display is away, the list survives a musterd restart;
  - after a logout and login, the display is back and its entry is gone
    after the first list (not "the list survives a logout", see
    Departures);
  - a reboot brings the display back;
  - disconnect Mac-A's built-in display while the external display stays,
    then unplug the external display, and record whether the built-in
    display comes back by itself, after how long, or only at logout. This
    decides the open item above.
- M2 counts display changes within 5 s of a Muster DDC request. A
  disconnect or reconnect is a display change Muster makes on purpose, and
  it can follow a DDC request by less than 5 s, so either leave
  disconnects out of the M2 run or exclude the changes musterd logs as its
  own configurations.
