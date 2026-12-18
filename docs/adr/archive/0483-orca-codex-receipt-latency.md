# ADR 0483: Shorten the wait for busy Orca Codex prompts

- Date: 2026-12-13
- Status: Superseded by [ADR 0011](../0011-orca.md) on 2026-12-18 (was: Accepted)
- Domain: orca
- Related: [0446](0446-send-to-a-cli-in-an-orca-terminal-through-orca.md), [0482](0482-orca-codex-terminal-receipts.md). Revises the wait and lookup timing of those decisions.

## Context

When Codex steers a running turn it may never start a second one. In both
paired steering cases in ADR 0482, Orca reported Enter before its transcript
included the new user message. Each request could wait eight seconds for a
turn start, including a replay-only receipt check. The viewer has eight
seconds for the entire query, including connection and service discovery.
Leaving the viewer also stops its status checks.

## Decision

For a running Codex terminal with a complete baseline and a fresh working
status on the resolved handle, give Orca 500 ms to observe a new turn.
Use the same wait for replay-only lookups of that request. Keep eight
seconds for ordinary submissions. The existing turn-start or exact
transcript evidence is still required.

Reuse the host's normal refresh when a matching terminal becomes idle.
Check at most one unresolved submission per refresh, at most twice per
operation, with a shared short read budget. This path requires previously
verified Enter evidence, the same live session, pane and handle, and
exactly the user-history change required by ADR 0482. It only reads Orca.
Settle the existing delivery ledger before dropping the hold. A stale
callback cannot overwrite a newer operation. Other lookups remain
available if the transcript is late or the read fails.

## Alternatives

A longer viewer timeout keeps the provider queue occupied. Optimistically
confirming a paste would also count drafts. The newest 100 entries from
agent.read do not provide stable record IDs to disambiguate a truncated
history. A separate polling loop would add idle work.

## Consequences

The first response can still be uncertain. A busy operation releases
the queue sooner and its existing ledger can settle while the viewer is
away. The background checks are bounded and optional. Missing proof,
disabled control, changed ownership and ambiguous history retain all
existing safeguards. No hook, focus change or new device RPC is needed.

## Verification

Use a scripted Orca socket to compare wait parameters, test delayed
history and idle reconciliation, and check that missing evidence and
changed bindings cannot settle a prompt. Verify bounded reads, one
submission and stale settlement. Run the viewer's send recovery tests.
Measure the two waits and verify a later independent send with a paired
installed host when a dedicated terminal is available. Record installed
results separately from automated checks.
