# ADR 0510: The Locked Use cover is black before the screen wakes

- Date: 2026-12-16
- Status: Superseded by [ADR 0004](../0004-locked-use.md) on 2026-12-18 (was: Accepted; source verified, device check pending)
- Domain: locked-use
- Related: [0223](0223-locked-use-blackens-displays-with-a-gamma-table.md), [0351](0351-covered-lease-skips-foreground-admission.md)

## Context

A Locked Use operation should look like this from the Mac's own screen:

1. The cover goes up.
2. The console is unlocked.
3. One or more tasks run.
4. The console is locked again.
5. The cover comes off.

The owner observed the screen lighting up before the cover was black. The
watchdog's `Shield::raise` did two things in the wrong order:

- It woke the sleeping displays (`IOPMAssertionDeclareUserActivity`) first.
- It created the panels only afterwards.

The panels were also only ordered in front. AppKit drew them and handed them
to the window server on the watchdog loop's first run-loop pass, and that pass
came after the watchdog reported the cover as raised (`D`). By then the owner
could already be waking the lock screen to unlock it. A display could
therefore show the lock screen, or the desktop, before its panel turned black.

## Decision

- **Cover, then wake.** `Shield::raise` puts the black panels up first, then
  wakes the displays that are asleep. A display that cannot be woken still
  keeps its panel, as in ADR 0223.
- **Drawn before reported.** `muster_console_cover` draws each panel
  (`display`), commits the drawing (`CATransaction flush`) and runs one
  run-loop pass before it returns. The `D` frame, and so any wake or unlock
  by the owner, follows a cover the window server already has.
- **The end is unchanged.** The cover comes off only after the watchdog has
  seen a fresh locked sample, newer than the unlock and the plugin's
  terminal:
  - the Relocking phase in `muster_core::locked_use`;
  - Locked, then ReleaseCover.

  Operations queued for the provider while the lease is active run under the
  same cover before it relocks.

## Consequences

- A sleeping display lights up black. It never shows the lock screen or the
  desktop before the cover.
- Raising the cover takes about one run-loop pass longer, at most 10 ms.
- An operation that arrives after the queue has drained and the console has
  relocked starts a new cycle: cover, unlock, lock, uncover.

## Verification

- `cargo clippy -p muster-platform --tests`, `cargo fmt --all --check` and
  `cargo test -p muster-platform --lib cover` pass. The shim library was
  rebuilt with the flush.
- Device check pending: on a locked Mac with its displays asleep, a Locked
  Use operation shows black from the moment the display lights up until it is
  locked again.
