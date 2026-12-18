# ADR 0544: Keep the Locked Use cover until the lock screen shows

- Date: 2026-12-18
- Status: Superseded by [ADR 0004](../0004-locked-use.md) on 2026-12-18 (was: Accepted; source and tests verified; signing, installation and physical Touch ID acceptance pending. One-touch unlock after a standing unlock is not decided)
- Domain: locked-use
- Related: amends [ADR 0511](0511-standing-unlock-under-the-locked-use-cover.md)
  ("relock first, then the cover comes off") and
  [ADR 0510](0510-locked-use-cover-is-black-before-the-screen-wakes.md);
  [ADR 0524](0524-locked-control-and-standing-unlock-start-on.md) (the
  standing unlock is on by default); [LOCKED_USE.md](../../LOCKED_USE.md)

## Context

The owner reported: during Locked Use, resting a finger on the power
button (Touch ID) first shows the desktop, then the Mac locks at once, and
a second touch is needed to unlock.

The daemon log of the owner's MacBook Pro with Touch ID (read only,
2026-12-18) shows the standing unlock (ADR 0511) ending this way twice,
at 04:50:37Z and 05:51:24Z:

1. the watchdog reports `local input changed` and locks the console;
2. the console reads locked (`screen-locked`), and in the same second the
   owner logs `Relocking -> Idle; directive=ReleaseCover` and
   `display guard released`;
3. only afterwards does the desk report `Secure Input is on`, which is
   the lock screen's password field taking focus.

The gate releases the cover on the first fresh "locked" sample after the
relock. CGSession reports the console locked before loginwindow has drawn
the lock screen, so the gamma table comes back while the unlocked desktop
is still on the display. That is the desktop the owner sees.

The second touch has another cause. Under a standing unlock the console
is really unlocked behind the black cover. A press of the power button on
an unlocked MacBook locks it, and that press (or the relock Muster starts
on the same input) is what the first touch does. The lock screen then asks
for Touch ID afresh, which needs a new touch. At 12:26:54Z macOS had
already locked by itself (`Secure Input is on` came first) before the
watchdog lost the owner's heartbeat and released the cover.

## Decision

1. **The cover outlasts the lock until the lock screen shows.** Shared
   Rust decides (`muster_core::locked_use::cover_waits_for_lock_screen`):
   when this transaction asked the OS to lock (it executed
   `LockAndKeepCovered`), the console reads locked and the OS lock screen
   is not shown yet, the owner keeps the cover although the gate released
   it. A console that reads unlocked, a transaction that never locked, or
   a wait of `LOCK_SCREEN_WAIT` (2 s) releases it, so a missing lock screen
   can never keep the displays black.
2. **The platform reports the lock screen.**
   `LockedUseOs::lock_screen_shown` defaults to true. On macOS it reads a
   genuine Apple loginwindow through AX: its one authorization field
   (`UserPasswordTextField`), or its one `login` window while it shows only
   the clock. It reads roles and identifiers only, never a value.
3. **The owner keeps pulsing meanwhile.** The probe runs on a blocking
   thread; the Locked Use owner keeps its 50 ms loop and the watchdog's
   heartbeat, and the watchdog keeps the cover and keeps locking until the
   owner releases it.

The order of ADR 0511 becomes: relock first, then the lock screen, then
the cover comes off.

### One-touch unlock (not decided)

Removing the flash does not remove the second touch. Ways to get one:

- **Turn the standing unlock off** (Settings, the local switch). The Mac
  stays locked between tasks, so a touch on the lock screen unlocks it in
  one go; each remote task then unlocks and relocks under the cover.
- **Watch for Touch ID during a standing unlock.** Arm a LocalAuthentication
  biometric check while the cover is up; on a match, end the standing
  unlock without relocking and take the cover off. Unknown: whether a
  daemon can hold that check under the cover, and whether a press of the
  power button still locks the Mac while it waits. This needs a physical
  test on a MacBook with Touch ID before any decision; it also changes what
  ends a standing unlock (ADR 0511), so it is a security decision for the
  owner.
- **End a standing unlock sooner.** Relock after a quiet period with no
  task, so the Mac is more often really locked when the owner comes back.

## Alternatives

- **Release on Secure Input.** The lock screen's field turns Secure Input
  on, but not while the lock screen shows only the clock, so the wait would
  often run to its bound.
- **A fixed delay after the lock.** Slower when the lock screen is quick,
  and still wrong when it is slow.
- **Keep the cover until the next local input.** The owner would see a
  black screen with no lock screen, which looks like a hang.

## Consequences

- Ending a standing unlock or any relocking lease shows black, then the
  lock screen, never the desktop in between.
- A lease that relocked can hold its cover up to 2 s longer before it
  reports its result.
- The second touch remains until one of the options above is chosen.

## Verification

- Source and tests (macOS): `cargo test -p muster-core --test locked_use`
  (58 passed, including
  `the_cover_waits_for_the_lock_screen_only_after_a_relock`);
  `cargo test -p musterd --lib locked_use` (62 passed, including
  `a_relocked_cover_waits_for_the_lock_screen_within_a_bound`, where the
  fake console never shows a lock screen and the cover comes off only
  after the bound).
- Windows and Linux: `cargo check --lib` with a stub C compiler; a check
  only.
- Pending: signing, installation, and a physical test on a MacBook with
  Touch ID: during a standing unlock, a touch or press of the power button
  shows black, then the lock screen, never the desktop. The log should show
  `cover released ... lock screen shown=true` after `Relocking -> Idle`.
