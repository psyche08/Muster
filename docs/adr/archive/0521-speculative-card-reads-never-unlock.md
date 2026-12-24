# ADR 0521: A speculative permission-card read never starts Locked Use

- Date: 2026-12-16
- Status: Superseded by [ADR 0004](../0004-locked-use.md) on 2026-12-18 (was: Accepted; verified on a locked Mac)
- Domain: locked-use
- Related: [ADR 0109](0109-uuid-session-refresh-and-permission-lifetime.md),
  [ADR 0165](0165-a-locked-permission-card-read-reserves-no-provider-queue.md),
  [ADR 0213](0213-bare-sidebar-badges-and-quiet-speculative-card-reads.md)

## Context

When a chat opens on a running Claude Code session, the app reads the
session's permission card in case the file hint missed it (ADR 0109). The
read went through the protected chat path. On a locked Mac that path turns
`LockedUseRequired` into a full Locked Use cycle: challenge, unlock,
Accessibility read and relock.

On one Mac, one day had 209 such inspections and 12 sends. Nearly every
Locked Use cycle was a guess for a session that reported no pending
approval. ADR 0213 already made a failed guess quiet.

## Decision

- A read for a session that is not `waiting_approval` calls the Mac
  directly. It never escalates to Locked Use. A locked Mac answers
  `LockedUseRequired`, and the app logs that the read was skipped.
- A session that reports `waiting_approval` is read through Locked Use, as
  before.
- When a running session reaches `waiting_approval`, the episode boundary
  already allows one more read. That read takes the Locked Use path.

## Alternatives

- Telling the client whether the remote Mac is locked would need the
  device's lock state in the app's model. The direct read gets the same
  answer from the Mac at no extra cost.
- Dropping the speculative read would lose cards the file hint misses on
  unlocked Macs.

## Consequences

- A locked Mac is unlocked only for a reported approval, a send or another
  user action.
- A card that the hint missed on a locked Mac appears once the session
  reports `waiting_approval`, or when the Mac is unlocked.

## Verification

- `muster-app-core`: a running worker's read does not take the ChatControl
  path; a waiting one does
  (`a_running_workers_speculative_read_never_takes_the_locked_use_path`).
- `LockedUseRequired` fails the read without unlocking
  (`a_locked_mac_fails_a_speculative_read_instead_of_unlocking`).
- On a locked Mac, another Mac running this build opened a running Claude
  session there. The client logged the read as failed because the Mac is
  locked. The locked Mac's daemon logged nothing, so no Locked Use started
  and the screen stayed locked.
- Before this build, those cycles came from a phone on an older build.
  They continue until it updates.
- The cycles were one per request because the standing unlock
  (ADR 0511) was off on that Mac. With it on, the first request's lease
  would have been kept and later reads admitted without another unlock.
