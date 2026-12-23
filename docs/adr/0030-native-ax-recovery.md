# ADR 0030 — AX recovery inside an admitted native operation

- Date: 2026-12-22
- Status: Accepted
- Domain: ax-control, native-sessions
- Fact document: [Agent control](../AGENT_CONTROL_DESIGN.md)
- Related: extends [0006](0006-accessibility-control.md), [0007](0007-native-desktop-sessions.md) and [0024](0024-add-ons.md) under [0004](0004-locked-use.md)

## Context

New-session creation took a separate path from existing conversations. A
project control that never appeared could consume the entire console grant
before recovery. The advisor also treated the admitted worker as an
unrelated request competing with the console owner.

## Decision

Bind recovery to the actual operation, including creation before a session
exists. Only the admitted worker can carry its live console check into a
nested AX read. Recheck before and after the advisor turn. A periodic
observer cannot inherit that permission. Keep external add-ons out of the
covered console. Ask early on a stalled form and use the same bounded
advisor for remaining failures. The advisor selects a read strategy. Keep
all window, input, identity, project and delivery checks in the controller.
A possible submission permits only receipt verification. Log the attempt
and outcome without a path, draft, UI text or credentials.

## Alternatives and consequences

Waiting for the final error loses the live grant. Replaying an RPC can
duplicate a message. Extending the lease or allowing independent background
work under cover would change the owner's authority. Recovery can still
stop for lost authority, ambiguous evidence or an unavailable model.

## Codex home form

The installed controller requested Form under Standing Unlock and queried
the pinned renderer. Structural diagnosis found a distinct home state
before project selection. Recognize the exact empty home heading with its
unique Choose project popup for navigation only. This state can never
certify a selected project. Require the app's selected name, registry,
directory, mode and empty composer before submission. Test both states,
ambiguity and receipt verification separately.

## Verification

Test task binding, cancellation, background isolation, one turn per
operation and no replay. Check creation, session operations and gateway
outcomes separately on a paired installation.
