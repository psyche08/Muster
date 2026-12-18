# ADR 0482: Confirm an Orca Codex submission when the turn signal is missing

- Date: 2026-12-13
- Status: Superseded by [ADR 0011](../0011-orca.md) on 2026-12-18 (was: Accepted)
- Domain: orca
- Related: [0446](0446-send-to-a-cli-in-an-orca-terminal-through-orca.md), [0468](0468-app-rpc.md). Supersedes the terminal confirmation rule of ADR 0446 section 4 for Codex submissions with verified transcript evidence.

## Context

Orca can submit input while Codex is already working. Codex may incorporate
that input into the current turn. In paired tests its native transcript
contained the new user message and the correct reply, but the receipt
never gained a second turn start. The unresolved operation blocked the
next message. A subsequent paired test on an idle terminal showed
the same missing start despite an exact new user entry and reply. The
receipt can also miss the signal when Codex starts a new turn.

An installed test with the provider desktop in front also rejected
a terminal prompt before the ledger. The provider queue checked the
foreground window based on the catalog provider even though the live
plugin owned this session. ADR 0446 section 3 requires plugin delivery
to be independent of that window.

## Decision

Keep the normal turn-start proof and replay-only receipt checks. For an
idle or running Codex terminal, take a bounded, read-only agent.read snapshot before
submission. Keep only ordered user-message digests and the original
binding in memory. A second form of evidence requires both a matching
Orca receipt for the terminal and request with explicit Enter submission,
and exactly one new user entry matching the entire prompt after the same
ordered history. Recheck the live launch, agent and unique pane. Exclude
incomplete reads, withheld submission, permission dialogs, other roles,
changed history and other sessions. Check on return and on subsequent
receipt lookups without sending additional input. The user entry may
arrive after the original response. Keep an observed Enter on that
pending operation so a receipt lookup need not reproduce the original
submit fields. Revalidate the connected handle and pane before using
this evidence. A lookup that lacks either proof cannot settle a send.

For plugin sends retain the same provider queue, desktop lock, device
grants, Locked Use, delivery guard and ledger. Only the window preflight
belongs to desktop input. When dispatching a plugin send, validate the
actual controller being called, so losing the plugin cannot redirect the
message to Accessibility.

## Alternatives

Paste acceptance can leave a draft in the terminal. Matching an answer or
an old occurrence of the same text does not prove a new user message.
Resending an uncertain operation risks duplicate work. Removing the
provider lock would also remove serialization with other operations.

## Consequences

The extra reads are confined to idle and running Codex terminals. Without a complete
bounded transcript or matching submission evidence, the existing unknown
state and replay protection remain. This does not add terminal control
for approvals, questions or interruption.

## Verification

Exercise idle and busy submissions, a delayed append with a sparse
receipt lookup, identical old input,
cross-session and incomplete transcripts, and withheld submissions. Check
that only one non-replay prompt was issued. Repeat paired idle and busy sends on
an installed Mac and compare the transcript, operation status and the
next independent send. Exercise plugin detachment, the provider desktop
in front, and the existing plugin integration tests. Keep device evidence
separate from CI.
