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
may spend the operation's advisor turn on fresh window metadata. An
application object returned as its own window is no window. Recheck
the process, console, input and operation across the wait. Never switch
Spaces or activate the app. Stop for lost permission, a lock, dialogs
or minimized windows. Keep the original binding once established.

Only after local opt-in may a foreground Codex or Claude failure attach
one in-memory JPEG to that advisory request. Require existing screen
capture permission, a live uncovered console, a stable signed foreground
process and a unique visible window matching the inspected title. Skip
incomplete AX snapshots, secure fields and dialogs. Bound capture time,
edge length and bytes. Never request a display image or persist frames.
Treat all visible content as untrusted evidence. The same limited tool
parser and single-turn budget apply. A missing image leaves text recovery
available.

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

The same creation turn can inspect a compact form whose old project
selectors retain a local selection (ADR 0007). Open only its Location
control and read the selected row from its own list. Close the same
dialog without pressing any option. No recovery is allowed after a new
input, a conflicting location, or a change of route.

On the registered Codex project route only, if the four-second advisor
deadline expires during the disclosure or Location inspection, use Form
for that same turn. Recheck the live operation, console, input and
pre-submission state. The controller still has to prove the entire
project binding. A returned refusal, error or invalid tool stops recovery.
Record the timeout separately from a model-selected tool.

## Verification

Test task binding, cancellation, background isolation, one turn per
operation and no replay. Check creation, session operations and gateway
outcomes separately on a paired installation.

## Amendments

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
