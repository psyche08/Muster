# ADR 0448: Reconnect a display when none is left active

- Date: 2026-12-10
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Accepted (owner decision 2026-12-10); source and narrow checks
  only, coordinator checks and device acceptance pending)
- Domain: desk
- Related: [ADR 0434](0434-display-disconnect-and-reconnect.md) (disconnect
  and reconnect, whose "Recovery when no display is left" item this
  decides); [ADR 0432](0432-display-brightness-monitors-helper.md) (the
  monitors helper and the actor); [ADR 0427](0427-macos-session-signals.md)
  (session signals); [ADR 0421](0421-desk-displays-and-menu-bar-design.md)
  (the pure `muster-monitors` crate);
  [ADR 0223](0223-locked-use-blackens-displays-with-a-gamma-table.md) (the
  covers no display change may come under);
  [desk-and-displays](../../architecture/desk-and-displays.md) §7.6, §10, §13
  (M6); [desk-plan](../../architecture/desk-plan.md) S14

## Context

ADR 0434 lets a person disconnect a display through the monitors helper.
The last-display guard holds only at the moment of the call. If the displays
that stayed go away later, the Mac has no active display:

- the built-in display is disconnected and the last external display is
  unplugged;
- or a lid closes on a Mac whose external displays are all disconnected.

Disconnect and reconnect are local only, and with no display there is no
menu bar to reconnect from. Only a logout brings the display back
(`kCGConfigureForSession`). Whether the window server turns a disconnected
display on again by itself is not known.

ADR 0434 left recovery open for the owner. The owner decided on 2026-12-10:

> 断开显示器后如果没有任何活动显示器，要自动恢复

In English: after displays are disconnected, if no active display is left,
recover automatically.

A recovery changes a display nobody asked to change, so it must not fire on
a transient state. Things that can look like "no display active" for a
while:

- a display that sleeps, wakes or retrains its link;
- a dark wake, with the system up and the displays off;
- the moments around a person's own disconnect or reconnect;
- a cover (privacy cover, Locked Use, blackout) that a display change would
  count against (ADR 0223);
- another user's session in front, or a logout in progress;
- an active display the helper cannot read a UUID for, which musterd's list
  does not show.

The session's "screens asleep" reading (ADR 0427) is not usable here: it is
true when every online display is asleep, and the displays Muster
disconnected count, so it can read true for as long as no display is left.

## Decision

### The rule (`muster-monitors::recover`, pure)

- **An episode opens** at the first successful display list (the helper's
  `list`, before the disconnected displays are left out) where:
  - no listed display is active;
  - no listed display Muster did not disconnect is asleep (it wakes by
    itself);
  - the disconnected list is not empty.

  An empty list counts. The episode closes at the first list where a
  display is active, where such a display is listed asleep, or where
  nothing is left disconnected. A failed list neither opens nor closes one.
- **The anchor.** Input counts only after the anchor. The anchor is the
  episode's first list, and moves to the latest of these:
  - a change in the set of displays listed;
  - a wake (`DidWake`, `ScreensDidWake`);
  - a return to the console (`SessionBecameActive`);
  - a finished login (`LoginDone`);
  - a cover's release.

  Moving it clears the input seen and the hold below.
- **The gates**, in this order. Each holds the episode with no timer; the
  signal, list, release or answer that ends it runs the rule again:
  1. A display configuration of any source is queued or running.
  2. The helper does not run, or has not listed the displays since it
     started.
  3. The helper found no configuration call.
  4. The session has not been reported (`Observed` not received yet).
  5. The session is off the console.
  6. The session is logging out.
  7. The system is asleep.
  8. A cover is up.
  9. The helper refused because a display is active (below), until the
     anchor moves.
  10. The episode has used its attempts, or no entry is eligible. The
      daemon warns once per episode.

  A locked screen does not hold it: unlocking needs a display.
- **Someone at the Mac.** The HID idle time
  (`muster_platform::macos::input::user_input_idle`, the newest key,
  modifier, pointer move or drag, button and scroll event of the HID
  system state) is read only while an
  episode is open and no gate holds. It is read every 1 s while input is
  under 30 s old, else every 5 s. The first input after the anchor is
  recorded. An idle time longer than musterd has run counts as no input,
  and so does one at the adapter's one-day cap (`recover::IDLE_CAP`,
  `USER_INPUT_IDLE_CAP`; musterd checks at build time that the two agree),
  which says only that the last input was at least a day ago.
