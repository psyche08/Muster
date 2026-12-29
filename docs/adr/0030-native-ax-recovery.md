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

Before a session window binds, an empty or transiently unreadable frame
can request fresh window metadata. An
application object returned as its own window is no window. Recheck
the process, console, input and operation across the wait. Never switch
Spaces or activate the app. Stop for lost permission, a lock, dialogs
or minimized windows. Keep the original binding once established.

### Recovery during a native prompt

For Codex and Claude sends and new conversations, consult the built-in
AX agent at a failed read while the controller still owns the operation.
A transient failure during recovery, or a later failure in the same
operation, can request another read. Allow up to two turns per stage
and eight before submission, plus a separate receipt check. Other
operations keep the single turn and background rate limits. The external
AX add-on still cannot drive provider apps.

Share seven seconds of model wait across the operation. Reserve at least
the last two seconds of a known console grant for controller work.
The model can only select a read offered for this stage. On timeout,
exhausted wait budget or a transient transport or upstream server failure,
use the stage's local read after rechecking admission. A refusal, invalid
reply or unavailable configuration ends advice. Keep each turn serialized
across blocking workers and log the stage, attempt and timing.

If the renderer refresh itself fails after dispatch, still inspect the
destination under the same checks. A destination or receipt turn can use
up to 1.25 s within the shared budget. Verification retains its own
read-only turn when the model budget is spent.

A dispatched navigation permits observation of the destination only.
A failed focus, clear or draft write may have taken effect. Require
positive evidence before continuing and never replay the failed edit.
When AXValue differs only in whitespace, a complete AXStringForRange
read can establish the exact echo. Whitespace equivalence alone cannot.
A possible submit permits only checking the existing receipt.

Only after local opt-in may a foreground Codex or Claude failure attach
one in-memory JPEG to that advisory request. Require existing screen
capture permission, a live uncovered console, a stable signed foreground
process and a unique visible window matching the inspected title. Skip
incomplete AX snapshots, secure fields and dialogs. Bound capture time,
edge length and bytes. Never request a display image or persist frames.
Treat all visible content as untrusted evidence. Allow a single capture attempt across the entire operation, including
later stages and timeouts. All further requests use text metadata. The
same tool parser, admission checks and time budgets apply.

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

If a single draft-free Codex window has no usable project or picker
route and its navigation landmark has a collapsed Projects heading,
ask once during creation. The controller re-reads the section. It may
press that disclosure once, use one exact registered project action
inside the section and restore the disclosure before any draft. The
advisor cannot choose a project, press Send or restart the operation.

The same creation operation can inspect a compact form whose old project
selectors retain a local selection (ADR 0007). Open only its Location
control and read the selected row from its own list. Close the same
dialog without pressing any option. No recovery is allowed after a new
input, a conflicting location, or a change of route.

A local Form read after an advisor timeout still requires proof of the
entire registered project binding. Record local decisions separately
from model selections.

## Verification

Test task binding, cancellation, background isolation, consecutive
failed reads, per-stage and total limits, alternate echo evidence and
one dispatch. Check creation, session operations and gateway outcomes
separately on a paired installation.

## Amendments

- 2026-12-29 — Keep verifying through a failed refresh and allow more model latency. Verify exhausted budgets, authorization loss and no replay with paused time.

- 2026-12-27. Keep one optional capture opportunity across all recovery
  turns. Repeating capture after a timeout could expose more window
  content. Test that another stage and a retry cannot acquire it.

- 2026-12-27 — An earlier lookup exhausted recovery before a later
  composer or Send failure. Bound advisor turns by stage and operation,
  reserve receipt verification and continue only from verified controls.
  Regression cases cover repeated lookup failures, stale input, deadlines,
  ledger changes and the single navigation press. Installed delivery
  still requires separate paired acceptance.

- 2026-12-25. Allow an optional window image to diagnose a failed native
  step. Verify provider and stage restrictions and the image envelope in
  unit tests. Live capture requires opt-in and Screen Recording access.

- 2026-12-23 — Repeated advisor timeouts prevented even reading the
  project list. Keep the same deadline and restrict the local Form
  decision to project creation. Test the deadline, delivery changes,
  untrusted tools and the single-turn limit.

- 2026-12-23 — Handle window loss before selection so recovery can look
  for the frame before receipt verification. Tested recovery, changed
  input and non-retryable frame states.

- 2026-12-23. Move the recovery decision before navigation for a hidden
  project action. A final receipt scan cannot reveal a missing route.
  Check a visible action and a collapsed section separately on device,
  including the number of provider turns.

- 2026-12-23. Use the existing Form inspection to confirm live execution
  when Codex retains a prior local selection. Verify on the paired host
  before claiming acceptance.
