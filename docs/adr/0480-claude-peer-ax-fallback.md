# ADR 0480: Fall back to Accessibility before Claude peer submission

- Date: 2026-12-13
- Status: Accepted
- Related: [0477](0477-claude-desktop-peer.md), [0479](0479-claude-without-hook-configuration.md), [0099](0099-local-claude-identity-and-permission-cards.md), [0414](0414-align-accessibility-failures-with-orca-computer-use.md)

## Context

A local Claude Desktop Code session can advertise peer messaging while
its socket is temporarily unreachable. The send currently stops even if
Accessibility could reach the exact conversation. The peer channel carries
messages and has no documented response for a pending tool request.
Desktop 19.9903.1 rejected a local debugging pipe at launch. The operator
wants both interactive card types to use the desktop controls.

## Decision

Shared Rust prefers peer delivery to a verified idle Code worker. Project
the original input and reply from the conversation transcript. If the
transport is unavailable before a prompt can be submitted, try the existing
Accessibility (AX) sender once within the same provider queue, operation,
attachment preparation and delivery guard. Recheck the session binding,
authorization and pending sends. Require AX permission, quiet input, exact
native selection, navigation restoration and native delivery evidence.

Keep busy, untrusted or ambiguous workers, invalid content, cancellation,
and provider decisions as hard stops. Once the prompt may have been written,
retain the original peer receipt and reconcile it without AX replay.
Use native inspection and response for desktop approvals and question
cards regardless of peer availability. Keep CLI-owned interactions on
their existing connection. Do not register hooks or change Claude settings.

During installed acceptance, Claude's AX tree exposed the exact
question and two checkboxes. Each checkbox had a single accessible name
combining the option label and its full description. The previous literal
label check timed out before the first press. Extend [0465](0465-claude-question-page-readiness.md)
with a Claude profile opt-in for this exact combined name on choice
controls, retaining unique form, distinct option and live page checks.
Keep action buttons and other providers on their existing rules.

On the first installed fix, selecting a single-choice checkbox moved
directly to the next page. Reading the previous form again stopped the
operation. A separate observation confirmed that choosing the last option
changes Skip to Send all, with neither choice submitted yet. For this
paged checkbox layout, advance by one choice only when a further question
exists, then bind the next form afresh. Require the final enabled submit
command on the last page. Preserve explicit Next for radio and multiple
selection pages. Never use an answer option as a footer command.

## Alternatives

A second RPC could race the original receipt. Retrying on every error could
duplicate a prompt or turn a provider refusal into a user submission.
Opening AX preemptively would navigate the desktop on healthy peer sends.

The first debug daemon run overflowed a task stack when the nested navigation
future was stored inline. Construct it lazily and box only the fallback
future, keeping the normal RPC path small ([0226](0226-task-local-scopes-are-plain-functions.md)).

## Consequences

A failed connection may now navigate Claude and require AX access. The
desktop grant and Locked Use rules still apply. A missing receipt can
still require a user to check the conversation.

## Verification

Test local transport failures, invalid peers, prompt submission and receipt
uncertainty, AX admission and one-shot dispatch. Check the paired QA
conversations for peer delivery and structured AX interactions. Record
installed build evidence separately from local source checks.