- **When.** The reconnect is due at the latest of:
  - the first input after the anchor plus `GRACE` (30 s);
  - when the displays will have been steady for the 3 s settle
    (`Quiet::steady_at`, which ignores sleep);
  - the backoff after the last attempt.

  At the due time the person must still be there: input under 30 s old.
  If not, the rule waits for the next touch, with no second grace. Then
  a list answered at or after the due time must still show the episode.
  If the latest list is older, musterd reads the displays again first. A
  failed confirming list is asked for again 5 s later.
- **Which display.** The eligible entries are those with calls left that
  the helper has not failed to find in this episode. In this order:
  1. An entry not yet reconnected in this episode goes before one that
     was and did not come back (answered as made, failed, or refused for
     itself), so every entry is tried once before any is tried again.
  2. An entry the latest list shows goes before one it does not: a
     display unplugged after its disconnect cannot come back.
  3. The built-in entry, else the newest.
- **Bounds.**
  - At most 3 attempts per episode, 10 s and then 30 s apart.
  - At most 3 calls per display (`Disconnected.recoveries`, kv
    `monitors.disconnected`). The count is saved before each call, so a
    musterd that restarts in a loop stays bounded. A list that shows any
    display active clears every count.
  - A display that comes online during an episode, one no earlier list of
    that episode showed (the built-in display when a lid opens), starts
    the episode's attempts over and clears its own count, once per
    display and episode.
- **Answers.**
  - `Configured` counts an attempt and moves the entry behind the others.
    The next list decides: ADR 0434's bookkeeping drops the entry once a
    list shows the display active.
  - A failure, or an unknown outcome, counts an attempt and moves the
    entry behind the others.
  - `Refused(UnknownDisplay)` gives the count back, is not counted, and
    skips the entry for the episode.
  - `Refused(DisplayActive)` gives the count back, counts an attempt, and
    holds the episode until the anchor moves. It says nothing about the
    entry, which keeps its place.
  - Any other refusal gives the count back, counts an attempt, and moves
    the entry behind the others.
  - An answer to an episode that has ended changes no episode. A call it
    did not make still gives the count back.

### The helper (`monitors_wire`, `monitors_helper`)

- `Configuration` gains `recover` (`serde(default)`), `Refusal` gains
  `DisplayActive`, and `PROTOCOL` becomes 3. musterd and the helper ship in
  one bundle, and a mismatch already refuses to start.
- A reconnect reads the active display IDs once, in the same main-thread
  turn as the call:
  - if the display resolves and is active, it is answered `Configured`
    with no call, as before;
  - else, for a recovery, if any display is active, it is refused with
    `DisplayActive` and no call. IDs are counted with or without a
    readable UUID, so a display musterd's list could not show stops it
    too, and so does one plugged back since that list;
  - else as before: `UnknownDisplay`, or the call.
- `Monitors.m` is unchanged. A person's reconnect is unchanged.

### musterd (`musterd::monitors`)

- `monitors/recover.rs` is the actor's glue. It feeds the rule and queues
  the reconnect as one more display configuration, one at a time with a
  person's. The configuration is answered to nobody; the recovery has its
  own log.
- Every pump runs the rule before starting a list or a configuration.
  `Env::input_idle` reads the HID idle time. A recovery's configuration is
  dropped when it reaches the front of the queue after its episode ended.
- `SessionBecameActive` and `LoginDone` now ask for a list, as `DidWake`
  and `ScreensDidWake` already did.
- **A helper stopped for a cover** starts again once the displays have
  been steady for 3 s (`now >= Quiet::steady_at()`), asleep or not. Before,
  it waited for `Quiet::settled`, which holds while the session reads the
  screens asleep. With no display left, the disconnected displays may read
  asleep for as long as that lasts, so the helper would never start again
  and no recovery could run. A helper that starts only lists the displays;
  levels still go back only once `settled`.
- **Diagnostics.** The log target `musterd::monitors::recovery` records an
  episode's start and end, each change of hold, the first input, each
  attempt and answer, count resets, and one warning when it gives up.
  `muster debug monitors-recovery` prints the episode, the gates, the HID
  idle time, each entry's count, and the latest 32 events.

### Departures from ADR 0434's sketch and the design brief

- ADR 0434 sketched "no display or the system asleep". The rule uses
  "no display active", and a display Muster did not disconnect that is
  listed asleep ends the episode instead of holding it. Otherwise an
  episode could wait under a sleeping display and fire later on stale
  state.
- The brief had a separate wake grace and a separate confirm delay. Both
  are subsumed: the anchor moves on wake, and the 30 s grace runs from the
  first input after it.
