# ADR 0481: Preserve approval results and bind Claude's one-time menu action

- Date: 2026-12-13
- Status: Superseded by [ADR 0006](../0006-accessibility-control.md) on 2026-12-18 (was: Accepted)
- Domain: ax-control
- Related: [0099](0099-local-claude-identity-and-permission-cards.md), [0161](0161-multica-task-session-isolation.md), [0480](0480-claude-peer-ax-fallback.md)

## Context

On Claude Desktop 19.9903.1 in Manual mode, the original transcript and
daemon ledger confirmed a denial and a one-time command approval. Both
RPC results reported a missing interaction. Publication resolved
the pending card again after the operation had consumed it. A write card
also placed Allow once behind More allow options when its primary button
would change the session's permission mode.

## Decision

Bind the response's actual session while the card is live. Preserve the
admission, queue, live grant, card identity and operation ledger checks.
Recheck current Multica ownership of that session before returning the
outcome, including for callers that supplied only an interaction ID.

Use a Claude-only profile for the split control on a unique named card.
Advertise at most one one-time choice. Prefer a direct button. Reading
a card must never open a menu. Only a request for Allow once may expand
the exact popup. Re-read the original card, controls, menu relationship
and current authorization before pressing the unique enabled one-time
item. Preserve the existing delivery and settlement path. Never select
a persistent permission as a substitute.

## Alternatives

Ignoring publication errors could disclose a transferred session.
Matching any menu item by label could approve the wrong operation.
Changing Claude settings or posting text cannot answer a specific card.

## Consequences

A missing or ambiguous menu blocks the decision. A permission response
can succeed after its card disappears, while a new attempt on the same
stale card still fails admission.

## Verification

Exercise a controller that consumes the card synchronously, stale requests,
menu ownership, ambiguity and changed cards. Run the paired harness with
dedicated temporary files, distinguish one-time allowance from denial and
verify the provider result separately from the returned RPC status.
