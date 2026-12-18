# ADR 0343: Snapshot-first Accessibility engine with one port per target process

- Date: 2026-11-27
- Status: Superseded by [ADR 0006](../0006-accessibility-control.md) on 2026-12-18 (was: Proposed; failure census and design recorded, implementation not started.
  The page rows of a page without a landmark (`sidebar::page_rows`, CatDesk's
  list) are superseded by [ADR 0447](0447-remove-catdesk-support.md))
- Domain: ax-control
- Related: ADR 0007, ADR 0010, ADR 0017, ADR 0018, ADR 0020, ADR 0027,
  ADR 0045, ADR 0055, ADR 0056, ADR 0058, ADR 0062, ADR 0091, ADR 0093,
  ADR 0095, ADR 0115, ADR 0129, ADR 0131, ADR 0194, ADR 0208, ADR 0216,
  ADR 0220, ADR 0307, ADR 0341, `docs/AGENT_CONTROL_DESIGN.md` §8,
  `docs/architecture/agent-halo.md` §3.6.4

## Context

Operations on the ChatGPT app (Codex mode and Chat mode) and the Claude app
(Code mode and Chat mode) keep failing through Accessibility (AX). Orca was
expected to be next; ADR 0340 has since given it a route of its own, with no
Accessibility.
Earlier ADRs each repaired one observed failure. ADR 0093 proposed a shared
Rust AX executor and ADR 0095 built its navigation part; the rest of the AX
code still decides inside `muster-platform` on live elements. This ADR records
a census of the failures, the state of the code, and one mechanism for every
AX flow. It is the implementation ADR for the AX executor of ADR 0093 and
`AGENT_CONTROL_DESIGN.md` §8.

### Evidence base

| Source | Period | Notes |
|---|---|---|
| Archived daemon log, Mac-B | 2026-09-25 to 11-16 | 21 MB |
| Archived daemon log, Mac-C | 2026-09-26 to 11-16 | 15 MB |
| Current daemon logs, Mac-A, Mac-B, Mac-C | 2026-11-16 to 11-27 | read in place, read-only |
| Operation ledgers, Mac-A, Mac-B, Mac-C | all rows | counts by kind and status only |
| Local AX dumps of both apps | 2026-11-27 | unlocked Mac-A, not committed |
| ADRs, `docs/validation/`, `AGENT_CONTROL_DESIGN.md` | | |

Mac-A, Mac-B and Mac-C are labels local to this ADR. On 2026-11-27 all three
ran macOS 27.2.1, Muster 1.1.48 and ChatGPT 26.1120.50957. Claude was
6.28899.6 on Mac-A and Mac-C and 7.37095.0 on Mac-B. Orca 1.4.278 is installed
on Mac-B only.

Limits of the evidence, which every number below inherits:

- No AX module ever logged at ERROR. Every failure is a WARN or INFO line.
- Provider app versions were never logged, and the Muster build changed almost
  daily (about 119 distinct builds per host). A change on a date cannot be
  pinned on an app update, a selector drift or a localisation.
- The log does not say whether a window was minimised, occluded or on another
  Space, why a cached surface went stale, why a sidebar had no match, or
  whether an unknown send was delivered.
- Most handler lines carry no mode. Code mode versus Chat mode is inferred
  from the session id shape.
- Step traces (`AX diagnostic`) exist on 26 days only.
- The current-log period includes 2026-11-16, the last day of the archived
  logs, so that day is counted in both tables for Mac-B and Mac-C.
- Many lines are one operation retried by its requester. Counts are lines
  unless they say "operations".

### Census: outcomes by operation

Ledger rows, all time, all routes (the ledger does not separate AX from other
routes for `agent.send`):

| Operation | Host | Applied | Rejected | Unknown |
|---|---|---:|---:|---:|
| `agent.send` | Mac-A | 838 | 93 | 15 (+3 pending) |
| `agent.send` | Mac-B | 268 | 62 | 21 |
| `agent.send` | Mac-C | 196 | 38 | 17 |
| `agent.respond` | Mac-A | 160 | 60 | 5 |
| `agent.respond` | Mac-B | 89 | 58 | 2 |
| `agent.respond` | Mac-C | 12 | 35 | 0 |
| `agent.native_create` | Mac-A | 99 | 309 | 12 |
| `agent.native_create` | Mac-B | 4 | 5 | 0 |
| `agent.native_create` | Mac-C | 12 | 25 | 0 |

A send that fails while Muster is still selecting the session is refused
before these rows show an AX stage, so the ledger understates navigation
failures. The stage tables below come from the logs.

### Census: failures by app, operation and stage

Archived logs, 2026-09-25 to 11-16 (Mac-B / Mac-C). "Codex" is the ChatGPT app
in Codex mode; "Claude" is the Claude app in Code mode.

| Class | Stage | Mac-B | Mac-C | App split and notes |
|---|---|---:|---:|---|
| Cached surface stale, rescanned (INFO, recovered) | identity check | 24,701 | 16,385 | Mac-B: 23,636 Codex; one session rescanned 20,365 times at a 1.2 s cadence on 10-08 and 10-09 |
| Session scan stopped at 4,096 nodes | background observation | 1,173 | 16,086 | all Codex; every 3.5 s from the poll loop; 11-02 to 11-11 |
| Control scan stopped at 4,096 nodes | background observation | 0 | 182 | Codex |
| Scan stopped at the 2 s time limit | scan | 35 | 85 | Mac-B: 33 Claude. Mac-C 10-28: 237 to 1,790 nodes in 2 s, 32 scans with no web area |
| Node read failed, -25202, walk repeated | scan | 29 | 45 | all recovered within three walks |
| -25204 / -25212 | scan | 0 / 1 | 2 / 0 | |
| Sidebar: no row matched | select | 47 | n/a | 0 matches each time; never a true ambiguity |
| Sidebar: no navigation area | select | 14 | n/a | |
| Pressed row never showed its session in 3 s | verify selection | 16 | n/a | |
| Desktop changed after session preparation | attach | 34 | 24 | mostly the week of 11-02 |
| Session not open in the app | attach | 12 | 11 | |
| Duplicate views of one session | scan | 0 | 14 | one Codex session, "4 views", 10-27 |
| Composer or Send not found or ambiguous | locate controls | 24 | 12 | six times "found 2" |
| Draft readback not exact after 4 s | draft echo | 43 | n/a | Codex 34 of 163 attempts, Claude 9 of 139; saw empty 22, different 13, placeholder 7; `composer_changes=0`; none after 10-22 |
| Local input or control guard stopped the operation | any | 72 | 42 | by design |
| Receipt missing after the press | receipt | 7 | 7 | then 18 / 16 refusals from the unconfirmed-write latch |
| Question controls not found in time | respond | 36 | 18 | |
| Question editor or focus refusals | respond | 14 | 8 | |
| Creation refused | create | 8 | 25 | Mac-C clustered on 10-27 and 10-29 |
| Locked Use watchdog or cover stopped the operation | any | 38 | 492 | outside this ADR's scope |
| Accessibility permission not granted | any | 2 | 8 | |
| Process restarted or signature changed | any | 0 | 4 | |

Current logs, 2026-11-16 to 11-27:

| Class | Stage | Mac-A | Mac-B | Mac-C | Notes |
|---|---|---:|---:|---:|---|
| "No usable desktop session window" | select | 2,654 Claude, 465 Codex lines | 3 | 10 | 25 distinct operations on Mac-A; the rest are repeats from callers without an operation id |
| "did not expose this session in its sidebar" | select | 169 send operations (Claude), 4 (Codex), 82 inspection lines | 3 + 27 | 3 + 20 | |
| "cannot uniquely select (complete=false)" | select | 109 send operations | 0 | 0 | Claude; the scan was incomplete |
| Control scan stopped at 4,096 nodes | observation, select | 1,150 lines (Claude) | 0 | 18,591 lines (Codex) | 11 operations refused on Mac-A |
| Session scan stopped at 4,096 nodes | observation | 0 | 275 | 845 | Codex |
| Scan stopped at the 2 s time limit | scan | 24 | 0 | 0 | |
| -25202 walk repeated / -25204 | scan | 58 / 4 | 17 / 0 | 4 / 0 | |
| Send reached the composer and was confirmed | receipt | 243 Claude, 44 Codex | 40 Codex | 4 Claude, 10 Codex | |
| Send stopped between composer and press | draft stages | 11 Claude, 3 Codex | 1 | 1 | |
| Receipt missing after the press | receipt | 11 Claude, 3 Codex | 2 | 0 | |
| Question panel not located in time | respond | 11 (+1 unknown) | 0 | 0 | Claude |
| Creation: Accessibility step timed out or form incomplete | create | 29 | 0 | 0 | Claude |
| Creation refused by foreground policy | create | 117 | 0 | 0 | policy, not AX (ADR 0220) |
| Creation refused: folder or project not listed | create | 16 | 0 | 0 | data, not AX |

Coverage gaps: the ChatGPT app's Chat mode appears only as returns to Codex
mode (53 started, 48 ready on Mac-C) and five unsupported-catalog lines on
test targets. The Claude app's Chat mode has no failure line at all. CatDesk
has none. Those modes are barely used through Muster, so the census cannot
say they work.

### What the census shows

1. **No single root cause.** The classes above have different causes and
   moved over time. Draft readback dominated until 10-22 and has not been seen
   since (38 later attempts on Mac-B, one failure on Mac-A and one on Mac-B
   after 11-16). The cause of that drop is not established; a Muster build
   dated 10-23 lines up with it, but sends also became rarer.
2. **Today most failures happen before the composer is touched.** On Mac-A
   since 11-16 about 300 distinct send operations failed while selecting the
   session, against 287 sends that reached the composer. Of those that reached
   it, 91% were confirmed, 5% lost the receipt and 4% stopped before the press.
3. **The tree-size limit is still the largest log volume**, and it moved to
   Codex: 18,591 control-scan stops on Mac-C in eleven days. ADR 0307 gave
   only Claude region rules and said to revisit Codex when this appeared.
4. **Background observation repeats a walk that cannot succeed.** The poll
   loop repeats a full scan every 1 to 3.5 s for hours, with one WARN each.
   On Mac-C this was about 107 minutes of AX walks in the archived period.
   These walks share the target's AX channel with user operations.
5. **Cached element references go stale constantly.** 41,086 recovered
   rescans show that a retained `Surface` rarely survives. The recovery is a
   full application walk plus a control walk.
6. **A "0 matches" sidebar result has several possible causes** that the log
   cannot separate: a virtualised or collapsed list, a title that the row
   grammar rejects (ADR 0010, ADR 0213, ADR 0224), a scan cut short, or a
   renderer that has not built the list. Evidence for any one of them is thin.
   One hint of selector drift: on Mac-B, after Claude 7.37095.0 was installed
   on 11-25, 32 of 36 sidebar reads found no candidate row, against 3 of 27
   before. The trace line has no provider field and the sessions may really
   have been absent, so this is a lead to check with a recording, not a
   finding.
7. **A slow or empty tree is a state of its own.** Scans that read a few
   hundred nodes in 2 s, or find no web area, mean the app's AX tree was not
   ready. The engine has no name for that state, so it surfaces as "no usable
   window", "not open in the app" or a time limit.
8. **Error classes are lost before they reach the caller.** Example:
   `session_window::selected` reads `AXWindows` with `unwrap_or_default()`, so
   a failed read and an app with no windows both become "No usable desktop
   session window". Only walk-level node reads keep their AX code.
