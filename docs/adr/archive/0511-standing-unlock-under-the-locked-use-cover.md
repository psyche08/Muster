# ADR 0511: A standing unlock under the Locked Use cover

- Date: 2026-12-16
- Status: Superseded by [ADR 0004](../0004-locked-use.md) on 2026-12-18 (was: Accepted; source verified, device check pending. Amended by
  [ADR 0524](0524-locked-control-and-standing-unlock-start-on.md): the switch
  starts on, and a kept member's lease answers at once)
- Domain: locked-use
- Related: [0007](0007-desktop-manual-locked-use.md), [0087](0087-idle-compaction-on-a-locked-or-busy-mac.md), [0120](0120-locked-control-without-a-per-operation-signature.md), [0510](0510-locked-use-cover-is-black-before-the-screen-wakes.md)

## Context

Until now each Locked Use lease belonged to one operation, or to the queue of
one requester and provider:

1. The cover goes up.
2. The console is unlocked.
3. The operation, and any queued behind it, runs.
4. The console is locked again.
5. The cover comes off.

The owner wants the lease decoupled from tasks. When nobody has used the
locked Mac for a while, it should unlock under the cover and stay so. Members'
tasks then run without a cycle each. Only someone at the Mac ends it.

The owner chose:

- **Delay.** One minute by default, adjustable in Settings.
- **End.** Local input (a key, a click, a Touch ID press) locks the screen
  first, then removes the cover.
- **No upper bound.** The lease holds until local input.
- **A task before the delay.** It enters the standing unlock at once, instead
  of relocking.

## Decision

- **A local switch.** `LocalPolicy.standing` holds `enabled` (off by default)
  and `delay_secs` (60 by default, clamped to 10 s – 24 h). It needs
  `allow_locked_control` and is set only by the local owner through the policy
  RPC (`Policy.standing`, field 11; absent keeps the stored value). The macOS
  Settings page shows the switch and a delay in minutes under "Control while
  the screen is locked".
- **A lease of its own kind.** `Scope::Standing` is this Mac's own device
  lease:
  - `Gate::issue_standing` issues it only on a locked console, with the
    switch on and a readable input counter;
  - `arm_standing` arms it without a signature, as for ADR 0087;
  - each tick, `check()` re-derives its authorization from this Mac's
    switches. Turning either switch off stops it, as does any other failed
    check (console change, cover or watchdog lost);
  - the host maintains it like the manual device cover (ADR 0007), with no
    deadline of its own.
- **Members queue on their own grants.** While standing, reuse admission
  accepts any member's Locked Use operation, whatever requester or provider
  first opened the lease. `take_queued_action` still checks that member's own
  Agents and provider grants for each operation, so the lease adds no
  authority.
- **The timer.** musterd checks once a second. It asks for a lease once:
  - the switch is on;
  - the console has been locked for the delay;
  - local input has been idle for the delay;
  - no other lease holds the console.

  A failed attempt is retried only after another delay.
- **A member's lease is kept.** When a member's queue drains and the switch is
  on, `Gate::keep_standing` turns the active lease into a standing one instead
  of relocking. It does this only after the lease's own operation was taken,
  and never for a terminal session.
- **The end is unchanged.** Local input stops the lease. The watchdog then
  waits for a fresh locked sample and only then removes the cover (ADR 0510's
  Relocking phase).

## Consequences

- With the switch on, a Mac left locked shows a black screen, but its console
  is unlocked behind the cover until someone touches it. The cover, the
  watchdog and the display-awake assertion hold for as long as that lasts.
  Display sleep and the screen saver are held off.
- Only a key, a mouse or trackpad event, or a Touch ID press counts as input.
  Resting a finger on Touch ID without pressing does not.
- A member's task no longer pays for an unlock and a relock each time.
- The switch is off by default; nothing changes until the owner turns it on.

## Verification

- Core: `cargo test -p muster-core --test locked_use` covers:
  - issuing only with the switches on and the console locked;
  - holding through maintenance;
  - admitting a member on its own provider grant;
  - stopping on local input or on either switch, relocking before release;
  - `keep_standing` only after an action and never for a terminal;
  - the delay clamp.
- musterd: `cargo test -p musterd --lib standing` covers:
  - the timer's delay, input-idle and retry rules;
  - the owner unlocking under the cover, holding, admitting a member and
    ending on local input with a relock before release;
  - refusing with the switch off.
- Device check pending: on a locked Mac with the switch on and a one-minute
  delay, the screen stays black and unlocked after a minute. A member's task
  runs without a new unlock, and a key press locks the screen before the
  cover comes off.