- The brief had a `DisplayAsleep` hold; it closes the episode instead (as
  above).
- No `muster.proto` field and no `Monitors.m` change: `recover` and
  `DisplayActive` live in the helper protocol, and the HID idle time is
  read through an existing `muster-platform` adapter, whose cap is now the
  named constant `USER_INPUT_IDLE_CAP`.
- ADR 0434 and the brief had "the built-in entry first, else the newest".
  The rule keeps that order but puts an entry the latest list shows first,
  and an entry tried in the episode last.
- Each refusal for an active display counts against the episode's three
  attempts. Without that, a display musterd cannot list would make the
  recovery ask again at every anchor move without bound.

## Alternatives

- **Do nothing; a logout brings it back.** The owner decided against it.
  Logging out blind loses the session's work.
- **Reconnect at the first stranded list.** A display that sleeps,
  retrains or is between a person's own steps would be reconnected under
  them. Rejected for the presence gate and the grace.
- **Reconnect every disconnected display after a fixed time.** Every
  disconnect would expire, which is not what a person asked for. Rejected.
- **Recover remotely, from another Mac.** Disconnect and reconnect are
  local only (desk-and-displays §7.6), and a remote reconnect would need a
  new grant. Rejected for now.
- **Use the session's "screens asleep" reading.** It counts the
  disconnected displays, so it can read asleep for as long as no display
  is left. Rejected for the list's own `active` and `asleep`.
- **Wait for a person's unlock.** The lock screen needs a display to
  unlock on. Rejected.
- **Unbounded retries.** A display that cannot come back, or an active
  display the list does not show, would make musterd reconnect forever.
  Rejected for the bounds above.

## Consequences

- With the built-in display disconnected, unplugging the last external
  display brings the built-in display back about 30 s after someone first
  touches the Mac. A reboot or logout is no longer the only way.
- Nothing happens in an empty room, in a dark wake, while another session
  is in front, while logging out, while the system sleeps, or under a
  cover.
- A person who reconnects in time wins: their configuration holds the
  recovery, and the next list ends the episode.
- **Residual risks.**
  - Synthetic HID events count as input, including desk input injected
    from another Mac and some accessibility tools. A person at Mac-B
    controlling Mac-A through the desk counts as someone at Mac-A.
  - If the display that came back goes inactive again (for example a
    built-in display the system turns off again), each new episode can
    reconnect it again. Each needs fresh input and the 30 s grace.
  - If the session signals are unavailable, or cannot read the session at
    start, no recovery runs (gate 4).
  - A display the helper cannot read a UUID for is invisible to the
    list. If it is active, the helper refuses, at most 3 times per
    episode.
  - Whether a disabled display stays online, keeps its UUID, or reads
    asleep, and whether the window server re-enables one by itself, is
    still not known on hardware. The rule handles each case. The device
    steps below record which happens.
- The helper protocol is 3, so a musterd and helper from different
  bundles refuse each other, as before.

## Verification

### Run by the slice author (2026-12-10, this Mac)

Every cargo command ran under `/usr/bin/lockf -k
/tmp/muster-local-build.lock`, after `cargo clean -p muster-monitors -p
muster-platform -p musterd -p muster-cli`.

- `cargo check -p muster-monitors -p muster-platform -p musterd -p
  muster-cli --tests`: clean, no warnings.
- `cargo clippy --no-deps -p muster-monitors -p muster-platform -p musterd
  -p muster-cli --tests`: only the baseline findings in unchanged files
  (`build_info.rs:37`, `desktop_session/host.rs:420`,
  `service_access.rs:152`, `desktop_tasks.rs:149`, `tests/access.rs:718`,
  `:722`, `:723`).
- `rustfmt --edition 2024 --check` on the changed Rust files: clean.
- `cargo test -p muster-monitors`: all pass. New:
  - `recover::tests`: `stranded_counts_every_listed_display`,
    `nothing_without_disconnected_entries`, `holds_in_order` (which also
    shows the input is not read under a hold),
    `needs_input_after_the_anchor_then_the_grace`,
    `waits_for_the_settle_and_a_fresh_list`,
    `the_person_must_be_there_at_the_decision`,
    `a_change_or_a_wake_needs_input_again`,
    `a_sleeping_display_ends_the_episode`,
    `pick_tries_the_built_in_first_then_the_newest`,
    `bounded_attempts_with_backoff`, `refusals_give_the_count_back`,
    `a_display_coming_online_rearms_once`,
    `answers_to_an_ended_episode_change_no_episode`,
    `a_failed_confirming_list_is_asked_again`,
    `an_episode_ends_with_its_reason`;
  - `quiet::tests::steady_at_ignores_sleep_but_not_changes`;
  - `disconnect::tests::list_round_trips_by_uuid` (extended: the count
    round-trips, reads 0 from an older record, and a fresh disconnect
    resets it).