9. **Chromium behaviour that no document explains** remains: a sidebar press
   that does not switch the view (ADR 0007), Claude ignoring `AXPress` on
   Submit (ADR 0017), Codex ignoring writes to its question field (ADR 0098).
   This ADR does not claim to fix those; it makes each one a named, recorded
   failure class.

### State of the code

- `muster-platform::macos::ax::Element` wraps one `AXUIElement` with a 0.25 s
  messaging timeout. Walks cost two IPC calls per node, or one for the batched
  control walk. Limits: 4,096 nodes, 2 s, 4,096 children.
- **Nothing serialises AX calls to one process.** The poll loop of every
  attached controller, interaction refresh, discovery and user operations all
  call the same target from different `spawn_blocking` workers.
- **Selectors are evaluated twice**: on live elements (`impl AxQuery for
  Element`, one IPC per attribute, used by Code mode) and on `AxTree`
  snapshots (Chat mode, tests). Fixtures prove the snapshot path only.
- **Element references are cached across operations**:
  `NativeAppController.surface`, the model-option list, and the window hint.
  `check_identity` revalidates the cache and rescans on failure. While the
  screen is locked it returns early and trusts the retained elements.
- **The send state machine lives in the platform crate** (`native_app.rs`,
  3,365 lines): prepare, focus, clear, write, echo, validate, receipt. Its
  policies were moved to `muster_agent::native_send`, but the sequencing,
  retries and error mapping are platform code. The echo loop runs a full
  surface scan every 50 ms.
- **Per-app branches in the platform crate**: about 25 comparisons with
  `"codex"`, `"claude"` or `"catdesk"` in `native_app.rs`, `native_create.rs`,
  `navigation_restore.rs` and `session_window::scoped`.
- **Three different budget mechanisms**: `native_scan::repeat_scan`,
  `native_step::Step`, and ad hoc loops with `thread::sleep`.
- **Errors** are `muster_agent::Error` variants built from message strings at
  the failure site. Whether a failure may be retried is decided separately at
  each site.
- **Activation**: `enable_manual_accessibility` sets `AXManualAccessibility`
  and `AXEnhancedUserInterface`. No ADR measures its effect, and readiness
  after it is not awaited as a step.
- The shared pattern this ADR generalises already exists twice:
  `native_navigation::Host` (ADR 0095) and Chat mode's snapshot, decide and
  press flow, which also runs on Windows.

### Baseline test failure assigned to this work

`musterd --test attachments`
`platform_without_desktop_control_never_selects_through_accessibility` fails
on the integration branch at 249d00d4. Reading the code gives this cause; it
has not been confirmed by a run. Commit 1a5760bb added a macOS-only block to
`hold()` in `musterd/src/agent_bridge.rs` that reads the host's real
foreground window through `muster_platform::macos::input::quiet_foreground`
before asking the injected platform whether it drives the desktop. With the
test's platform, and the Claude app frontmost on the build Mac, that call
returns "The foreground window is unavailable" before `chat_options` can
refuse for lack of desktop control. This is a defect in the product code, not
in the test: a platform without desktop control must not read the host's
Accessibility state. The fix is to make that block conditional on
`drives_desktop(...)`. The file belongs to another workstream.

## Decision

Replace per-flow, live-element AX code with one engine. The platform crate
reads bounded snapshots and performs single, revalidated actions. Shared Rust
decides everything else on the snapshot.

### D1. One AX port per target process

`muster-platform::macos` gets one AX port for each target process. Every
bounded walk of that process takes a turn at the port, and one walk runs at a
time.

- A walk carries a priority (user operation, interaction refresh, background
  observation, discovery). The most urgent waiting walk runs next.
- A walk checks for a more urgent waiting walk between nodes. A background or
  discovery walk then steps aside, lets it run, and resumes where it stopped.
  It does not restart and does not report a failure: stepping aside is not a
  new way for a walk to be incomplete.
