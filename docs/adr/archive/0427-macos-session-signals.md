# ADR 0427: Observe macOS sleep, lock and session signals on their own run-loop thread

- Date: 2026-12-09
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; source and narrow checks only, coordinator checks and device acceptance pending)
- Domain: desk
- Related: slice S7 of the desk and displays design (umbrella ADR 0421, on
  its own branch); [ADR 0164](0164-the-daemons-main-thread-serves-the-window-server.md)
  (musterd's main thread serves the window server);
  [ADR 0227](0227-system-launchagent-startup-gate-and-full-restart.md)
  (musterd starts at login from the system LaunchAgent);
  [ADR 0223](0223-locked-use-blackens-displays-with-a-gamma-table.md)
  (why DDC must stay quiet around lock and wake). Consumers come in later
  slices: keyboard and mouse sharing (S9, ADR 0429), locked Macs and lock
  together (S10, ADR 0430), display brightness (S12, ADR 0432) and opening
  Muster at login (S19, ADR 0439).

## Context

Moving Flowbar's Universal Control and display management into Muster needs
musterd to know, on its own, when this Mac:

- is about to sleep and has woken (held keys must be released before sleep;
  DDC must stay quiet near a wake);
- locks and unlocks its screen (a locked Mac accepts only pointer entry; lock
  together; the DDC quiet window);
- has its screens asleep;
- leaves and returns to the console with fast user switching;
- finishes the console login (when musterd may open the app at login).

musterd had no sleep, wake or screens-asleep observer; only the panel
helper's `Display/Blackout.m` watches wake. `lock::session_state()`
(`muster-platform/src/macos/lock.rs:124`) answers "locked, logged in, on
console" when asked, but nothing reports changes.

Two constraints shape where the observer runs:

- musterd's main thread reads the window server's event queue and must not do
  anything else (ADR 0164).
- Distributed notifications (`com.apple.screenIsLocked`) and `NSWorkspace`
  notifications are delivered only on a main run loop, and not at all when
  musterd runs outside the app bundle (a `cargo` build), so they cannot be
  the source of truth.

## Decision

`muster-platform::macos::session_signals` runs one thread of its own,
`muster-session-signals`, with a `CFRunLoop`. Nothing runs on musterd's main
thread. The code is in two modules:

- `muster-platform::session_signals` is not gated to any platform and needs
  no operating system: `Signal`, `Observed` (one reading), the edges between
  two readings, what each power message means and how it is acknowledged,
  and the will-sleep hooks. Its tests run on every host, the Linux job
  included. Only macOS has an adapter so far, so on other systems its
  crate-private parts serve only those tests; `lib.rs` allows dead code there
  (`#[cfg_attr(not(target_os = "macos"), allow(dead_code))]`).
- `muster-platform::macos::session_signals` compiles only on macOS (`macos/`
  is `#[cfg(target_os = "macos")]`): the thread, its run loop, and the
  IOKit, libnotify and Core Graphics calls. It re-exports `Signal`,
  `Observed`, `WillSleepHook` and `WILL_SLEEP_BOUND`, so callers name one
  module.

No other platform behaves differently.

### Sources on that run loop

- **System power.** `IORegisterForSystemPower`, with its notification port's
  run loop source on this thread. Messages map as follows:

  | IOKit message | Signal | Acknowledged |
  |---|---|---|
  | `kIOMessageCanSystemSleep` | none | at once, with `IOAllowPowerChange` |
  | `kIOMessageSystemWillSleep` | `WillSleep` | with `IOAllowPowerChange`, after the will-sleep hooks return, at most 1 s |
  | `kIOMessageSystemWillNotSleep` | `SleepCancelled` | no |
  | `kIOMessageSystemWillPowerOn` | `WillPowerOn` | no |
  | `kIOMessageSystemHasPoweredOn` | `DidWake` | no |
  | anything else | none | no |

  musterd never calls `IOCancelPowerChange`: it does not veto idle sleep.
  Will-sleep hooks are registered with `SessionSignals::add_will_sleep_hook`
  and run in order on a thread of their own; the acknowledgement waits for
  them at most `WILL_SLEEP_BOUND` (1 s) and then allows the sleep anyway.
  This slice registers no hook, so the will-sleep is allowed right after it
  is logged; S9 registers the desk target's `release_all`.
  Teardown is `IODeregisterForSystemPower`, then `IONotificationPortDestroy`
  (which destroys the port's run loop source), then `IOServiceClose` on the
  root domain connection, the order `IOPMLib.h` gives.
- **The poll.** A `CFRunLoopTimer` every 250 ms (10% tolerance) reads
  `lock::session_state()` and, for every online display
  (`CGGetOnlineDisplayList`), `CGDisplayIsAsleep`. It reports the edges
  between two readings, in the order console, login, lock, screens:
  `SessionResignedActive`/`SessionBecameActive` (`on_console`),
  `LoginDone`/`LoginEnded` (`login_done`), `ScreenLocked`/`ScreenUnlocked`
  (`screen_locked`) and `ScreensDidSleep`/`ScreensDidWake`. The first reading
  is a baseline and reports nothing.
  - An unreadable session dictionary reads off the console, not logged in
    and locked, as `MacPlatform::locked` and `on_console` already read it.
  - "Screens asleep" means at least one online display and every one asleep.
    No display, or a list that cannot be read, is not asleep; a missing
    display is a different suspension (the desk's `NoDisplays`).
- **Login and console notifications.** `notify_register_dispatch` for
  `kCGNotifyGUISessionUserChanged` and `kCGNotifyGUIConsoleSessionChanged`,
  on a private serial dispatch queue. They report nothing themselves: each
  signals a version 0 run loop source that runs the poll at once, so every
  edge still comes from one place, once. Cancelling waits out a handler
  already queued (`dispatch_sync_f`) before the source is invalidated.
- **No distributed-notification hint.** The optional
  `com.apple.screenIsLocked`/`screenIsUnlocked` hint in musterd's AppEvents
  loop is not added. Lock edges therefore come from the poll alone and can
  be up to about 250 ms late; the design's DDC pause rules already start the
  pause at the first of several sources for that reason.

### Interface

- `SessionSignals::start(sink)` starts the thread and returns after the power
  port is registered and the baseline is read. It fails only if the power
  port or the thread cannot be made; a failed notification registration is a
  warning, and the poll still covers it.
- The sink receives each `Signal` on the signals thread and must return
  promptly. `Signal::name()` is a stable log token (`will-sleep`,
  `screen-locked`, ...).
- `current()` is the latest reading (`Observed`).
- `stop()` is idempotent and joins the thread; dropping the handle stops it.
  Teardown runs in reverse order on the signals thread: timer, notifications,
  nudge source, power port.
- The system side is a private `Os` trait in the macOS module (register and
  deregister power, watch and unwatch the session, read). `MacOs` is the real
  one; tests inject a scripted one, so the run-loop tests drive transitions
  without real power or session changes. They need a `CFRunLoop`, so they
  run on macOS only.
- The power acknowledgement is a function the OS-free power handler is
  given, so tests on any host see exactly which messages are acknowledged.
- Every C callback catches panics, so a panic in a sink or hook is logged and
  never unwinds into Core Foundation or IOKit.

### musterd

`Daemon::start_with` starts the signals on macOS when the daemon listens and
is a Desktop (the gate the display blackout already uses), logs the baseline
(`session signals: watching; on console ..., login done ..., locked ...,
screens asleep ...`) and logs every signal as `session signal: <name>`.
`Daemon::shutdown` stops it. If it cannot start, musterd logs
`session signals unavailable: ...` and runs on. Nothing else consumes the
signals yet.

No new user-visible text, protocol messages or proto field numbers.

## Alternatives

- **`NSWorkspace` and distributed notifications as the source.** They need a
  main run loop (musterd's is reserved for the window server, ADR 0164) and
  are not delivered in unbundled runs. Rejected as the source of truth; the
  optional lock hint was left out (above).
- **Answer the will-sleep on the signals thread with hooks run inline.** A
  stuck hook would hold the sleep up to IOKit's 30 s timeout. Hooks run on
  their own thread with a 1 s bound instead.
- **`notify_register_mach_port` with a `CFMachPort` source** would keep the
  notifications on the run loop without a dispatch queue, at the cost of more
  FFI. The design names `notify_register_dispatch`, and the handler only
  signals a run loop source, so the poll still runs on the signals thread.
- **Report the notify names as signals of their own.** They say only that
  something changed; reporting them as well as the poll's edges would report
  the same change twice. They trigger the poll instead.
- **Poll from a tokio task.** It would not hold the IOKit port, which needs a
  run loop, and it would share the runtime with request handling; one thread
  holds both.

## Consequences

- musterd gains sleep, wake, lock, screens and console edges without touching
  its main thread. Later slices register will-sleep hooks and subscribe in
  place of the log-only sink.
- Cost: one thread, a session-dictionary read and a display-list read four
  times a second, and a thread per will-sleep that has hooks.
- Lock edges can be about 250 ms late (poll only). Login and console edges
  come at once when the notify names fire.
- A missed or late wake leaves a consumer's view stale until the next poll.
- musterd's macOS tests that start a listening Desktop daemon now also start
  this thread with a real power registration; it stops with the daemon.
- Before this change the musterd process read display state
  (`CGMainDisplayID`, `CGDisplayCopyDisplayMode`) only for a Remote session;
  the Locked Use cover's display reads run in the panel helper process, and
  only during Locked Use. Every listening Desktop musterd on macOS, and every
  macOS test that starts one, now calls `CGGetOnlineDisplayList` and
  `CGDisplayIsAsleep` four times a second, whether or not anyone is
  connected. A failed display-list read counts as "not asleep"; how these
  calls behave in a process without a GUI session is not verified (see
  Verification).
- musterd logs through `env_logger` to `~/Library/Logs/Muster/musterd.log`
  (the LaunchAgent passes `--log`), not to the unified log, so device checks
  read that file.

## Verification

### Run by the slice author (2026-12-09, this Mac, serial under the build lock)

These are the runs after the review fixes (the OS-free split and the
corrected claims below).

- `cargo clean -p muster-core -p muster-proto -p muster-platform -p musterd`,
  then `cargo check -p muster-platform -p musterd --tests`: clean. (Cleaning
  `muster-core` and `muster-proto` too is deliberate: in the first round a
  check failed with `TargetState`/`LocalPolicy` field errors from another
  worktree's `muster-core` build in the shared target directory, not from
  this change.)
- `cargo clippy -p muster-platform -p musterd --tests` and `cargo clippy -p
  muster-platform`: no warning in the changed files. Warnings already on
  `origin/main` remain in `muster-agent/src/service/projection.rs`,
  `musterd/src/build_info.rs`, `musterd/src/desktop_session/host.rs`,
  `musterd/src/service_access.rs`, `musterd/src/desktop_tasks.rs` and
  `musterd/tests/access.rs`.
- `cargo test -p muster-platform --lib session_signals`: 9 passed, five runs
  in a row. The OS-free tests, in `session_signals::tests`:
  - `maps_every_notification`: the IOKit values, which messages report which
    signal, and that only `kIOMessageCanSystemSleep` and
    `kIOMessageSystemWillSleep` are acknowledged (unknown messages, will
    restart and capability change are neither reported nor answered); log
    tokens are distinct.
  - `will_sleep_acknowledged_after_hooks_within_bound`: hooks run in order
    before the acknowledgement; an overrunning hook holds it only to the
    bound; removed hooks do not run; idle sleep never waits for hooks.
  - `edges_report_each_change_once_after_the_baseline`, and an unreadable
    session reads locked.

  The macOS adapter's tests, in `macos::session_signals::tests`:
  - `observed_maps_the_session_dictionary`: a session dictionary reading maps
    field by field, and an unreadable one reads locked.
  - `registers_once_and_stops`: one power registration and one session watch;
    stop releases them once, in reverse order; no poll after stop; a second
    stop and the drop release nothing again; dropping a running handle stops
    it.
  - `start_fails_without_the_power_port`: the error is returned and nothing
    else is registered or read.
  - `poll_edges_from_injected_reader`: lock, screens sleep, screens wake,
    unlock, switched out and back, each once and in order, from a 5 ms timer
    on a real run loop.
  - `session_notification_polls_at_once`: with an hour-long timer, a nudge
    alone reports the console edge; a nudge after stop is harmless.
  - `real_registrations_start_and_stop`: the real IOKit, notify and Core
    Graphics registrations are made and released, and a reading is taken.
    It ran inside a GUI login session, and its assertion (a reading exists)
    holds whether or not the session could be read, so it says nothing about
    a process without a GUI session.
- No Linux host or container was used. As evidence for the non-macOS build,
  `session_signals.rs` alone was compiled with `rustc --edition 2024` against
  `log`, as a non-macOS host sees it: as a library with the `allow(dead_code)`
  and `-D warnings`, clean; without the allowance, only dead-code warnings
  for the crate-private items the macOS adapter uses; as a test harness with
  `-D warnings` and no allowance, clean, and its three tests passed.
- `cargo fmt -p muster-platform --check`: clean.
- `scripts/check-adr.sh origin/main`, `python3 scripts/check-public-content.py`,
  `python3 scripts/check-i18n.py`, `src/muster/scripts/check-layers.py`:
  pass.

### Coordinator checks still to run

- C: `scripts/check-adr.sh origin/main`, `check-public-content.py`,
  `check-i18n.py`, `cargo fmt --all --check` and `check-layers.py`,
  `cargo clippy --workspace --tests` and `cargo clippy -p musterd
  -p muster-platform`, with `RUSTFLAGS='-D warnings'`.
- R: `cargo test -p muster-platform -p musterd`, then `cargo build
  --workspace && cargo test --workspace --no-fail-fast` on macOS. The six
  adapter tests run only here; that includes `registers_once_and_stops`,
  which the plan does not mark as macOS-only, because it starts the
  run-loop thread.
- L+apple: the Linux job and `scripts/check-apple.sh`. The Linux job is the
  first real non-macOS build of `session_signals.rs` (its lib build under
  `-D warnings` relies on the `allow(dead_code)`), and it runs the three
  OS-free tests.

### Not verified, and not shown by the tests

- How the Core Graphics reads (`CGSessionCopyCurrentDictionary`,
  `CGGetOnlineDisplayList`, `CGDisplayIsAsleep`) and the notify
  registrations behave in a process without a GUI session (an SSH login, a
  LaunchDaemon-like context): whether they fail, what they read and what
  they log. Every run above was inside a GUI login session. The code counts
  a failed display-list read as "not asleep" and an unreadable session as
  locked, but no run without a GUI session has shown which case occurs.

### Device acceptance (owner, signed build on Mac-A): pending

- **S7-1.** Lock and unlock, `pmset sleepnow` then wake, `pmset
  displaysleepnow` then wake, and fast user switching out and back. musterd's
  log (`~/Library/Logs/Muster/musterd.log`) shows each signal once, in order,
  within 1 s. Muster Remote keeps working throughout, which shows the main
  thread is unaffected. After `pmset sleepnow`, `pmset -g log` shows the
  system sleep entry within about 2 s of musterd's `session signal:
  will-sleep` line, and no slow or timed-out application-response entry for
  musterd.
- Only devices show real delivery and ordering, the ±5 s power-change
  window, the poll latency, and what `CGDisplayIsAsleep` reports with a lid
  closed on an external display.