- `cargo test -p muster-platform monitors`: all pass. New:
  - `a_recovery_reconnect_is_refused_while_any_display_is_active`: an
    active display musterd listed, one plugged back, and one with no
    readable UUID each refuse with no call. A person's reconnect is made.
  - `a_recovery_reconnect_runs_with_no_display_active`;
  - the wire tests for `recover`, `DisplayActive` and protocol 3.
  - `tests/monitors_helper.rs` `configuration_symbol_resolves` ran
    against this Mac's displays (no skip). A recovery's reconnect for a
    UUID no display has was refused before any display call: the test
    expects `DisplayActive` when the list shows a display active, else
    `UnknownDisplay`.
- `cargo test -p musterd --lib monitors::`: all pass, on tokio's paused
  clock against the in-process fake helper. The fake refuses a recovery
  while any display is active. Nobody touches the fake Mac unless a test
  says so. New:
  - `recovers_the_built_in_display_when_the_last_external_one_goes`:
    nothing in 60 s with nobody there; the call comes 30 to 40 s after
    the first touch, with the session reading the screens asleep. The
    display is a panel again and nothing is left counted.
  - `no_recovery_while_a_display_is_active_or_asleep`.
  - `recovery_needs_someone_at_the_mac_also_after_a_restart`: 10 min
    with nobody there, before and after a restart on the same store.
  - `recovery_waits_for_the_session_but_not_for_an_unlock`: the session
    not reported, off the console, logging out, asleep; then a wake
    followed by 30 s of input while the screen is locked.
  - `a_persons_reconnect_holds_the_recovery`.
  - `no_recovery_under_a_cover_and_the_helper_restarts_after_it`: with
    `may_start` put back to `Quiet::settled` on a scratch copy, this test
    failed, because the helper never started again; the copy was then
    restored.
  - `recovery_attempts_are_bounded_across_restarts`: three calls 10 s
    and 30 s apart, none after a restart, the count cleared by a list
    with a display active.
  - `a_display_plugged_back_during_the_recovery_wins`: the count is saved
    before the call and given back after `DisplayActive`.
  - `refusals_for_an_unlisted_active_display_are_bounded`.
  - `a_failing_list_delays_the_recovery`.
- `cargo test -p muster-cli monitors`: no test matches; muster-cli is
  unchanged (`muster debug monitors-recovery` passes through).
- `cargo check -p musterd --tests --target x86_64-pc-windows-gnu`:
  complete. Its warnings are in files this slice does not touch; none is
  in `monitors/` or `handler.rs`.
- `scripts/check-adr.sh origin/main` (after the commit), `python3
  scripts/check-public-content.py` (0 findings), `python3
  scripts/check-i18n.py` and `(cd src/muster && python3
  scripts/check-layers.py)`: pass.
- `Monitors.m` did not change, so no `clang -fsyntax-only` ran. No proto
  changed, so no generator or Swift build ran.

### Review findings (2026-12-10, this Mac)

Four review findings were checked against the code at `a3b086ac` and all
four were real. Fixed:

- **A failed first choice used up the episode.** A reconnect that failed,
  or was refused for the display itself, left the entry first in line. With
  the built-in display unable to come back, all three attempts went to it
  while a plugged-in external display was never tried. Such an entry now
  goes behind the others, as one answered as made already did, and an
  entry the latest list shows goes before one it does not (`pick`). New in
  `recover::tests`:
  - `a_failed_first_choice_yields_to_the_others`: built-in, then external,
    then built-in under `Failed`, `Refused`, `Failed`;
  - `pick_prefers_an_entry_the_list_shows`.
- **The idle cap read as a touch.** The HID adapter caps the idle time at a
  day. In an episode open for more than a day, the cap read as a touch
  after the anchor, so the first real touch reconnected at once, with no
  grace. An idle time at the cap now counts as no input. The cap is the
  named constant `USER_INPUT_IDLE_CAP`, and musterd checks at build time
  that it equals `recover::IDLE_CAP`. New:
  `recover::tests::an_idle_time_at_the_cap_is_no_input`: an episode opens
  at 2 days of uptime, nobody touches the Mac for 30 h, then one touch;
  the grace runs from that touch.