- Time spent waiting for a turn is not charged to the walk's own time budget.
- Every wait is bounded (2 s for an operation's first turn, 4 s for a
  background walk's, 2 s to resume). A walk whose wait runs out proceeds
  beside the holder, which is what every walk did before the port. The port
  can therefore delay a walk and can never refuse one.
- The port is a gate taken on the calling thread, not a worker thread. An
  operation's console check, delivery record and navigation worker are bound
  to its thread and task (`control_guard`), and the existing call sites pass
  borrowing closures. Moving walks to a worker would have to carry all of
  that across; the gate gives the same ordering without it. A walk started
  from inside another on the same thread shares the outer walk's turn.
- The ordering is decided in `muster_agent::ax_engine::port` (pure, tested on
  any host). The platform keeps the per-process registry and the calling
  thread's priority, which is "operation" unless the caller says otherwise.
- The periodic observation of a session backs off after consecutive failed
  looks: 3 s, 6 s, 12 s, then 15 s, reset by a look that finds the session,
  with one log line per run of failures. The ceiling is 15 s and not longer
  because the displayed state of a session the user returns to recovers only
  at the next look. An operation never waits on this; it resolves the
  session itself.
- Deadlines per request, a per-request messaging timeout and one shared
  observation per process need the capture plans of D2 and the host of D8.
  They arrive with step 5a, which also replaces the per-controller poll.
- The port is not a queue of business operations: admission, the provider
  queue and Locked Use stay where they are, above it.

**Polling CPU follow-up (2026-11-29).** Sampling the installed
`ce6456ca` process found `poll_loop → check_identity → Element::contains`
in both child reads and CFEqual. The installed and integrated membership
paths materialized every sibling to confirm one child, then used a linear
visited list in the bounded breadth-first fallback. Apply the same CFHash
and CFEqual rule as the capture walk to the fallback, check child
membership on borrowed proxies, and distinguish AX's explicit invalid
target error from an unavailable parent. An invalid intermediate ancestor,
missing edge or unreported parent still takes the bounded fresh scan.
Poll cadence, the complete observation and the post-snapshot identity
check continue to apply. A cached membership result across polls would
miss replacements and is unsuitable.

Verify invalid-target and invalid-intermediate cases separately. On the
same unlocked device compare both implementations against the same live
window, web area and composer, including an absent member, reporting
wall time, process CPU time and answer agreement. Separately compare
daemon CPU and sampled stacks under the same observation workload before
and after installation. The ignored macOS test
`session_membership_cpu_on_device` uses `MUSTER_SURFACE_TEST_PROVIDER`,
`MUSTER_SURFACE_TEST_SESSION` and, for a title-keyed app,
`MUSTER_SURFACE_TEST_TITLE`. Its six counterbalanced rounds per pair report
total microseconds. A test-process comparison measures only membership.

**Device measurements (2026-11-29).** The read-only membership comparison
ran six counterbalanced rounds per pair on the same displayed session and
retained handles. Every result agreed with the expected membership in
both implementations. Times are totals across the six calls per implementation.

| Membership query | Result | Before CPU (µs) | After CPU (µs) | Before wall (µs) | After wall (µs) |
|---|---|---:|---:|---:|---:|
| Window contains the session view | Present | 1,032 | 759 | 5,843 | 4,598 |
| Session view contains its composer | Present | 2,403 | 2,724 | 8,367 | 10,349 |
| Session view contains its enclosing window | Absent | 219,629 | 78,542 | 988,337 | 744,056 |

The absent-member lookup used 64% less CPU. The composer lookup used
more CPU and wall time in this run.

The installed daemon was measured separately on the same machine with
the same sampling script. Each sample is a 50-second mean, with 100%
equal to one CPU core. The old build `ce6456ca` averaged 18.0%. The
first sample after installing `35983f7f` averaged 22.0% and overlapped
the restart and a large transfer from another machine. After the transfer
ended, two further samples averaged 11.6% and 11.4%. Their mean of
11.5% was about 36% below the old sample. The two installed revisions
also differ in other integrated changes, so the daemon measurements
cannot isolate the contribution of membership checks. The same-handle
comparison above isolates the change to those checks.

The affected library suites passed with 744 agent tests and 49 platform
tests. These counts exclude duplicate reporting of subprocess tests.

### D2. One capture format, read under a plan

A capture is an `AxTree` plus its stop reason, node and time counts, the
frame it was taken in, and an epoch. The facts the live path reads today and
`AxNode` does not hold (`focused`, tri-state `enabled`, later `minimized` and
`main`) sit beside the tree, one entry per node, so that one capture serves
every resolver. `AxNode` itself is unchanged: the Windows adapter builds it
too. The platform's walk and the replay of a recording assemble a capture
through the same builder (`ax_engine::capture`).

Shared Rust gives the platform a capture plan: the attribute set and a
pruning visitor over node facts, built from the profile's region rules. The
platform has no profile knowledge. Three plans replace today's walks:

1. **Frame**: application, windows, and web areas with their keys. A few
   dozen nodes. It names the window state and the readiness state (D5).
2. **Region**: one subtree chosen from the frame, such as the composer
   region, the session list, a question panel or a queue. Skipped regions are
   recorded as skipped.
3. **Diagnostic**: the full tree up to the diagnostic limit, never used for a
   decision.

A selection still requires a complete capture of its region and exactly one
match (ADR 0056, ADR 0307). The 4,096-node ceiling is not raised. Region
rules that Claude has (`outside_main`, `skip_panels`, `transcript_regions`)
become available to every profile, and Codex gets rules from the
`codex-desktop-long` recording and one new recording of a session that hits
the limit.

### D3. Decisions on the snapshot only

A new `muster_agent::ax_engine` module family holds pure resolvers from a
capture to a decision: session surface and view choice, composer, send and
stop controls, session rows, approval cards, question forms, queue rows,
pickers and creation forms. They use the one selector interpreter on
`AxNode`. `impl AxQuery for Element` is deleted once its last caller is gone,
and `agent-halo.md` §3.6.4 is updated to say so. Every fixture then exercises
the code that runs in production.

### D4. No element reference outlives its capture

A `NodeRef` names a node of one capture. The platform keeps the matching
elements only as long as that capture is held. An action is two steps on the
port, with nothing else interleaved:

1. **Arm**: re-read the target in one batched call and compare its
   fingerprint (role, labels, enabled state) and its ancestry to the bound web
   area with the capture. A mismatch is a transient `Stale` and nothing is
   performed.
2. **Fire**: Shared Rust runs its final guards, calls
   `control_guard::delivery_attempt()` where the action may deliver, and the
   platform performs exactly one `AXUIElementPerformAction`, value write or
   posted key pair.

The controller's cached `Surface`, cached option elements and window hint
elements are removed. Each operation starts from a fresh frame. A locked
screen without a Locked Use transaction is the definite state `ScreenLocked`
(ADR 0131), not a reason to trust retained elements. Echo and receipt waits
take fresh region captures, because a stale but living composer answers reads
with old values.

### D5. Readiness and activation are a step

The frame capture classifies the target: `NoProcess`, `ScreenLocked`,
`NoWindows`, `OnlyMinimized`, `NoWebArea`, `WebAreaEmpty`, `Ready`. A failed
read of `AXWindows` is an error with its code, never `NoWindows`.

When the frame is not `Ready` and the cause may pass, the engine runs a
bounded readiness step: set `AXManualAccessibility` and
`AXEnhancedUserInterface` again, issue the read-only hit-test nudge (ADR
0007), and re-capture the frame with backoff inside the step's budget. A
frame that stays unready is the transient failure `TreeNotReady`, reported
with the last state. Background paths still never activate, raise or open
anything (ADR 0205, ADR 0220). Window choice keeps ADR 0058, ADR 0208 and
ADR 0216.

The step depends on who looks (`surface::Look`). Every look that finds an
unbuilt tree sets the two attributes and issues the hit test; only a caller
that waits for an answer also pauses and looks again:

| Look | Callers | Unbuilt tree | Lookup out of time (D13) |
|---|---|---|---|
| `Settle` | attach, every operation and its refreshes (walks at priority `Operation` or `Refresh`) | nudge, then two further looks after 100 ms and 250 ms | one further look at once |
| `Poll` | the navigation host's `surface`, `native_surface_ready` | nudge, no pause: the caller's next poll is the further look | one further look at once |
| `Once` | the periodic observation of an attached session and discovery (priority `Observation` or `Discovery`) | nudge, no pause: the next period is the retry; logged at debug | none: the next period is the retry |

The effect of the two activation attributes on each app is measured as part
of acceptance (see Verification), because no document records it.

### D6. `AXObserver` is a wake-up hint at most

Decisions come only from captures. Notifications may later shorten a wait by
waking a bounded capture early; polling stays, as `AGENT_CONTROL_DESIGN.md`
§8 requires. Observers are not part of the first implementation. The census
shows no failure that needs them, and Chromium's notifications are not
reliable enough to be evidence.

### D7. One failure taxonomy

Every engine failure is an `AxFailure` with:

- a **class**: `Transient` (nothing was changed; the step may repeat inside
  its budget), `Definite` (the operation cannot proceed and nothing was
  delivered), or `UnknownOutcome` (a delivering action may have happened);
- a **kind**, such as `Stale`, `NodeRead`, `NodeLimit`, `TimeLimit`,
  `TreeNotReady`, `ScreenLocked`, `NoWindows`, `NotFound`,
  `Ambiguous`, `IncompleteRegion`, `DraftMismatch`, `LocalInput`,
  `BindingChanged`, `ReceiptMissing`, `PermissionMissing`;
- the **stage**, and the **AX code** when there is one.

Rules: a transient failure is repeated only by the step that saw it and only
inside that step's budget; nothing is repeated after `delivery_attempt()`;
`NodeLimit` and `TimeLimit` are never repeated for the same plan (ADR 0056).
One `Step` type carries every budget, with `control_guard` checked before and
after each read (ADR 0194).

`AxFailure` maps onto the existing `muster_agent::Error` variants, so the
`Controller` trait and the `Error` enum keep their signatures. Each failure
writes one structured line with the operation, provider, mode, stage, kind,
class, code, node and time counts, frame state, and the app's bundle version,
which closes the gaps listed under "Limits of the evidence".

### D8. State machines move to Shared Rust

Send, clear, navigation (already there), approval responses, question
answers, model options, queue actions, organisation, creation, interruption
and the Chat mode flows become async functions in `muster-agent` over one
trait:

```text
AxHost: frame, capture(plan), arm(node) -> Armed, fire(Armed, action),
        nudge, reassert_activation, input_generation, process_state,
        lock_state, now
```

`muster-platform` implements `AxHost` on the port. A `ReplayHost` in
`muster-agent` tests implements it from recorded dumps with a script of
changes and injected faults, so each state machine runs on Linux CI.
`native_navigation::Host` is folded into `AxHost`.

### D9. Diagnostics are captured at the failure

On a `Definite` or `UnknownOutcome` failure of a user operation, and on the
first failure of a background episode, the engine writes the captures it
decided on to a bounded ring directory in the fixture dump format. Redaction
runs in Shared Rust before anything touches the disk, with the rules of
`redact-ax-dump.py`: structure, roles, DOM identifiers and profile strings
are kept; other text becomes stable placeholders. The ring is size- and
rate-limited. A captured failure can then be reviewed and added as a fixture.

### D10. A new Electron app needs profile data only

The per-app branches in the platform crate become profile fields: window
scoping, session-list anchors and unavailable-state markers, row key kind,
the mode gate, creation form description, question editor behaviour, and the
diagnostic vocabulary. A test fails when an engine module or a
`muster-platform::macos` AX module contains a provider name. An app that
offers no interface of its own then plugs in with a `[controls]` table and
recordings. Orca is not such an app (ADR 0340).

ADR 0341 (provider registry and session routes) leaves these branches to this
work. Their destinations:

| Branch today | Destination |
|---|---|
| `profile::App::requires_exact_navigation` (`== "claude"`) | a `[controls.sessions]` field, `title_fallback = false`, read by the navigation machine |
| `session_window::scoped` (`"claude" \| "codex"`) | a `[controls]` field, `window_scope = "session"`; the frame applies it |
| `native_app.rs`: Codex page rows, the Claude sidebar-only path and unavailable alert, the resolver choice | `[controls.sessions]` fields for the row key kind, the list anchors and the unavailable marker; the web-area key rule comes from the profile's session key table |
| `navigation_restore.rs`: resolver by provider, Claude empty-list case | the same session key table; an `empty_list_is_home` field |
| `native_create.rs` and `native_create/` (about 30 comparisons) | a `[controls.create]` table: new-page selector, empty-form marker, project or folder picker description, background route kind, route URL template; the creation machine in `muster-agent` interprets it |
| `macos/native_chat.rs`, `muster-platform/src/native_chat.rs` | already driven by `[chat]`; the remaining provider checks move into `[chat]` fields in step 9 |
| `muster-platform/src/windows/provider.rs` | not touched by this work; it cannot be built on the available Mac |

Each field is mandatory for a profile that declares the capability it serves,
as ADR 0091 did for `separate_conversation_views`, so a new app cannot inherit
another app's layout by omission.

### D11. The binding is the port's identity, not a new stored object

ADR 0341 leaves the `Binding` of `AGENT_CONTROL_DESIGN.md` (process identity,
start generation, adapter epoch) to this ADR. It is implemented inside the
engine and not persisted:

- process identity and start time are the key of the `AxPort`, checked when
  the port is opened and again at Arm;
- the adapter epoch is the capture epoch of D2; a `NodeRef` or an `Armed`
  action from an older epoch is refused;
- the verified-surface token of ADR 0095 keeps its meaning and carries the
  port identity and the frame epoch it was proven in.

No ledger column or wire field is added. If a later ADR needs a durable
binding for restart recovery, it can store these three values.

### Invariants kept

Nothing in this design relaxes the engine rules of `agent-halo.md` §3.6.4:
process signature and start-time binding; the user-input generation check;
an empty draft and exact readback before submitting; `control_guard`; one
press per delivery attempt; no replay after an unknown write; a receipt
confirms a send; the Locked Use authorisation chain and relock; the target's
AX allowlist. Arm and Fire add a check before each action and remove none.
Blocking AX work stays registered and drained before relock; the port's
worker is part of that drain. Locked Use itself is not changed.

### Failure class to fix to test

| Class | Fix | Replay test |
|---|---|---|
| Background scan storms at the node limit | D1 shared observation and backoff; D2 region plans; Codex region rules | long Codex and Claude recordings: region capture completes under the ceiling; an unchanged frame is not re-captured at the poll cadence |
| Control scan over the limit during an operation | D2 region plans | files-panel and long-transcript recordings resolve one composer |
| Time limit with few nodes; no web area | D5 readiness step, `TreeNotReady` | script: skeleton tree, then full tree, resolves inside the budget; a tree that stays a skeleton fails as transient with its state |
| "No usable desktop session window" | D5 frame states; read errors keep their code | scripts for no windows, only minimised, read error, locked |
| Stale cached surface | D4 no cached references | script replaces the web area between operations; next operation succeeds without a recovery path |
| -25202 during a walk | D7 transient `NodeRead` inside the step budget | fault injection on a node read; three walks at most |
| Sidebar row present but not matched | link rows are label-read (fixed before step 1); resolver on the list region | unit test of the recorded row shape; a recording of the current Claude sidebar resolves each row by its title |
| Session not rendered in the sidebar | D12 routes | one script per route: archived, behind the more control, under a collapsed parent, exact route; each checks the identity proof and the restore |
| Displayed Claude session reported "not open"; transcript read by the frame walk | D13: three-valued lookup, `Views::Unproven`, every conversation area kept | registry tests: a bad neighbour file, a read over budget converging; frame replays: unproven area kept and never `NotOpen` |
| Sidebar scan incomplete | D2 list region plan; D7 separates `NotFound`, `IncompleteRegion`, `TreeNotReady`; D9 capture | injected stop gives `IncompleteRegion`, never a press |
| Pressed row did not show the session | D4 Arm; fresh frames while verifying; no second press | script: view switches late, and never |
| Composer or Send ambiguous | D3 resolvers with ADR 0062 ancestry | running-draft recordings; two-editor script |
| Draft readback mismatch | D8 send machine: clear, write, fresh region echo, nudge | scripts: merged write, placeholder as value, rebuilt composer, late echo |
| Send control replaced before the press | D4 Arm gives `Stale`; re-resolve once before any delivery attempt | script swaps the control between capture and Arm |
| Receipt missing | unchanged rule: `UnknownOutcome`, latch | script without a receipt; no second press |
| Question controls not found | D2 question panel plan; D7 kinds | question recording; paged script |
| Creation step timeouts | D8 creation machine with one `Step` budget | form scripts; policy refusals stay definite |
| Local input during an operation | unchanged; classified `LocalInput` | generation bump at each stage: before the press definite, after it unknown |
| Per-app branch blocks a new app | D10 | provider-name guard test; a synthetic third profile drives the send machine |

### Implementation order

Each step is committed and verified on its own. A step is either behaviour
preserving or fixes named classes with replay tests.

1. The AX port: serialise the existing walks per process, with priorities
   and stepping aside, and back off the periodic observation. Behaviour
   preserving except for ordering and observation cadence.
2. Capture format, plans and the frame; pure resolvers; resolver parity tests
   against today's results on every fixture.
3. `AxFailure`, the single `Step`, the structured failure line.
4. Readiness step and frame states; `session_window` on the frame.
5. a. `AxHost` and `ReplayHost`; navigation, the session list and background
   observation on the engine, with region plans, shared observation and
   backoff, and the routes of D12.
   b. Send and clear machines in `muster-agent`; controller without cached
   elements.
6. Approvals, questions, options, queue, organisation, creation and
   interruption on the engine.
7. Diagnostic ring.
8. Per-app branches to profile data; the provider-name guard; remove the
   live `AxQuery` implementation.
9. Chat mode flows, last, because `muster-platform/src/native_chat.rs` also
   builds for Windows.

Progress of step 5a, in the order it lands:

- The control scan of a conversation, the session scan from the
  application and the session list scan each read a capture and decide in
  `ax_engine` (`controls`, `surface`, `sidebar`). The platform asks the app
  only what a capture does not hold: the enabled state of a submit control
  again after the walk, and whether a matched row can be pressed.
- A capture walk reads each node in one batched request, in document order,
  and tells a repeated element by its hash.
- `surface::TreeState` names a tree the app has not built. The session
  scan runs the readiness step of D5 on it: two further looks, 100 ms and
  250 ms apart. The step is short because a window that holds no
  conversation looks the same; its failure stays "not open" to callers.
- `claude-code-sidebar.dump` records the current Claude sidebar. The list
  sits inside the conversation's web area, which a foreground look leaves
  out; a foreground navigation goes by the exact route (D12, route 5) and
  does not need the list. Its "Show more sessions" control is the
  profile's "more" control since the rule took a list of whole names (D12,
  route 2).
