# ADR 0524: Locked control and the standing unlock start on, and a kept standing unlock outlives its requester

- Date: 2026-12-17
- Status: Accepted; source verified, device check pending
- Related: [0007](0007-desktop-manual-locked-use.md), [0120](0120-locked-control-without-a-per-operation-signature.md), [0480](0480-claude-peer-ax-fallback.md), [0511](0511-standing-unlock-under-the-locked-use-cover.md), [0521](0521-speculative-card-reads-never-unlock.md)

## Context

The owner wants "Control while the screen is locked" and "Unlock under the
cover when left locked" on by default. Both started off, and a policy stored
before [0511](0511-standing-unlock-under-the-locked-use-cover.md) has no
standing field, so it read as off. On the two paired Macs that was the reason
each request still cycled: cover, unlock, operation, relock.

With the standing unlock turned on, a locked Mac still relocked after each
phone request. The log showed the lease being kept as the standing unlock, and
about a dozen seconds later "requester withdrew the challenge in Active
(expired)", then a relock. The kept lease still held back the member's own
answer: the bound operation's reply is sent only when the lease ends, so that
the requester learns the outcome after the relock. A kept lease does not
relock, so the requester waited until its own wait expired and withdrew. The
withdrawal then cancelled the lease, and that relocked the Mac.

The same phone sends to a Claude Desktop Code session were refused with
"Cannot verify the idle Claude Desktop Code session". The session was working
on a turn. The peer route refuses a busy worker by design
([0480](0480-claude-peer-ax-fallback.md)), but the message read as a failed
identity check.

## Decision

- **Defaults.** On macOS, `LocalPolicy::default()` has `allow_locked_control`
  on. On every platform, `StandingUnlock::default()` has `enabled` on; the
  standing unlock still requires locked control. A stored policy keeps its
  explicit values. A stored policy without a `standing` field, or without its
  `enabled` field, reads it as on. Other platforms keep locked control off:
  they have no Locked Use.
- **An answer at once.** When a member's lease is kept as the standing unlock,
  the member's bound operation is answered at that moment. The Mac stays
  unlocked by design, so there is no relock to wait for. Leases that relock
  keep answering after the relock.
- **No withdrawal after the keep.** Once a member's lease is kept, that
  member's later withdrawal of its challenge is logged and ignored. Local
  input, a failed check, and shutdown still end the lease, relocking before
  the cover comes off.
- **A busy Claude session says so.** A peer worker that reports busy is refused
  with its own message: the session is still working on a turn, nothing was
  sent, and the user can send again once it finishes. Other refusals keep the
  existing message.

## Alternatives

- **Longer requester waits.** The phone could wait longer for its answer. The
  answer would still arrive only after local input, so the wait has no
  useful bound.
- **Ignore withdrawals only.** Without the early answer, the requester still
  waits for a lease that does not end.
- **Deliver to a busy Claude session through AX.** Claude Desktop accepts a
  typed message while a turn runs and queues it. Native delivery evidence for
  a queued message is not verified, so a busy worker stays a hard stop here.

## Consequences

A new Mac offers control while locked to members who hold that right, and
unlocks itself under the cover after a minute locked with no input. It stays
unlocked under the cover until someone touches it. An owner who turned
either switch off keeps it off. An existing Mac whose policy never stored the
standing switch turns it on after this update, if locked control is on.

## Verification

- `muster-core` tests cover the new defaults, an older stored policy without
  the field, and an explicit off.
- The Locked Use fixtures that expect a relock now turn the standing unlock
  off.
- A `musterd` test keeps a member's lease as the standing unlock and answers
  the member before any relock. The member's expired withdrawal leaves the
  console unlocked under the cover; local input then relocks and uncovers.
- A `muster-agent` test names a busy worker as busy.
- Device check pending.