- **The musterd tests did not pin the anchor moves.** They could not tell
  a touch before a wake, a return to the console, a login or a cover
  release from one after it. `FakeEnv` now keeps a last-touch instant; with
  none, it reads the adapter's cap. New: `a_touch_while_held_does_not_count`.
  One key press comes while the system is asleep, off the console, logging
  out or under Locked Use, then the hold ends. The reconnect comes 30 s
  after the first touch after the hold ends. The test was run four more
  times, each with one anchor move removed (`DidWake`,
  `SessionBecameActive`, `LoginDone`, the cover's release). It failed each
  time: the reconnect came 3 s after the touch. The file was then restored.
  The comments of `recovery_waits_for_the_session_but_not_for_an_unlock`
  and `no_recovery_under_a_cover_and_the_helper_restarts_after_it` now
  claim only what those tests show.
- **Device step 5 could not fail.** Nobody pressed a key under the cover,
  and the step did not say who raises the cover. It is rewritten below,
  with Mac-B raising and releasing the cover.

Rerun after `cargo clean -p muster-monitors -p muster-platform -p musterd
-p muster-cli`, every cargo command under `/usr/bin/lockf -k
/tmp/muster-local-build.lock`:

- `cargo test -p muster-monitors`: all 67 pass. With the two rule fixes
  undone in the file, the two new pure tests failed; the file was then
  restored.
- `cargo test -p musterd --lib monitors::`: all pass.
- `cargo test -p muster-platform monitors` and `cargo test -p
  muster-platform input`: all pass.
- `cargo check -p muster-monitors -p muster-platform -p musterd -p
  muster-cli --tests`: clean. `cargo clippy --no-deps` on the same crates
  with `--tests`: only the baseline findings above.
- `rustfmt --edition 2024 --check` on the changed Rust files: clean.
- `cargo check -p musterd --tests --target x86_64-pc-windows-gnu`:
  complete, with no warning in `monitors/`.
- `scripts/check-adr.sh origin/main`, `python3
  scripts/check-public-content.py`, `python3 scripts/check-i18n.py` and
  `(cd src/muster && python3 scripts/check-layers.py)`: pass.

### For the coordinator

- C: `cargo fmt --all --check`, `check-layers.py`, and `cargo clippy
  --workspace --tests` with `-D warnings` on macOS. Only the clippy
  baseline above is expected to fail.
- R: `cargo test -p muster-monitors -p muster-platform -p musterd`.
- The helper protocol changed (3): build and run a bundle whose musterd
  and `muster-panel` come from this commit.

### Not shown by the tests

- Whether `CGSConfigureDisplayEnabled` re-enables the built-in display
  while no display is active, and how long that takes.
- Whether a disabled display is online, keeps a UUID, or reads asleep
  while no display is active. If it is never listed, the rule's preference
  for an entry the list shows changes nothing.
- Whether the HID idle time moves for keys pressed while no display is
  active.
- What the session signals report then (`ScreensDidSleep`, a dark wake).

### Device acceptance (owner; Mac-A, a laptop, with one external display; Mac-B, with Locked Control on Mac-A, for step 5): pending

1. Disconnect Mac-A's built-in display while the external display stays.
2. Unplug the external display. Touch nothing for 2 minutes: nothing
   changes, and the log has an episode start and no attempt.
3. Press a key every few seconds. About 30 to 40 s after the first press,
   the built-in display comes back, and Settings no longer lists it as
   disconnected. Record the time from the first press, or the time the
   window server brought it back by itself before that.
4. Repeat 1 and 2, then plug the external display back within 20 s of the
   first key press: the external display comes back and the built-in
   display stays disconnected.
5. Repeat 1 and 2. From Mac-B, raise Mac-A's privacy cover (or start
   Locked Use on Mac-A). Press a key on Mac-A every few seconds for at
   least 60 s: nothing changes, and the log shows the episode held (`a
   cover is up`, or `the monitors helper is not running`). Release the
   cover from Mac-B and keep pressing keys on Mac-A: the built-in display
   comes back about 30 to 40 s after the first press that follows the
   release. If the cover cannot go up while Mac-A has no active display,
   record that instead.
6. Repeat 1 and 2, then close the lid and open it again after a minute:
   record what the list and the log show, and whether step 3 follows.
7. After each step, keep `muster debug monitors-recovery` and the
   `musterd::monitors::recovery` log lines.