- The walk loop itself is `ax_engine::capture::walk`, shared by the live
  adapter and the replay of a recording, and tested with a scripted source
  that fails reads, repeats elements and spends time.
- `ax_engine::host` holds the reading half of `AxHost` and a `ReplayHost`
  that plays scenes of recordings with injected faults. A reading states
  which attributes a walk copies; only the list reading copies a value.
  A reading also states how strict it is: the frame goes past a node it
  cannot read, the others stop there, in the replay as in the live walk.
- `ax_capture::LiveHost` is the platform's `AxHost`. It keeps the elements
  of its last eight captures, so a node of one of them can be walked below
  or handed to an action; a node of an older capture is `Stale`. The
  session scan reads its frame through it, and the control scan its
  controls, with the second read of the submit candidates done by
  `controls::refresh`. The session list still calls `ax_capture`
  directly.
- `host::Reading` owns the attribute names each walk reads; the live
  walks ask for them and a test ties `Reading::of` to them, so the replay
  and the live walk cannot drift apart.
- `surface::sight` is one look at an app for a session as a flow on
  `AxHost`: the frame, the views, the window facts where several views
  show the session, the controls of the one view and a second read of
  the state of its submit candidates. It returns what the look found and
  repeats nothing; the caller's `Look` decides what follows. The host
  gained the two reads this needs, `enabled` and `places`. The flow is
  tested on `ReplayHost`, and the session scan is this flow on one
  `LiveHost` that spans the frame and the controls; the platform keeps
  the log lines, the errors and the elements.
- `sidebar::list` is one look at the session list as a flow on `AxHost`:
  the shell, each area that holds a list, the rows that name the
  session, and the second pass into the main landmark when no list is
  found beside it. The host answers what a capture cannot say: whether a
  row can be pressed and whether two areas list the same row. A flow
  gives back the captures it found nothing in, so a host that holds the
  elements of a few captures is enough for a window with many areas. The
  flow is tested on `ReplayHost`, and the navigation's look at the
  sidebar is this flow on one `LiveHost`. The rows of an app without a
  landmark (`pages`) are still read by the platform.
- `surface::shown` is discovery as a flow: one frame capture and the
  session of each web area it met, each once. The periodic look for
  shown sessions runs it at discovery priority. It replaces a
  breadth-first walk that read every node of the window one attribute
  at a time, transcripts included, up to the node ceiling.
- `plan::outer_web_areas` keeps each outermost web area of a window and
  reads nothing below it. The renderer refresh of a navigation's
  verification takes its areas from a frame capture under it.
- `surface::page` names the one page a window shows, from a frame
  capture; the navigation restore asks it what to return to.
- `sidebar::links` names the pressable controls of a window that open a
  page by its URL, and `sidebar::page_rows` the rows of a page without a
  landmark; the navigation restore and CatDesk's list read through them.
  With these no navigation or list path walks the app outside a capture.
- The Claude recordings for D12 route 3 show the same parent link with
  Show and Hide buttons and child links with an exact provenance label.
  Replay covers these two states. Live navigation and restoration remain
  separate device acceptance items.
- Found by the device run at `b0d37c58`, not caused by it, and left for
  step 6 with a recording each:
  - Codex rows carry no thread URL on the current build, so a row is
    matched by its title only, and only when the catalog says the title
    is unique. A thread whose title is shared or empty has no candidate
    in a complete look, and the navigation reported that the app did not
    expose the session, which names the wrong cause, after pressing the
    control that lists older rows where there was one. The same holds
    for a Claude session whose desktop id is known and whose title is
    not. The refusal now has its own text and presses nothing: a list
    with rows, none of which names a session by id, cannot show the row
    of a session without a usable title. Reaching such a session needs a
    route by its id: decided under D12 for an app with one window, and
    not switched on.
  - The look with `claude_sidebar` off finds no area in Claude's window.
    No production caller makes it: Claude's root is always one window,
    so every look at its list is the background look. The flag is a
    profile rule in disguise and goes when the profile states it.

### Plan for steps 5b to 9

Written at `16363f94`, when step 5a had nothing left that needs neither a
recording nor a write. Each part below says what it removes or replaces,
which failure it closes, and what it needs before it can be implemented:

- **(n)** nothing: replay tests on recordings the repository holds, and a
  read-only device row where a running app can show the state.
- **(r)** a recording only the owner can make, because the app must be
  left in a state that someone has to bring about. The dump itself reads.
- **(w)** a write on a device: the part changes what is pressed or typed,
  and cannot be accepted without doing it once on a real session.

A part marked (r) or (w) is not started before the owner answers.

| Part | Removes or replaces | Failure it closes | Needs |
|---|---|---|---|
| 5b. Send and clear machines | The controller's cached `Surface` and its element references; the draft, submit and receipt sequence becomes a machine in `muster-agent` that acts on node references of a fresh capture | Stale references (41,086 recovered rescans, each a full walk); sends that stop before the press | (w) an idle send, a send while a turn runs, a Codex queue send and one Stop, in Claude Code and in Codex |
| 6.1 List placement as a profile rule (done, `7fbe7065`) | The `claude_sidebar` argument that `native_app.rs` derives from the provider's name and passes through `scan_sidebar` into `sidebar::Rules`. The profile's `[controls]` states that the list sits in the conversation's web area; the look reads it from there | No user-visible failure. It removes the look that cannot find Claude's list, one of the causes a "0 matches" result could have, and one provider-name branch | (n) |
| 6.2 Question form, reading (done, `3d320fa6`) | The walk in `native_questions.rs` behind `fresh_question_tree` and `question_snapshot`, which asked the app about each node of the conversation in about ten requests on every step of a form. It is one capture now (`Reading::Form` under `plan::form`): the same nodes, one request each, and an element per node for the presses. What finds a form in it moved to Shared Rust unchanged (`ax_engine::question`) and names the controls by their index in the capture, so it runs on `claude-code-question.dump`. The walk reads no fewer nodes than before: a form sits among the messages, and no recording shows which of them could be left out | "Question controls not found in time", where the time went into the walk. A node the app destroyed during the walk is no longer read as an empty node: the walk is taken again (`repeat_scan`), and a third failure refuses. A conversation that ends at the node limit is refused as before | (n) for the reading, done for Claude and for Codex alike, since one walk serves both. Answering stays on today's presses until 5b; the pending row asks for one Claude question answered in the write smoke |
| 6.3 Codex question form | The same for Codex, whose field ignores writes (ADR 0098) | "Question could not be answered" in Codex, named as its own class | (r) Codex with a question pending |
| 6.4 Approvals and the periodic observation | `native_chat::approval_snapshot`: every node of the conversation, values included, up to 12,000 nodes every period; replaced by the controls capture for stop and draft and a region capture for the card (`ax_engine::observe` decides already) | The largest log volume of the census: background scans at the node limit on Codex and Claude, and the AX channel they take from operations | (r) a permission card pending in Claude Code and in Codex |
| 6.5 Queue | `native_queue.rs` reading queued messages by walking children of the composer region | Queue actions refused on a long Codex conversation | (r) Codex with one message queued while a turn runs |
| 6.6 Options | `native_options.rs`: eleven whole-window snapshots (`native_chat::snapshot`) around the model and effort menus | Option changes that time out or act on a menu that closed | (r) the model menu open in Claude Code and in Codex |
| 6.7 Organisation | `native_organization.rs`: nine whole-window snapshots around a row's menu (rename, archive, pin) | Organisation actions on the wrong or a vanished menu | (r) a row's menu open in Claude Code and in Codex |
| 6.8 Creation | The two walks of `native_create.rs` and its 24 branches on the provider's name; the new-session page read as a capture, the differences as profile data | Creation that cannot prove an empty form; the provider-name branches | (r) the new-session page of Claude Code and of Codex with its project picker closed and open. `claude-chat-new.dump` and `chatgpt-chat-new.dump` cover Chat only |
| 6.9 Interruption | The Stop press on a cached element; pressed on a node reference of the controls capture | A Stop that reports success on a stale button | (w) one Stop of a running turn; lands with 5b |
| 7. Diagnostic ring (done for the session-list look, `579638b7`) | Nothing is removed. A failed look keeps its captures, content-free (roles, subroles, counts, stops, times), in a bounded ring in the daemon's data directory | Failures that cannot be told apart afterwards ("0 matches", "not open"); the next census becomes a query | (n), once the integration session passes the data directory to the controller factory |
| 8.1 Page URLs and window scope as profile data (done, `17635e60`) | `navigation_restore::from_url`, which matches on the provider's name, and `session_window::scoped`; the profile states the page URL forms and whether an operation is bound to one window | No user-visible failure; a new Electron app then needs profile data only (D10) | (n). Both are keys under `[controls]`: every caller of the window scope is an Accessibility module, which runs only for an app with that table |
| 8.2 Provider-name guard (done, `1ed3f785`: `muster-agent/tests/provider_names.rs`; 39 lines in 7 files are listed as not migrated, 24 of them the new-session page) | Nothing; a test that fails when code in this work's files compares a provider's name | Keeps 6.1, 6.8 and 8.1 from growing back | (n), after 8.1 and 6.8 |
| 8.3 Remove the live `AxQuery` | `impl AxQuery for Element`: selectors then run on captures only | A decision made on live elements, which no replay can test | (w): only after 5b and every part of 6 |
| 9.1 Chat mode, reading (measured, `df7369b3`; the read itself is unchanged) | The whole-window snapshot in `muster-platform/src/native_chat.rs` for the Chat page's state. What was found: the read cannot simply leave the conversation list out. A Chat conversation has no log, so its transcript is read from the page, values included; and in the ChatGPT app the page's URL names no conversation (`app://-/index.html`), so the conversation's key comes from the list's current row, and the mode switch sits inside the same navigation landmark. In `chatgpt-chat.dump` that landmark holds 1,612 of the 2,107 nodes outside the menu bar, the main landmark 429. A smaller read is therefore a rule per app (ChatGPT: the rows of the list without what is below them; Claude: the URL names the conversation and the list may be left out), and the repository holds no recording of a Claude Chat conversation | Chat reads at the node limit | (n) for the measurement, which `chat_page_read_on_device` prints for a running app. (r) for the change: Claude in Chat mode with a conversation open, and the ChatGPT app in Chat mode with a long history list |
| 9.2 Chat mode, sending | The Chat send and mode switch on cached elements | Chat sends that stop before the press | (w) one Chat send in ChatGPT and in Claude |
| Orca | Nothing in this engine. ADR 0340 (decision 10.2) drives Orca through its own runtime interface and reads nothing of it through Accessibility; its profile records no controls | None here: operations on Orca's sessions are ADR 0340's | None. No Orca recording is asked for |

Order of the parts that need nothing, as accepted: 6.1, 8.1, 9.1, 7, 8.2,
then 6.2. Each is one commit with replay tests and, where an app can show
the state without being touched, a read-only device row.

What the owner is asked for. The times are estimates of the owner's own
time, not measured. A recording is `muster debug ax-dump <App>` on the Mac
that shows the state, which only reads; the dump is redacted before it
enters the repository.

