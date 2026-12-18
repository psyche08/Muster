# ADR 0480: Fall back to Accessibility before Claude peer submission

- Date: 2026-12-13
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted. Amended by [ADR 0524](0524-locked-control-and-standing-unlock-start-on.md):
  a busy worker is not a hard stop; the send queues through AX)
- Domain: desktop-send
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

The combined checkbox-name test reproduced the original miss. Local
tests cover a missing socket, a listener that has closed, a live socket,
unsafe endpoints, eager or repeated AX delivery, an attempted write,
explicit paging, automatic single-choice paging and final submission.
The agent, platform and daemon library suites and worktree preview RPC
test passed 1,405 tests with 25 ignored. Two Locked Use timing tests
failed during a concurrent release build. Both passed in isolation and
the full daemon suite passed with three test threads and default stacks.
Clippy passed with warnings denied.

A signed macOS pilot at 50331d76 passed signature verification, staged
installation and paired RPC confirmation. The first diagnostic form
required separate AX actions to finish. On a fresh two-page form the
installed pilot accepted a peer prompt in the original conversation,
then a single paired response selected both options and activated the
final button through AX. The provider recorded one matching tool result
and one exact reply. The sibling conversation recorded neither the
prompt nor the reply. Both workers returned to idle.

The test account's automatic permission mode allowed the synthetic file
operations without a card. No live approval was exercised. Socket failure
was tested with local fixtures. No live worker connection was disrupted.
The physical phone was disconnected. No mobile build or public release
was made.