| Wanted | What it unblocks | Owner's time |
|---|---|---|
| Recording: a permission card pending in Claude Code, and one in Codex | 6.4: the background observation stops reading whole conversations every period | 5 min each: start a command that asks, leave the card, dump, answer it |
| Recording: Claude's split view, two sessions side by side | Whether discovery and the session scan see the second pane; no rule is written before | 3 min |
| Attended navigation to a child under a collapsed parent, with return | D12 route 3 device acceptance (both recordings received) | 5 min |
| Recording: Codex with a question pending; Codex with one message queued | 6.3 and 6.5 | 5 min each |
| Recording: the model menu open, and a row's menu open, in Claude Code and in Codex | 6.6 and 6.7 | 10 min for the four |
| Recording: the new-session page of Claude Code and of Codex, project picker closed and open | 6.8 | 10 min |
| Recording: Claude in Chat mode with a conversation open; the ChatGPT app in Chat mode with a long history list | 9.1: a smaller read of a Chat page | 5 min each |
| Observation, read-only: `AXWindows` with a second window on another Space and with a full-screen window | Whether `sole_window` can be trusted before the id route is switched on | 5 min, with the integration session running the test |
| Write smoke, with consent: in dedicated sessions of Claude Code and Codex, an idle send, a send while a turn runs, a Codex queue send, one Stop, one navigation to a session that is not displayed and back, and one Claude question answered from Muster (a two-page card: an option, Next, an option, Submit) | 5b, 6.9, and the write column of every row of "Pending device checks" up to here, the stricter return links of `5bb05674` among them | 30 to 45 min, once an installed build holds the branch |
| Write smoke, with consent: the id route for a session whose title is shared, in an app with one window; an id the app no longer has | Switching the id route on (D12) | 15 min |
| Write smoke, with consent: one Chat send in ChatGPT and in Claude; one CatDesk navigation by row | 9.2; the page rows of `19f644cc`, which have replay evidence only since CatDesk was not running on the development Mac | 15 min |

Ordering against ADR 0341, which is implemented in parallel:

- `muster-agent/src/lib.rs` is being split into `service/*`. This work does
  not edit `lib.rs` until that split is on the integration branch; the
  diagnostic directory of D9 is wired afterwards in `service/control.rs`.
- `model::Provider` becomes a handle to a profile, and about 13
  `Provider::Xxx` call sites in this work's platform files change
  mechanically. Steps 1 to 5 add new modules and touch the send path only, so
  they can start first; steps 6 and 8, which rewrite the files holding those
  call sites, start after that change is merged.
- `Controller` is not changed by either ADR. A route is chosen per capability
  by ADR 0341; this engine serves whatever capabilities a profile routes to
  AX, so an app that mixes an application interface with AX needs nothing
  further here.
- `questions.rs`, `queue.rs` and `receipt.rs` are shared files. This work
  changes only the parts that interpret AX captures and names each such
  change when it asks for verification.

## Checkpoint decisions

The design was accepted on 2026-11-27 with the adjustments below. Where they
differ from the text above, they win.

### Baseline fix first

`hold()` in `musterd/src/agent_bridge.rs` reads the foreground only when the
platform drives the desktop. This is the first commit of the implementation.

### Order follows today's failures

Selection fails most today, so step 5 is split: navigation, the session list
and background observation move to the engine first (5a), the send machine
second (5b). The implementation order above shows the split.

### Why a listed session had no matching row

A read-only check on Mac-A on 2026-11-27 (Claude 6.28899.6) compared a fresh
`ax-dump` of the sidebar with the ten sessions that most often failed with
"did not expose this session in its sidebar" since 11-24 (206 of 211 lines):

| Finding | Sessions | Lines |
|---|---:|---:|
| Listed in the sidebar now, non-archived | 8 | 189 |
| Archived in the app's registry; never listed | 1 | 15 |
| A session started by another session; not rendered in the dump | 1 | 4 |

The sidebar walk in those failures was complete (for example 638 nodes, 91
rows, 0 candidates). The dump shows why a listed row did not match:

- Session rows are now `AXLink` elements. In the recordings of 11-24 and
  11-25 the rows that carry a status were `AXButton`.
- Of 81 link rows, 31 are named with more than the title: the title joined
  with a status (`Running`, `Unread response`), a pull-request badge or a
  provenance label. The row's children hold the title as its own text.
- `scan_sidebar_in` read a row's child labels only when its role was
  `AXButton`. A link row with a composite name therefore never matched, and
  it is exactly the rows of running, unread and reviewed sessions, the ones
  Muster is asked to operate, that have composite names.

One of the eight sessions failed that morning and showed a composite name in
the dump taken hours later, which ties the rule to a failure directly. For
the other seven the row's name at the time of failure is not recorded, so the
attribution rests on the rule and the present shape.

Fixed before step 1: `native_sidebar::reads_row_labels` holds the rule in
Shared Rust and admits `AXLink`; the grammar that accepts or refuses the
labels is unchanged, and the opened session is still verified by its
identity.

Not found: any sign of list virtualisation (87 non-archived sessions in the
registry, 89 link rows rendered) or of a title the grammar refuses. Not
covered: Codex (4 operations), where no failing session was available to
inspect, and whether a session started by another session appears when its
parent row is expanded. One more drift was seen and not yet tied to a
failure: the control that reveals older sessions is now named `Show more
sessions`, and the profile's rule expected `Show <count> more in Recents`
(closed by D12, route 2).

### D12. Routes to a session that is not rendered in the list

When the list region is complete and holds no row for the target, the engine
tries the routes below in order. Each route is one dispatch; none is repeated
and none is followed by another route once it has dispatched (ADR 0095).
After every route the target is proven by a fresh frame whose web-area key
resolves to the exact session, within the present 3 s verification budget.
The whole navigation keeps its 10 s budget.

1. **Known absent.** When the app's own registry marks the session archived,
   the operation is refused before any AX work with a message that says
   so. Nothing is changed. This exists: the Claude provider's
   `desktop_input` refuses an archived session ("is archived, so
   Claude.app no longer lists it") from the flag that `desktop_sessions`
   reads out of the registry, before the controller is asked. The engine
   adds nothing here.
2. **Reveal control.** The profile's more rule matches a name with a
   count (`Show <count> more in Recents`) or one of a list of whole names
   (`Show more sessions`), so both recorded forms match; any other name is
   refused, a whole name with trailing text included. Implemented in the
   background navigation that existed before this ADR, whose bounds are
   kept: each press is bound by Arm, the list is captured again inside the
   2 s expansion budget, a press that adds no row ends the route, and at
   most five presses are made. Changes the list length only; nothing to
   restore.
3. **Collapsed parent.** When the registry names a parent session and the
   parent's row is rendered with a collapsed disclosure, press that
   disclosure once and capture again. Restored by pressing it again after
   the operation, under the navigation-restore rules (ADR 0203). This route
   uses a complete same-account registry relationship, unique titles, the
   disclosure inside its parent link, and the child link with its exact
   provenance. An owned return snapshot is required before expansion.
   Cleanup re-reads the same relationship and expanded control under the
   original return policy, including when only the disclosure changed.
   The app driver supplies the registry binding and the window profile names
   the disclosure. Each complete page of Recents can locate the collapsed
   parent, including the final page produced by a reveal press. A missing
   child, duplicate control, incomplete capture, or lost owner
   cannot authorize a further press. Verify with both recording replays,
   registry collision cases, and a separate attended device operation.
   For read-only device verification, run the ignored macOS test
   `nested_session_disclosure_on_device` twice with
   `MUSTER_WINDOW_TEST_PROVIDER`, the child CLI ID in
   `MUSTER_WINDOW_TEST_SESSION`, and `MUSTER_WINDOW_TEST_DISCLOSURE` set
   to `collapsed` or `expanded` to match the operator's setup. It checks
   one signed process and one session window, resolves the registry pair
   through the driver, and reads the production disclosure and child handles.
   The device check reports where a capture or identity check stopped,
   with bounded tree and candidate counts and the AX stop reason. This
   distinguishes drift in the full window from a successful excerpt replay.
   **Read-only device evidence, 2026-11-28.** In three operator-prepared
   states (expanded, collapsed, expanded) the signed app had one session
   window and one parent disclosure. The selected child's link and matching
   provenance were present once, absent, then present once. The complete
   sidebar captures contained 326, 688, and 723 nodes respectively. The
   operator changed the disclosure between runs.

   **Attended navigation acceptance (pending).** The ignored macOS test
   `nested_session_navigation_and_restore_on_device` takes the same provider
   and child session variables and requires explicit
   `MUSTER_WINDOW_TEST_NAVIGATION=select-and-restore`. Start with a different
   identifiable Code session with an in-window return row, the parent
   collapsed, one session window and an idle console. Under the provider's
   desktop lock it captures the original, selects the child through the
   production navigator, checks its identity and the disclosure journal,
   and immediately invokes production restoration. It verifies both the
   original page and the re-collapsed disclosure. It attaches no controller.
   A return under the daemon's delayed scheduling policy remains a distinct
   acceptance item.
4. **Bring a row into the rendered range.** An AX scroll action on the list
   region. Not implemented: no evidence of virtualisation exists. It is
   named so that a future recording can justify it in a new ADR.
5. **Exact route.** The app's URL for the session (`codex://threads/<id>`,
   `claude://code/continue?session=local_<id>`), dispatched to the verified
   bundle. Only where ADR 0095, ADR 0205 and ADR 0220 already allow it: the
   app is frontmost, or the operation holds the Locked Use cover. It changes
   the visible session; the previous session is restored as navigation
   restore does today.
6. Otherwise a definite `NotListed` with the list's counts and a diagnostic
   capture (D9).

**The exact route under a bound window, for a row that cannot be named.**
ADR 0208 binds a Codex or Claude operation to one window and removed the
route by id with it: "Dispatching an application-wide URL cannot
guarantee which window receives it." That reason is about an app with two
windows. With one window there is no other window the URL could reach,
and since ADR 0208 a session whose title is missing or shared has had no
route at all on a build whose rows carry no id. For that case alone this
ADR supersedes the sentence of ADR 0208; everywhere else it stands.

The decision is in Shared Rust (`native_navigation::select`), as a third
ready state beside "visible" and "sidebar":

- It is reached only from a complete list that cannot name the session's
  row (rows, none identified by id, title missing or shared), when the
  host says it dispatches routes and the session has an id route. It is
  never a shortcut when a title can find the row, and never a fallback
  after a title found none: that session is not listed, and the refusal
  says so as before.
- The host states whether the bound window is the app's only window that
  can hold a session (`sole_window`: read-only, minimised windows counted,
  dialogs and floating windows not, false when the windows cannot be
  read). It is read at the look and again at the dispatch. With a second
  window the navigation refuses, nothing dispatched, with a text that says
  closing the other window would let the session be reached.
- One dispatch, never repeated. After it the bound window must still be
  the root and still the only window, and the session must be proven in
  it within the verification budget. A window that appeared is a
  conflict and nothing of it is used. A session that is not shown in
  time is refused with a text that says a route was dispatched and the
  window may show something else now. Restoration is that of a sidebar
  press (ADR 0203).
- No row is chosen by position or recency in any branch.

**The dispatch is not switched on.** The macOS host answers that it
dispatches no route, so production behaves as before: the refusal for a
row that cannot be named. Its `navigate` is still the stub of ADR 0208.
Switching it on is one platform function and a device acceptance that
writes to the user's apps, so it waits for the owner's consent. Open
until then, and not to be observed before: what each app shows for an id
it no longer has (archived or deleted); whether Codex opens a new window
for a thread route; whether `open -g` brings the app to the front.
Before the dispatch is switched on:

- The route's arm gets the foreground and restore bracket the exact
  dispatch had before ADR 0208 (`restore::dispatch`, `note_foreground`).
  Today it calls `navigate` bare, which is right only while that is the
  stub.
- What `AXWindows` lists for a window on another Space and for a
  full-screen window is not known here: no recording shows either, and
  nothing was looked up. `sole_window` adds the focused and the main
  window to the list, which covers the one window in use, not a second
  one on another Space. It has to be observed (read-only) before the
  switch; a window `AXWindows` leaves out would make `sole_window` say
  yes with two windows.
- The three observations above, which write.

A second piece of row evidence was looked for and not found: on the
current Codex build no attribute of any node of the list holds a thread
id (265 nodes, 107 rows, read-only). The row's "copy link" that the
Windows adapter uses needs a menu, a press and the clipboard per row,
and is not proposed.

The app's own search or quick-open is not a route. It needs keyboard focus
in the app and typed text, which background paths forbid, and nothing here
shows a session that only search could reach.

Still missing: a recording after pressing `Show more sessions`; a Codex
session that fails with "did not expose"; Claude's split view with two
sessions in one window.

### D13. What a web area shows has three answers

Found by the first read-only device run (2026-11-27, integration session,
`742366c2`). The Claude window displayed the target session; the frame
capture reported it as not open, and read 1,409 nodes where the Codex frame
read 14.

Cause. A Claude web area names its conversation by a desktop id in its URL;
the app's registry maps that id to the session. `claude_identity` answered
with `None` for three different facts: the URL names no session, the
registry holds no entry, and the registry could not be read this time. The
third was common: one file that did not parse, one over 4 MB or one whose
id differed from its name voided every session, and so did a read over
250 ms. The registry on that Mac held 286 entries and 42.6 MB, each file
parsed whole; a cold read returned nothing after 251 ms, the second call
succeeded in 194 ms, the third took 2 ms. The frame then took "nothing" as
"no conversation", entered the transcript, and reported `NotOpen`, a
definite statement that callers answer by navigating or by pressing a row.

Decision.

- `claude_identity::lookup_cli` and `lookup_desktop` answer `Resolved`,
  `Absent` or `Unproven(reason)`, the reason one of `budget`, `unreadable`,
  `too_many`, `malformed`, `oversized`, `id_mismatch`, `not_unique`.
  `Absent` is stated only by a whole read of the registry.
- A file that proves nothing is left out and named. It makes its own
  session unproven and no other: a lookup by desktop id asks about the file
  of that name. A lookup by CLI session that finds no entry answers with
  the bad file's reason, since that file may be the one. Uniqueness in both
  directions is still required, among the entries read.
- An entry is read for six fields and the rest of its file is skipped
  without being built. The budget, 250 ms and 1 s for an inspection, now
  bounds the files a lookup parses for the first time or after a change:
  entries stay cached by modification time and size, a read that spends the
  budget answers `Unproven(budget)`, and the next one continues from there.
  A cold read of the 42.6 MB registry in a debug build spends the 250 ms
  of its first call and finishes 30 ms into the second (see Verification).
- `surface::Key` is what a web area shows: no conversation, a session,
  a conversation of no session, or a conversation whose session is
  unproven. Every conversation's area is kept shut by the frame walk,
  proven or not.
- `surface::Views::Unproven(reason)` replaces `NotOpen` while an unproven
  conversation is on screen and no area is known to show the target. The
  session scan reports it as the transient failure `identity_unproven`
  with the reason in its line. It is never a reason to navigate or press.

A lookup that ran out of time must not fail an operation on a service that
has just started: the session scan looks once more at once, since the
lookup cached what it read (D5 lists which callers do). Every other reason
is a fact about the registry, and fails without a second look.

Uniqueness is proven among the entries read. While a bad file exists it
could be a second mapping of the same CLI session; the route found is still
to a conversation of that session, and each caller that acts on it checks
the desktop id the app displays afterwards (the table names the check).

Callers that fold the three answers into one, what that does there, and
whether absence is used as a proof:

| Caller | Effect of an unproven lookup | Verdict |
|---|---|---|
| session scan (`scan_surface`) | was a false "not open" | changed: `Views::Unproven`, D13 |
| `session_window::selected` (inspection window choice) | the window showing the target is not preferred as exact; the focused or main window is used | safe: a choice among windows, the scan in it decides |
| `navigation_restore::from_url` | the displayed page is unknown, so there is nothing to restore to | safe: no restore is attempted |
| binding checks before an action (`native_app`, `native_options`, `native_organization`, `native_queue`, `native_questions`) | the action is refused as "the view changed" | safe: a refusal, with the wrong reason |
| `native_app::discover` and `web_areas` | the displayed session is missing from the discovered set for that pass | safe: positive use only, the next pass adds it |
| `scan_sidebar_in` (list areas and rows keyed by URL) | a row or area is not matched | safe after the scan change: navigation no longer starts from a false "not open" |
| `claude::desktop_navigation_id`, `native_sidebar::catalog_session_route` | no exact route; with a bad neighbour file the id of the proven entry is returned | safe: the session the app opens is verified by its desktop id after navigation |
| `native_app::claude_return_row` | no row is returned | safe: needs the id and a title read that still refuses on any bad file; the destination is verified after the press |
| `organization::claude_source` | "no unique local UUID mapping", also when the cause was the budget | safe: a refusal; the entry is then opened by its own file name |
| `sections::claude_title` | no title | safe: reads the proven entry's own file and compares both ids again |
| `sections` catalog (`mappings`) | a session with a bad file gets no title, pin or section from the app; the catalog is skipped for a read that stopped | safe: the list is used for membership only, never to state that a session has no desktop conversation |

### A locked screen without a Locked Use transaction

Today the poll loop already stops reading AX while the screen is locked: it
reports the state as unknown, keeps a pending question from the file source,
and keeps the last complete permission card as ADR 0100 defines. Only
`check_identity` trusts retained elements, on the operation path. The engine
keeps the first behaviour and removes the second:

| What a client sees while locked | Today | Engine |
|---|---|---|
| Session state | unknown (`agent-halo.md`: a lost AX surface is never restored from the transcript) | the same |
| Pending question | from the file source | the same |
| Pending permission card | the last complete card, retained (ADR 0100); never authorises input | the same, marked as observed before the lock |
| An operation without Locked Use | proceeds on retained elements and fails later at some stage | refused at once as `ScreenLocked`, definite, nothing changed |
| An operation under Locked Use | the screen is unlocked under the cover, so the frame is read normally | the same |

Replay tests: a host whose lock state turns locked yields the same events as
the rows above, takes no capture, and takes a fresh frame after the unlock.

### Profile fields

New fields live in tables this work owns (`[controls]`, `[chat]`, or one new
AX table), with their types in modules this work owns. The `App` aggregate
gains one field. `[app]`, `[capabilities]`, `[source]` and `[cloud]` are not
touched. Each change to `profile.rs` or `build.rs` is listed when it is
handed over for verification.

### Diagnostic ring

As built (`579638b7`, `muster_agent::ax_engine::ring`), narrower than D9
describes: an entry holds no text of the app at all, so there is nothing to
redact.

- **What an entry holds.** Per capture: the reading, the node count, why
  the walk stopped, its time, and per node its depth, role and subrole. A
  role or subrole is written only when it is a name of the Accessibility
  vocabulary (`AX` and letters or digits); anything else is `other`. The
  head line has the time, the operation, the provider and the outcome, all
  names from the code. No title, description, value, URL, identifier or
  session id. An entry cannot be replayed as a fixture; it says which part
  of the tree a look read and where it stopped.
- **Where and how much.** `ax-ring/` in the daemon's data directory, mode
  0700; numbered text files, mode 0600; 16 entries of at most 512 KiB, the
  oldest removed for a new one; one entry a minute at most. Nothing leaves
  the device. The daemon names the directory at start
  (`ring::open`, macOS only); a process that does not, such as a test or
  the command line, never writes.
- **When.** A look at the session list that ended without a row and not
  complete: the shell and every list that stopped early, or the failure's
  name alone when the shell itself was not captured. A look that found its
  row, or read everything and did not find it, writes nothing and builds
  nothing. Other looks (discovery, the control scan) are not connected yet.

The controllers are made by functions the daemon calls, with no
configuration object of their own, so the directory is named once per
process, not passed through `AgentConfig`.

### Windows

Functions the Windows adapter uses keep their signatures where possible. A
change that cannot be avoided is mechanical and listed on its own.

### Orca

ADR 0340 (decision 10.2) drives Orca through its own local interface and
reads nothing of it through Accessibility: its profile records no controls,
so this engine has no Orca part. D10 stands for the next app without such an
interface, and no step waits for an Orca recording.

### Acceptance

Device acceptance that writes to sessions is scheduled by the owner and does
not block implementation. Each hand-over names its step, the commands to run,
and the acceptance items that become due.

## Alternatives

- **Keep repairing flows one at a time.** This is the history from ADR 0007
  to ADR 0307. Each repair was correct and the next failure was elsewhere.
- **Raise the node limit or accept one match from an incomplete scan.**
  Rejected in ADR 0307 and still rejected: it trades a refusal for a possible
  wrong target.
- **Drive the apps through the Chrome DevTools Protocol or injected
  scripts.** It needs the apps started with a debugging port or modified,
  which Muster does not control and which breaks the signed-target rule.
- **Make `AXObserver` notifications the source of truth.** Chromium drops and
  reorders them; a missed notification would become a missed state.
- **Synthetic pointer and keyboard input as the main route.** It needs the
  foreground, competes with the user, and is forbidden in background paths.
- **Cache element references and validate them more carefully.** 41,086
  recovered rescans show the cache almost never holds; validation costs what
  a region capture costs.
- **One global AX thread for all processes.** A slow target would then block
  operations on the others.
- **Wait for plugin entry points in the apps (ADR 0093, ADR 0094).** None
  exists for the ChatGPT or Claude apps; AX stays the route.

## Consequences

- The platform crate loses its decisions and most of `native_app.rs`. The
  engine becomes testable on Linux against recordings, including timing and
  fault cases that today can only be seen on a device.
- Operations pay for a fresh frame each time. A frame is tens of nodes, and
  the present cache already rescans on most operations.
- Every control-finding path changes, so `agent-halo.md` requires device
  re-acceptance per app for each migrated flow.
- Failures become comparable across apps and stages, and the next census can
  be a query instead of an investigation.
- The engine and its Windows adapter must stay in step. This session cannot
  compile either target; Windows changes are mechanical and flagged for CI.
- Chromium behaviours that are not understood stay not understood. They are
  recorded with captures when they occur.

Needed from other workstreams:

- `musterd/src/agent_bridge.rs`: the `drives_desktop` condition described
  under "Baseline test failure".
- A daemon data directory for the diagnostic ring, passed to the controller
  factory (`muster-agent/src/lib.rs` configuration).
- Nothing for window scoping or the row key kind: both are keys under
  `[controls]`, which only an app read through Accessibility has. No field
  is added outside `[controls]` and `[chat]`.
- Nothing from the Orca work: Orca is not read through Accessibility
  (ADR 0340).

## Verification

Not started. This ADR is a design checkpoint.

Source and tests, on the integration branch after each step:

- `cargo fmt --all --check` shows no new unformatted file.
- `src/muster/scripts/check-layers.py` passes.
- `cargo clippy --workspace --tests` and
  `cargo test --workspace --no-fail-fast` show no failure beyond the two in
  the baseline.
- Every row of "Failure class to fix to test" has a passing replay test.
- Resolver parity: on every recording in `muster-agent/tests/fixtures/ax/`
  the new resolvers return what the current profile tests assert.

Read-only device checks, which this work may run:

- `muster debug ax-dump` recordings of a Codex session that reaches the node
  limit and of each new state a replay test needs, redacted before commit.
- Frame and region node counts on long Codex and Claude sessions.

Device acceptance, to be scheduled with the owner because it writes to real
sessions:

1. Activation measurement: frame and region captures of each app before and
   after setting the activation attributes, on a freshly started app, with
   times to `Ready`.
2. Per app and mode (Codex, ChatGPT Chat, Claude Code, Claude Chat): at
   least 50 sends to dedicated sessions, half needing navigation, half while
   a turn runs; report confirmed, refused by class, unknown, and p50 and p95
   per stage (`AGENT_CONTROL_DESIGN.md` §11).
3. Approvals, question forms, queue actions, model options, creation and
   interruption once each per app that has them.
4. The same send matrix under Locked Use, with relock verified.
5. A long session and an open side panel in each app: no node-limit line in
   one hour of observation.
6. Local input during each stage: stops as defined, nothing repeated.
7. Minimised, hidden and other-Space windows: each reported with its frame
   state.

### Pending device checks

Changes to the production path that have passed source verification only.
One installed build covers the list. "Read" checks neither press nor type;
"write" checks act on a real session and need the owner's consent.

| Commit | What changed against the old path | Read checks | Write checks |
|---|---|---|---|
| `370e1c6c` AX port | Walks of one process take turns; a background walk steps aside; observation backs off 3, 6, 12, 15 s | A hidden session logs one "observation paused" line per run; attach and observation still work with two sessions of one app | A send while an observation is in progress is not delayed past 2 s |
| `5d5dc1b2` frame states | "No usable desktop session window" names its cause | Minimised, dialog-only and locked states each report their reason | none |
| `d7f26c7e` control scan | Document order; the enabled state of each submit candidate is read again after the walk; a destroyed candidate is dropped | Attached Claude Code and Codex sessions report idle and running correctly | Idle send in Claude Code and in Codex; a Codex queue send while running; one Stop |
| `17441a5f` session scan | One batched read per node; empty URL or title reaches the resolver as absent | Claude Code and Codex each attach one session and observe its state; with one Claude session in two windows the main window's view is chosen | none |
| `762f08f5` hash dedupe | A repeated element is told by hash, then equality | Covered by the checks above | none |
| `ae12fab3` session list | Shell capture plus one capture per list area; press is asked of matched rows only; a failed batch read ends the look as incomplete; a label read has no time budget; an empty identifier falls back to the DOM identifier; the Code choice is matched by title or description | Claude background look (`sidebar_only`) finds the target row inside the conversation's web area; Codex finds a row by its thread URL and one by its title; trace lines show the node counts | Navigate to a session by row in each app; expand "more" where the profile's control exists; from a Claude Chat page, the Code choice is pressed once and the session then found |
| `44bf746c` shared walk loop | The live walk and the replay of a recording run one loop in Shared Rust; no intended difference in what is read or when it stops | Covered by the checks above: every control, session and list scan passes through it | Covered by the checks above |
| `2aef81bb` readiness step | When no view shows the session and the frame holds no web area, or only empty ones, the scan sets the two activation attributes again, hit-tests the empty web areas and looks again after 100 ms and 250 ms; a tree that stays unbuilt ends as before ("not open") with one `tree_not_ready` log line | A displayed session attaches as before with no added delay (`displayed_session_surface_and_controls_on_device` reports `tree=ready`); after an app restart the first attach of its displayed session succeeds | none |
| `f2e59bd6` session identity | Registry entries are read for six fields; a bad file no longer voids the registry; an unproven lookup ends the session scan as `identity_unproven` instead of "not open"; a conversation's web area is never entered by the frame walk | `displayed_session_surface_and_controls_on_device` on Claude: `views=one`, a frame walk of tens of nodes, `registry_first` and `registry` states and times; on Codex unchanged | none |
| `638049c6` looks by path | The readiness pauses run only for attach and operations; a poll and the periodic look nudge and return; a lookup out of time gets one more look except in the periodic look; the live walks take their attribute lists from `Reading` | The device test passes on both apps as before; with a cold registry an attach succeeds on its first try | none |
| `8e0dab37` more control | Claude's "more" rule also matches the whole name `Show more sessions`; a background navigation whose target has no row now presses it, under the bounds the counted form already had. The `identity_unproven` line carries `elapsed_ms` and `web_areas` again | `single_window_sidebar_on_device` still lists one session list and one matching row | In a Claude window whose list ends in `Show more sessions`, navigate in the background to a session below the fold: one press, more rows, the session opens and its id is verified; with a session that is not listed, the navigation ends as "did not expose this session in its sidebar" after a press that adds no row |
| `38ec850a` live host | The session scan reads its frame through `LiveHost`: the same walk, attributes and budget; the web areas are looked up by node reference. No intended difference | `displayed_session_surface_and_controls_on_device` on Claude and Codex: `web_areas`, `resolved`, `kept`, `views` and the stop as at `4dd0d258`, `aligned` without a wrong node (run, see below); its new `look_once` line shows what one look gets before this process has read the registry | none |
| `659315bb` controls through the host | The control scan captures through `LiveHost` and reads the submit candidates again with `controls::refresh`: the same walk, attributes, budget and rule. No intended difference | `displayed_session_surface_and_controls_on_device` on Claude and Codex: `composers`, `sends`, `candidates`, `stale`, `button` and `aligned` as at `38ec850a` | Covered by the send, queue and stop checks of `d7f26c7e` |
| `6aacc604` session scan on the look flow | The session scan is `surface::sight` on one `LiveHost`: frame, views, window facts, controls and the second read of the submit candidates are decided in Shared Rust. Same captures, budgets, errors and log lines; the trace lines of the frame are written after the controls are read | `displayed_session_surface_and_controls_on_device` on Claude and Codex: its `compare` line says `view=same composer=same sends=same`, equal buttons and equal `stale` between the look in one piece and the captures read one by one | Covered by the send, queue and stop checks of `d7f26c7e`; with one Codex thread in two windows the view in the main window is used |
| `b0d37c58` session list on the list flow | A navigation's look at the sidebar, and the return row of a restoration, are `sidebar::list` on one `LiveHost`. Same captures, readings, budgets and trace lines; the lines of a pass are written once the look is over. A listed control whose element the host no longer holds, and an area the host could not capture, make the look incomplete and never read as a session that is not listed. One new trace line, `look passes=N asked=M`: the passes and the questions asked of the app outside a walk | `session_list_look_on_device` on Claude (in front and with `MUSTER_SIDEBAR_TEST_BACKGROUND=1`) and on ChatGPT (Codex): `list` and `by_hand` agree on areas, candidates, `more` and `complete`; `asked` stays in the order of the rows that matched. Read-only, no press | One navigation to a session that is not displayed, in Claude Code and in Codex |
| `1e16c185` discovery on a frame capture | The periodic look for shown sessions is `surface::shown` on one `LiveHost`: a frame capture keyed as the session scan keys it. A web area nested in a conversation's view is no longer seen, and a session shown twice is named once | The daemon log after a start with Claude and ChatGPT open: each displayed session attaches as before (`desktop shows session`), and no new `AX attach` warning | None |
| `58e1b458` refusal for a session without a usable title | A complete look at a list with rows, none identified by id, for a session whose title is missing or shared, refuses with "cannot tell this session's row from the others" and no longer presses the control that lists older rows. Every other refusal keeps its text | None: the refusal is decided in Shared Rust and replayed | None; nothing is pressed |
| `9c58932c` id route for a row that cannot be named, switched off | `select` has a third ready state: a session whose row cannot be named, in an app with one window, is opened by its id route, once, and proven in the bound window. The macOS host says it dispatches no route, so nothing changes in production: no new AX read, the same refusal | None while it is off | When it is switched on, with the owner's consent: one such session in Codex and in Claude is opened and proven; an id the app no longer has; whether a new window opens; whether the app comes to the front; with two windows the refusal that names them |
| `3184a53e` renderer refresh on a frame capture | The web areas a navigation's verification asks to refresh come from one frame capture under `plan::outer_web_areas` instead of a walk that asked each node for its role: the same outermost areas, in document order where the walk was breadth first, so with more than eight the eight may differ | `outer_web_areas_on_device` on Claude and ChatGPT: the capture and the old walk name the same web areas | Covered by any navigation to a session that is not displayed |
| `781951ab` shown page on a frame capture | The page a window shows, which a navigation records before it leaves and checks before it restores, is `surface::page` on one `LiveHost` frame capture: a batched read per node, nothing read below a web area that names a page. As before, a window names a page only when the look is complete and finds exactly one | None of its own; the capture is the one `discovery_on_device` exercises | A navigation away from a displayed session and its restoration, in Claude and in Codex: the session shown before is shown again |
| `5bb05674` return links on a shell capture | The controls a navigation restore may press to return to a page by its URL come from `sidebar::links` on one `LiveHost` shell capture of the window: a batched read per node, and the press action asked of the matches only, where a walk asked every node for its role, URL and actions. A node the app cannot read ends the look with no link, where the walk went past it | None of its own: reading them is part of a restoration | The restoration of a navigation away from a Chat page, and from a session in a single window: the page shown before is shown again; nothing is pressed when two controls open it. The look is stricter than the walk it replaces, so the smoke also shows that a restoration is not refused where it succeeded before |
| `19f644cc` page rows on a capture | CatDesk's rows are found by `sidebar::page_rows` on one list capture of the page: the press action is asked of the ancestors of a matching text only, and a row's labels are read from the capture. The same trace lines; the stop reads "node limit" or "time limit" where it read `node_limit` or `time_limit`. A node the app cannot read makes the look incomplete | With CatDesk running: `single_window_sidebar_on_device` lists the session's row as before. Not run: CatDesk was not running on the development Mac, so this has replay evidence only | A navigation to a CatDesk session by its row |
| `7fbe7065` list placement as a profile rule (plan 6.1) | Which landmark is the list for a look that reads one window only comes from the profile (`[controls.sessions.in_window]`: the sidebar's names and the heading of the "unavailable" alert), not from the provider's name. `scan_sidebar` passes whether the look reads one window; Claude's profile carries the rule, Codex and CatDesk have none. No behaviour change is intended | `session_list_look_on_device` for Claude with `MUSTER_SIDEBAR_TEST_BACKGROUND=1` and without, and for Codex with it: the same areas, rows and candidates as before the commit | The background and bound-window navigation of the write smoke |
| `17635e60` page URLs and window scope as profile data (plan 8.1) | `navigation_restore::from_url` no longer matches on the provider's name: the form of a session page (`[controls.pages] code`) and where Chat conversations live (`chat`) are profile data, and the Chat rule is decided in Shared Rust (`Pages::chat_id`). `session_window::scoped` is gone: `[controls] bound_window` says whether an operation is bound to one window. No behaviour change is intended | `discovery_on_device` and `outer_web_areas_on_device` for Claude and Codex bind the same window as before; `session_list_look_on_device` unchanged | The page a navigation returns to, in the write smoke: Code to Code, and from a Chat page back to it, in Claude and in Codex |
| `df7369b3` where a Chat page's nodes are (plan 9.1, test only) | No production path changes. `chat_page_read_on_device` (`MUSTER_CHAT_TEST_APP=claude` or `codex`) reads the window once as the Chat observation does and prints the node count, whether the read was complete, its time, the nodes per part (lists, main landmark, menu bar, other), the mode, and whether the page's URL or only the list names the conversation | Run it when an app happens to show a Chat page; it navigates nowhere and prints counts, times and fixed names only | None |
| `579638b7` diagnostic ring (plan 7) | A look at the session list that ended without a row and not complete keeps the shape of what it read in `ax-ring/` under the daemon's data directory: roles, subroles, depths, counts, stops and times only; 16 entries, 512 KiB each, one a minute, files 0600 in a directory 0700. A look that answers writes and builds nothing. The daemon names the directory at start | After an installed build ran for a day: `ls -l` of `ax-ring/` shows at most 16 files of mode 0600 and no file over 512 KiB; `grep -c` of a known session title over the directory is 0 | None of its own. An entry appears only when a look fails, which the write smoke may or may not cause |
| `3d320fa6` question form walk (plan 6.2) | The walk that looks for a question form is one capture with `Reading::Form` (role, subrole, title, description, value, placeholder, enabled, expanded in one request per node) instead of about ten requests per node; panels are kept as before. A title, description or value counts as a label only when it is text, as before. What finds the form, its options, its field and its commands is the same code, moved to `ax_engine::question`, on the same nodes. Two differences: an element listed under two parents is read once; a node that cannot be read ends the walk, which is taken again up to three times 100 ms apart and then refused as incomplete, where the old walk went on with an empty node. In the daemon log each incomplete walk is `AX question tree incomplete: … attempt=N`, and a read that was refused ends with `AX question tree refused: attempts=N` (`0567b46c`); without that line a later walk made up for it. `collapsed` (`AXExpanded` stated false) is read as the old walk read it and says little by itself: Chromium states false for nearly every node (507 of 507 in Claude, 740 of 745 in Codex, 2026-11-27), so the rule for the opener of a reply panel rests on its other conditions; to be checked against a recording when a question is answered in the write smoke | `question_form_read_on_device` on Claude and on ChatGPT (Codex), each displaying an idle session, with the variables of `displayed_session_surface_and_controls_on_device`: the form walk and the old walk done by hand, which like the capture reads an element listed under two parents once and prints how many it met again, agree on nodes and labelled nodes (run 2026-11-27 at `6183a101`: Claude 507 nodes, 235 labelled, 0 repeats; Codex 745 nodes, 405 labelled, 52 repeats; 25 of 25 sampled nodes aligned in both), every sampled node is the element at its index, one composer, the foreground unchanged; it prints both times. Read-only: no question needs to be pending | One Claude question answered from Muster, in the write smoke: a two-page card, an option and Next on the first page, an option and Submit on the second. Codex, whose field ignores writes, stays with 6.3 |
| `cb0fd8de` review notes on plans 6.1 and 8.1 | Which identifier marks the sidebar for a look that reads one window only is profile data (`[controls.sessions.in_window] identifiers`; Claude states `app-shell-sidebar`), no longer a literal in `InWindow::lists`. The build fails when `[controls.pages] chat.segment` and `[chat.url] segment` of one profile differ. `session_list_look_on_device` reads one window whenever its root is the bound window, as `sidebar_only` does in production, so the row without `MUSTER_SIDEBAR_TEST_BACKGROUND` measures a look production makes. No behaviour change is intended | `session_list_look_on_device` for Claude and Codex without `MUSTER_SIDEBAR_TEST_BACKGROUND`: Claude finds its list (areas above 0) and `list` agrees with `by_hand`; with it, unchanged | None of its own: the navigations of the write smoke |

Read checks do not need an installed build: a test binary started from a
shell on the development Mac is trusted for Accessibility, so the ignored
device tests in `native_app.rs` read the running apps directly.

Read checks run so far (2026-11-27, integration session, on
`feature/refactor` at `daa3a3f6`, test
`single_window_sidebar_on_device`):

| App | Result |
|---|---|
| Claude | 1 window listed and selected, 1 session list, 1 matching row, capture complete, 0.56 s |
| ChatGPT (Codex) | 1 window listed and selected, 1 session list, 1 matching row, capture complete, 0.18 s |
| Claude, displayed session, at `4dd97f86` | registry: first call out of time at 250 ms, resolved by the second call 30 ms later (debug build, 286 entries, 42.6 MB). Frame 19 nodes in 11 ms, 2 web areas, 1 resolved and kept, one view; 19 of 19 sampled nodes aligned. Controls 106 nodes in 3 ms, 3 regions kept, 1 composer, button `other`. `scan_surface` 6 ms. Before D13: 1,409 nodes in 301 ms, "not open" |
| ChatGPT (Codex), displayed session, at `4dd97f86` | Frame 14 nodes in 14 ms, 1 web area, resolved by title, one view. Controls 745 nodes in 30 ms, 1 composer, button `other`. `scan_surface` 28 ms |
| Claude, displayed session, at `4dd0d258` | registry: first call out of time at 251 ms, resolved by the second call, 289 ms in all. Frame 19 nodes in 14 ms, 2 web areas, 1 resolved, 1 kept, one view. Controls 106 nodes in 4 ms, 3 kept regions, 1 composer, button `other`. `scan_surface` 7 ms |
| ChatGPT (Codex), displayed session, at `4dd0d258` | Frame 14 nodes in 9 ms, 1 web area, resolved, one view. Controls 745 nodes in 32 ms, 1 composer, button `other`. `scan_surface` 29 ms |
| Claude, displayed session, at `38ec850a` | One look before the warm-up resolved in 211 ms. Frame 18 nodes in 2 ms, 2 web areas, 1 resolved, 1 kept, one view. Controls 106 nodes in 3 ms, 1 composer, button `other`. `scan_surface` 6 ms |
| ChatGPT (Codex), displayed session, at `38ec850a` | One look before the warm-up resolved in 44 ms. Frame 14 nodes in 0 ms, 1 web area, resolved, one view. Controls 745 nodes in 27 ms, 1 composer, button `other`. `scan_surface` 29 ms |
| Claude, displayed session, at `6aacc604` | One look before the warm-up resolved in 214 ms. Frame 19 nodes in 3 ms, 2 web areas, 1 resolved, 1 kept, one view. Controls 106 nodes in 3 ms, 1 composer, button `other`. `scan_surface` 6 ms. The look in one piece against the captures read one by one: same view, same composer, button `other` both, 0 stale both. Both found no submit, the composer being empty, so the comparison of submit candidates compared nothing |
| ChatGPT (Codex), displayed session, at `6aacc604` | One look before the warm-up resolved in 45 ms. Frame 14 nodes in 0 ms, 1 web area, resolved, one view. Controls 745 nodes in 27 ms, 1 composer, button `other`. `scan_surface` 29 ms. Same view, same composer, button `other` both, 0 stale both; no submit on either side, as for Claude |
| Claude and ChatGPT (Codex), outer web areas, at `a0a34093` | Claude: the capture names 2 web areas in 18 nodes, complete, 1 ms; the walk made before names the same 2 in 18 nodes, 8 ms. Codex: 1 web area in 14 nodes, under 1 ms; the walk the same one, 13 ms |
| Claude, session list, at `b0d37c58` | Background look: one pass, 1 area, 104 rows, 1 candidate, the "more" control present, complete, 2 questions asked outside a walk, 47 ms; the captures read one by one found the same element. The look in front found no area in two passes, as the old steps did, and compared nothing |
| ChatGPT (Codex), session list, at `b0d37c58` | With the thread's title: one pass, 1 area, 107 rows, 1 candidate, no "more" control, complete, 1 question, 44 ms; same element one by one. Without a title: 0 candidates of 107 rows on both sides, since no row carries the thread's id |
| Claude, discovery, at `1e16c185` | 1 session shown; the walk discovery made before names the same one: 2 web areas, 1,409 nodes, complete, 84 ms. First look of the process 1,024 ms, the next 3 ms |
| ChatGPT (Codex), discovery, at `1e16c185` | 1 session shown; the old walk names the same one: 1 web area, 758 nodes, complete, 39 ms. First look of the process 234 ms, the next under 1 ms |

These cover the shell and list captures of `ae12fab3` with a row matched by
URL id and by title. `displayed_session_surface_and_controls_on_device`
covers the frame and control captures of `17441a5f` and `d7f26c7e` for the
session an app displays, and checks that capture nodes and elements line up;
the rows that name a displayed session are its runs.

Two things these runs show that a reader of them must know:

- Claude's frame holds 18 or 19 nodes from one run to the next, on an
  unchanged window and with the old path as with the new. The node that
  comes and goes is an empty `AXGroup` below the title bar's
  `AXFullScreenButton`: window chrome that AppKit builds lazily, outside
  every web area. Device acceptance therefore compares `web_areas`,
  `resolved`, `kept`, `views`, the stop and `aligned`, never the exact
  node count. Nothing in the engine depends on it either: a node index
  means something only with the epoch of its capture (`NodeRef`,
  `Capture::node`, `LiveHost::element`), the walk's `key` and `same`
  compare elements within one walk, and no code compares the node counts
  or the indices of two captures.
- The submit half of the look is unproven on a device. A composer shows
  a submit only while it holds a draft, and typing one is a write: with
  empty composers `sends=same 0/0` compared no element, and
  `controls::refresh` had no candidate to read again. That half belongs
  to the write checks of `d7f26c7e`, which wait for the owner's consent.
- The `look_once` line shows either outcome. With the registry files in
  the system's file cache the first look resolves inside the 250 ms
  budget, as here; with cold files it ends as `unproven:budget`, as the
  `registry_first` figures of the earlier rows show.

- The first discovery of a process costs more than the next. Measured
  by part at `a0a34093`: on Claude the registry read 199 ms, the first
  request to the app with the two activation attributes 238 ms, the
  window selection under 1 ms, and then a look 13 ms and the next 3 ms;
  on Codex no registry, 251 ms, under 1 ms, then 13 ms and under 1 ms.
  So the first look is the process's first Accessibility request to the
  app, about a quarter of a second, plus the registry's first read for
  Claude. An earlier run measured 1,024 ms for Claude's first look in
  one piece; that figure was not reproduced and its cause is not known.
  `discover` keeps nothing between calls: every call sets the two
  activation attributes, selects the window and captures the frame. What
  is paid once lives outside it: the looking process's connection to the
  app, and `claude_identity`'s cache of parsed registry files, keyed by
  path, modification time and size (later lookups list and stat the
  files and parse only a changed one). The daemon is one process that
  ticks every 3 s (`agent_bridge.rs`), so it pays both once per daemon
  start, and the connection again when an app restarts; a tick costs
  the last figure. A test binary is a new process each run and pays
  them every time.
- Not exercised on a device: two windows or two panes that show
  sessions, a Claude conversation the registry does not map, an
  incomplete capture. The daemon-level check of `1e16c185` in the table
  above waits for an installed build.
- No recording shows Claude's split view, two sessions side by side in
  one window. In all eight Claude recordings the conversation's web
  area is an outermost one, beside the app shell's and not below it
  (checked by parent chain), and there is one of it. Whether a second
  pane is another web area beside it, one nested in it or part of the
  same page is not known; the
  frame rule reads nothing below a web area that shows a conversation,
  so a nested pane would be seen by neither discovery nor the session
  scan. A read-only recording of that state is to be taken before any
  rule is written for it.

Known state these checks will show: a foreground look in Claude leaves out
the conversation's web area and so finds no list. That is intended; a
foreground navigation goes by the exact route.
