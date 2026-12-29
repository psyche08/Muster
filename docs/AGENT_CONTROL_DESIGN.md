# Agent control design

Decisions: [ADR 0006](adr/0006-accessibility-control.md).

This document describes how Muster controls the desktop agent apps through
Accessibility (AX) on macOS and UI Automation on Windows: how it finds a
session, when it may act, how it presses a control, and how it answers
question and permission cards. It also holds the reference for structured
question cards and for Claude Desktop's own cards.

Related documents:

- Which route a prompt takes (Accessibility first, Codex app-server IPC), the operation ledger and receipts:
  [DESKTOP_WRITERS.md](DESKTOP_WRITERS.md), [ADR 0005](adr/0005-desktop-writers.md).
- Creating a desktop session: [ADR 0007](adr/0007-native-desktop-sessions.md).
- Driving apps behind a locked screen: [LOCKED_USE.md](LOCKED_USE.md),
  [ADR 0004](adr/0004-locked-use.md).
- The provider and capability contract: [AGENT_INTERFACE.md](AGENT_INTERFACE.md),
  [ADR 0013](adr/0013-agent-providers.md).
- Orca terminals and their Accessibility fallback:
  [ORCA_ADAPTER.md](ORCA_ADAPTER.md), [ADR 0011](adr/0011-orca.md).

## App, CLI and Cloud sessions

A session's domain, provider, mode and adapter are separate facts. Two
sessions of the same provider are not the same session, and the Code mode of
a desktop app is not a Muster-managed CLI session.

| | App session | CLI session | Cloud session |
| --- | --- | --- | --- |
| Owner | The desktop app | Muster's Rust CLI runtime | The provider's cloud service |
| Execution | The app's own channel ([ADR 0005](adr/0005-desktop-writers.md)) or Accessibility | The bound app-server or stream-json child process | The cloud API |
| Identity | App identity, configuration namespace, native session id | Runtime instance, native session id | Account namespace, remote session id |
| Lifetime | Quitting the app ends the control binding; history stays readable | The runtime starts, stops and resumes it | The cloud service decides |
| Concurrency | Provider queue, desktop turn and Locked Use | Per-session serial order, child generation | Cloud requests and the ledger |
| Authorization | `agents:<provider>` or the Chat scope | `agents:orca`, never the app's grant | The provider scope |

An app session stays an app session even when the app runs a CLI inside it.
Muster never takes over an app session as a CLI session because a process
name, working directory, title or transcript matches. App and CLI sessions
never convert into each other, and the cloud is never an automatic
substitute when an app operation fails.

Rust identifies a session with a typed `SessionRef`. The stable identity is
separate from the volatile binding (verified process, launch generation,
adapter instance). An old binding never writes to a new process.

## Code map

| Place | Role |
| --- | --- |
| `muster-agent/src/ax_engine/` | Captures, plans, controls, sidebar, question forms, frame states, failures, settle, trust, the per-process port and the diagnostic ring |
| `muster-agent/src/native_navigation.rs`, `native_navigation/restore.rs` | The shared navigation executor and the return to a borrowed session |
| `muster-agent/src/native_send.rs`, `questions.rs`, `native_step.rs` | Draft, editor and question policy; focus admission; bounded steps |
| `muster-agent/src/local_input.rs`, `control_guard.rs` | Target-scoped input generations, quiet waits, live authorization checks |
| `muster-agent/src/native_key.rs` | The route of one application-directed key |
| `muster-agent/src/native_approval.rs`, `claude_cards/`, `claude_identity.rs`, `claude_peer.rs` | Permission cards, Claude Desktop cards, Claude registry identity, the peer's `awaits_person` check |
| `muster-agent/profiles/*.toml` | Per-app labels, regions and switches (`claude.toml`, `codex.toml`, `vocabulary.toml`) |
| `muster-platform/src/macos/` | `ax.rs`, `native_app.rs`, `native_questions.rs`, `native_permission.rs`, `navigation_restore.rs`, `input.rs`, `app_keys.rs`, `lock.rs` (debug actions) |
| `muster-platform/src/windows/` | UI Automation for the Windows Codex and Claude apps |
| `musterd/src/desktop_tasks.rs`, `agent_bridge.rs`, `navigation_restore.rs`, `key_route.rs` | The desktop turn, provider queues and app locks, deferred returns, the stored key route |

Shared Rust decides; the platform captures, reports facts and performs the
one bounded action that Rust named. Provider names stay out of shared engine
code (`muster-agent/tests/provider_names.rs`).

## The Accessibility engine

**Port.** Each target process has one AX port (`ax_engine::port`). One walk
reads the process at a time, by priority: operation, refresh, observation,
discovery. A background walk steps aside between two nodes when an operation
arrives. A walk that waits longer than its limit (2 s for operation and
refresh, 4 s for observation and discovery, 2 s to resume) proceeds anyway:
the port orders walks but never refuses one. A failed periodic observation
backs off from 3 s, doubling to 15 s. A complete background snapshot
of an unwatched Mac session is refreshed after 15 s when idle and 3 s
when running. A watch, recent read (10 s), recent send (60 s) or
unconfirmed write wakes observation on the next one-second tick.
Running sessions with demand, pending approvals and receipt checks stay
on the fast path. A provider already cooling down skips background input
sampling for model recovery. Explicit actions bypass these timers.

**Mac process discovery.** Subscribe to workspace launch, exit, activation
and unhide notifications before the initial inventory. Observe window
creation and focus changes per launch, plus main-window, destruction, title
and selection notifications where supported. Coalesce for 250 ms, limiting
OS event batches to one per second. Recheck candidate executable paths and
launch times. A first watch without a controller or a native detach wakes
discovery separately. Reconcile at startup, every 60 seconds and on event
overflow. A busy queue, failed attachment or missing observer gets another
opportunity on the three-second tick. An empty event gets one follow-up.
No callback reads conversation content or authorizes an operation.

The runtime tick independently rebuilds the signed worker lineage from
current children of known desktop processes and refreshes Claude worker
evidence. Fall back to enumeration on a failed child query. Skip at most
one tick without transcript demand, a recent read or active worker, and
never when another tick would expire ten-second evidence. Explicit sends,
receipts, attached observers and AX recovery do not wait for discovery.

**Captures.** A walk produces a capture under a plan built from the profile
(`ax_engine::plan`). Decisions are made only on a complete capture of at
most 4,096 nodes (`NODE_LIMIT`). No OS element outlives its capture; an
action re-resolves its node, then arms and fires once.

**Regions.** Profile switches keep scans out of regions that hold no
controls:

- `transcript_regions` (Claude: `Chat messages`): one element per message;
  control and sidebar scans keep it as a single node.
- `skip_panels` (Claude): complementary landmarks and a landmark region
  inside another region are side panels (activity panel, file viewer).
- `outside_main` (Claude sessions): the sidebar walk skips the main
  landmark and walks it only when no session list is found outside it.
- Question and queue walks skip panels but not the transcript.
- Codex sets none of these. In a tabbed Codex window the composer is the
  sole editor in the `Conversation` landmark region of the full-screen
  primary tab, and Submit and Stop are scoped to it.

**Frame states.** When there is no usable window, `FrameState` says why:
`ScreenLocked`, `AccessibilityStale` (the system answers
`kAXErrorAPIDisabled` while Muster reads as trusted), `WindowsUnreadable`,
`NoWindows`, `OnOtherSpace` (windows are off screen on another Space or in
full screen), `NoSessionWindow`, `OnlyMinimized`, or `Ready`. An empty web
area gets one readiness step: reassert `AXManualAccessibility` and
`AXEnhancedUserInterface`, nudge a hit test, and look again after 100 ms and
250 ms.

- **Off-screen send surfaces.** If the standard window inventory is
  empty, inspect the application's direct children and the focused
  element's window. Require one same-process session window with a
  positive non-minimized reading. Preserve the original window binding
  and count hidden windows when checking uniqueness. Never change Spaces.

**Failures.** Every failure is an `AxFailure` with a class and a kind.

| Class | Meaning |
| --- | --- |
| `Transient` | Nothing changed; the step may repeat within its budget |
| `Definite` | Nothing was delivered; the operation stops |
| `UnknownOutcome` | Something may have been delivered; nothing repeats |

Kinds have stable log names: `stale`, `node_read`, `node_limit`,
`time_limit`, `tree_not_ready`, `screen_locked`, `no_windows`, `not_found`,
`ambiguous`, `incomplete_region`, `draft_mismatch`, `local_input`,
`binding_changed`, `receipt_missing`, `permission_missing`,
`identity_unproven`, `app_not_responding`, `other_space`. AX error -25211
is `PermissionMissing`; -25204 after most of the messaging timeout is
`AppNotResponding`. A delivering call that fails with -25202 (invalid
element) is `Stale`, and with -25205 (attribute unsupported) or -25206
(action unsupported) `NotFound`: nothing was delivered. Any other error on
a delivering call is `UnknownOutcome`.

Muster drives only the agent apps its profiles name. It has no arbitrary-app
actions (no `computer.*` methods, clipboard paste, arbitrary hotkeys,
pointer input or screenshots) and drives no Linux desktop. The AX agent
add-on is the one exception, within the limits of
[ADR 0024](adr/0024-add-ons.md).

Each failure carries one recovery key in `OpResult.recovery`, rendered by
clients through the `recovery` catalog domain:

| Key | What the person can do |
| --- | --- |
| `retry` | Nothing changed; try again |
| `wait_for_app` | The app is busy or hung; wait, then try again |
| `check_app_before_retry` | Something may have been delivered; look at the app first |
| `unlock_mac` | Unlock the Mac |
| `toggle_accessibility` | Turn Muster's Accessibility permission off and on |
| `show_window` | Open or restore a window of the app |
| `show_window_space` | Bring the window to this Space, or leave full screen |
| `leave_input_idle` | Someone is using the app; leave it idle |
| `check_app_view` | Open the conversation in the app and look at it |

**Trust.** An untrusted reading is read again every 100 ms for up to 1.5 s,
then explained in order: locked screen, missing permission, invalid target
signature.

**Diagnostic ring.** A failed, incomplete session-list look writes one
content-free entry to `ax-ring/` in the daemon's data directory: roles,
subroles, depth, node count, stop reason and duration; no titles, values,
URLs or ids. At most 16 entries of 512 KiB, one a minute.

## Finding the session

**One window.** An operation on an existing session binds to one window:
the focused window, else the main window, else the first in `AXWindows`,
never a minimized one. Explicit operations can address a canonical
session URL to the verified process when the bound window is the sole
session window. Inspect requests stay within the window's controls. With `bound_window` (both apps) the window that
shows the session is the binding. A read-only inspection may also use a
window whose document or URL already matches, even when minimized.

**Navigation.** `native_navigation` runs every navigation with bounded
readiness, a total budget, one dispatch, an input-generation check right
before the press, and a fresh proof of the destination after it:

1. A verified visible session is used as it is.
2. For a sole window and explicit operation, prefer a Codex thread UUID
   or uniquely mapped Claude desktop UUID. Recheck the mapping and window,
   record the dispatch for restoration and send one noninteractive GURL
   event directly to the running PID. Check the sole window again through
   verification and recovery. A new window or unexpected owner stops the write.
3. Else a guarded press on the session's row in the app's own sidebar,
   in the bound window, without Launch Services or global input. Hidden
   rows are revealed with the profile's "Show more" control (at most five
   presses) and collapsed parents are expanded, then restored.

- **Quiet route handoff.** During an uncovered Mac send, only the exact
  addressed provider may take the foreground in response to its one URL
  event. Require a quiet outgoing console, unchanged action counters, the
  same process and sole focused window, and fresh foreground admission.
  A third owner or a reverse transition stops the write. Before editing,
  isolated pointer motion can request a fresh destination read after
  250 ms of quiet within 3 s. Never repeat the route or the submit.

A dispatched route is never retried or switched. The row is a locator only:
the destination's id is verified after the press. A provider's "temporarily
unavailable" alert is reported, not retried. Attachment receives an opaque
verified-surface token, which is not write authority.

**Collapsed Claude sidebar.** On an owned Code page, the complete
three-button list (Show sidebar, Back, Forward) can be expanded once for
explicit navigation. The operation records it before the press and waits
within the expansion budget for a fresh list. A complete list with more
rows and the Mode selector proves expansion for cleanup. The control may
still say Show sidebar. A failed press is never repeated. After returning
to the original page the operation rechecks input, ownership and window
before collapsing its borrowed sidebar. Unknown layouts are left alone.

**Window and sidebar recovery.** A session selection with no usable frame
can request a Frame read before navigation. For a missing or unreadable
window, refresh immediately and up to six more times at 150 ms intervals.
An explicit send can request a second turn and up to six further reads.
Check ownership, process lifetime, input and the live grant throughout.
No activation, window change or submission retry is allowed. During a
Regions rescan in one Codex window, a complete single sidebar can repeat
one catalog-unique title as two pressable buttons without URLs in sibling
Projects and Recents sections. Use the exact Recents row for navigation
only. The opened thread ID still has to match before drafting. If a
Regions refresh initially shows one complete list with more than three
rows, no candidate and no pagination, check up to twice more at the
normal polling interval. Verify the same window, generation and live
grant on each read. Ambiguous rows never qualify for this wait.

**Claude sidebar rows.** Row names may carry status words: bare `Open`,
`Merged`, `Merge conflicts`, `SSH`, and the prefix `Forked from <title>`. A
row matches when its status-free name or its full name in visual order
equals the session title. A URL-free row can also contain the exact
title, an optional known status and the basename of the active desktop
record's absolute working directory, in that order. Require a unique
title and matching desktop registration, separate passive labels and
the full joined name. This locates a row only. Unknown labels fail closed.

**Claude identity.** `claude_identity` maps a Claude desktop id to a CLI
session id only when exactly one active local registry entry maps it.
Remote, SSH, archived and ambiguous entries never map, and titles never
prove identity. A lookup answers `Resolved`, `Absent`, or `Unproven` with a
reason (`budget`, `unreadable`, `too_many`, `malformed`, `oversized`,
`id_mismatch`, `not_unique`). The budget is 250 ms, or 1 s for an
inspection. `Unproven` is a transient `identity_unproven` failure.

**Returning a borrowed session.** When an operation navigated away from the
session a person had open, Muster records the foreground app, window,
session and input generation. It returns only if none changed. An uncovered
return runs 35 s later inside the desktop turn and is skipped while Locked
Use owns the console; under a Locked Use cover it runs before the Mac
relocks, without extending the lease. An inspection that would navigate is
refused while local input is younger than 3 s; the client retries once after
35 s.

## Local input and the desktop turn

**Target-scoped input.** `local_input` counts only input that could reach
the target app: keys go to the focused app, pointer events to the app under
the pointer, and an unreadable owner counts as the target. Activating an
app is not input. A gap over 250 ms or an out-of-order sample counts as
input. The platform samples every 50 ms while a generation was asked for in
the last 20 s. Locked Use and native creation keep Mac-wide counters.

**Motion during focus.** For an explicit, uncovered macOS Codex or Claude
send, if only unbuttoned pointer motion overlaps first focus, discard the
stale observation. Require 250 ms quiet within 3 s, a live unsubmitted
operation, the same process and session, and the same editor, empty before
and after focus and still empty and focused on a fresh read. Skip clearing
and use the new generation for the first draft write and all later guards.
Any key, modifier, button, drag or scroll anywhere during recovery, lost
authority or changed editor stops the send. No focus or edit is replayed.
Questions, existing drafts, creation and Locked Use retain their guards.

**Quiet waits.**

| Work | Rule |
| --- | --- |
| Navigation or draft write for a send | The target quiet for 250 ms, within 3 s; else "The app is being used locally" and nothing written |
| Idle compaction | 1 s quiet, within 30 s |
| Work that needs a foreground window | 3 s with no physical input reaching that window, bounded at 30 s |
| Activating another app | The outgoing foreground window quiet in the same way |
| Inspection that must navigate | Local input at least 3 s old |

For a covered Codex creation only, a missing system focus result
(cannot-complete or no-value) requires matching foreground evidence from
the workspace and the app. Its single window must remain both main and
focused. The same quiet period and machine-wide input checks still apply.

**Queues.** Desktop agent UI work on one host takes one FIFO turn
(`desktop_tasks`) before any scheduled unlock or UI preparation. Each
profiled app also has its own provider queue (the wait for it is 30 s) and a
cross-process app lock. Navigation that needs the foreground is never
waited for inside a provider queue: it returns a conflict. Only the guarded
Locked Use OS worker may take covered navigation. Background controls are
preferred whenever they work.

## Activating controls and keys

**Presses.** A delivering `AXPress` has a 1.5 s messaging timeout; a read
has 0.25 s. The live authorization is checked immediately before delivery.

**Settling.** Stop and approval presses leave no provider record, so
`ax_engine::settle` reads the view again every 200 ms for up to 2 s. A
complete, unchanged view is a suspected no-op with an unknown outcome; an
incomplete one leaves the press unjudged. Nothing presses again.

**Claude commands.** In current Claude forms `AXPress` focuses Submit, Next
and Back but does not activate them. With `commands_via_focused_space`,
Muster re-resolves the form and control, focuses the control once, proves
the focus, and sends one Space. AXPress is never tried first, and nothing
follows a Space that may have arrived. Codex keeps AXPress.

**Focus proof.** After one focus request, focus is sampled up to 6 times
within 250 ms, 25 ms apart, with authorization and input checked each time.
The application's focus reads as `Matching`, `Different`, `NotSupplied` or
`Failed`. Only `NotSupplied` may fall back to the window proof: the
control's `AXWindow` equals the application's `AXFocusedWindow`.

**Keys.** `app_keys::send` is the only sender of single keys (Tab, Space,
arrows, Return, Escape, Backspace). It refuses while a modifier is held,
picks one route before posting, sends one down/up pair 15 ms apart, and
never tries a second route.

| Route | Behaviour |
| --- | --- |
| Accessibility (default) | The deprecated keyboard call to the application element. Every app Muster keys takes it, and macOS does not count it as user activity. |
| Process | A key pair posted to the app's pid with a private event source. It moves no input counter Muster reads, but macOS counts it as user activity, which restarts the screen saver, display-sleep and auto-lock timers. |

`muster debug key-route [auto|accessibility|process|status]` sets and
reports the route (stored as `agent.key_route`; `auto` means Accessibility
in this build). Without Post Event access only the Accessibility route is
possible.

**Windows.** The Windows adapters use `IUIAutomation2` with 2 s
timeouts, detect a hung window with a 500 ms `WM_NULL` round trip, focus
only when `may_focus` allows, toggle disclosures through
`desktop_chat::toggle_disclosure`, and refuse an elevated target ("the app
runs as administrator").

Windows Claude Chat may restore a minimized signed window with
`SW_SHOWNOACTIVATE` during navigation or drafting. Chat and Code share the Windows
`Visit` guard. It temporarily raises a fully covered page without
requesting activation, then restores the window order. Refresh a stale
editor once with ScrollIntoView. Background Chat temporarily adds
`WS_EX_NOACTIVATE` on that window, skips SetFocus, and never calls
SetForegroundWindow during cleanup. Remove only the style bit we added
on the original window and process. Re-read the exact composer and
unique enabled button before the single Invoke.

On an unlocked send, keep an already restored page drawable until the
confirmed conversation has a nonempty assistant reply after the last
user turn and no Stop control. Limit a raised visit to 15 seconds and
a background restore to 60 seconds from submission. The receipt still
returns independently. A new explicit visit supersedes the old one.
Local input, lock, authorization loss, provider change or a different
conversation ends the hold. Re-minimize only with unchanged input,
window identity and unlocked console. Passive reads and status checks
never start a visit. Locked Use retains its original cleanup boundary.

## Question cards

Muster reads Claude `AskUserQuestion` and Codex `request_user_input` /
`request_user_input_async` transcript records as structured questions. The
transcript is read-only. Answers are delivered only through the verified
app's Accessibility controls.

**Ownership.** Shared Rust owns question ids, option validation,
single and multiple selection rules, provider completion, capability
negotiation and submission state. Client views hold only drafts. Selecting
an option does not submit it; the person submits all remaining answers
explicitly. Rejection keeps the card and the draft; an unknown outcome
blocks resubmission until completion is observed.

**Codex asynchronous questions** are optional. They start collapsed, do not
block ordinary messages, and force no scrolling or notification. They stay
open after their turn's `task_complete`, because the desktop keeps their
controls; a later `task_started` retires them, and the provider's answer
record resolves them. Retirement is not an answer receipt. An answer to one
asynchronous question does not resolve the others in that call. Their
prompt may be split over adjacent static text siblings in one group; the
complete joined prompt must still match exactly.

**Other.** A custom answer is an explicit **Other** row beside the supplied
options. Selecting it shows the text field; selecting it again removes that
draft. A multiple-choice answer may combine Other text with options. The
adapter reconciles Other's checked state too, so an earlier failed attempt
cannot leave an extra selection.

**Checks before changing the form.** Process and session identity,
authorization, the local input generation, the question's identity and the
exact controls. The adapter refuses incomplete trees, ambiguous controls and
a different existing custom answer. Every selection and page change reads
the form again. Identical labels on another card never select that card's
controls; several accessible aliases of one Submit count as one control. A
choice's checked state is read from `AXValue`; `AXSelected` is used only
when there is no value, and a mixed value is unconfirmed.

**Editors.** Preparation clears, refreshes, waits and writes once, rebinding
the editor on every observation, within 2 s. An editor is empty when it
reads empty, or when it shows its placeholder with a character count of
zero. Claude's renderer is refreshed after a clear.

- Codex clears a field with one application-directed Backspace, only after
  proving the whole value is selected: settable, unchanged, UTF-16 range
  `(0, len)`, focused. Selection settles within 250 ms. There is no second
  delete.
- A single free-text question whose field shows a reply hint
  (`editor_placeholders`: `Reply…`, `Reply...`), with a character count
  equal to the UTF-16 length, selection `(0, 0)` and Submit disabled, is
  empty and is written without deletion.
- A Codex field holding one line feed, with selection `(0, 0)`, no other
  placeholder and Send disabled, is empty. Neither empty rule applies to
  multi-select cards.

**Commands and pages.** The resolver stops at the nearest matching button in
the card, even a disabled one, and refuses two same-label buttons.

- Claude cards are paged (`paged`). A page has a header pager ("Previous
  question", "N of M", "Next question") and a footer with Skip and a
  confirm button labelled Next, or Submit on the last page; a completed
  paged checkbox card replaces Skip with "Send all". Back resolves to
  "Previous question"; Next resolves to the footer's Next first.
- A non-final page with no enabled Next fails at once: "The question's Next
  button is not available".
- Claude marks its first recommended option with ` (Recommended)`
  (`recommended_suffix`); matching accepts that badge. Shared Rust waits up
  to 3 s for the next page and refreshes the renderer on a miss. A later
  page needs its own unique enabled Back, and after Back the exact preceding
  page must show.
- A single-select card of plain buttons (`button_choices`) answers on press.

**Queues and receipts.** Question operations take the same desktop turn,
provider queue and app lock as other app work; Claude and Codex on one host
have separate provider queues, and other hosts are independent. A final
press counts as an answer only when the provider records the result; an
uncertain press or a lost reply is never reported as submitted (receipts:
[ADR 0005](adr/0005-desktop-writers.md)).

**Capability.** Servers advertise `agent.questions.v1`; clients require it
before submitting structured answers, so both the Mac and the phone need a
current build. Approval cards keep their own option-based protocol. Phone
rendering of question pagers is [ADR 0020](adr/0020-mobile-apps.md).

**When a form is missed.** If the controls are still missing when the step
times out, the `AX question controls timeout` warning carries `why=`:
either `form matched; submit control not ready`, or a summary of counts and
roles: how often the prompt appears exactly, inside a longer label or as a
fragment; how each option's labels resolve to controls
(`<controls>c/<enabled>e`); for each ancestor of the first exact prompt, how
many options have one, no or several enabled controls there (`u/z/m`),
whether it holds a free-text field (`+editor`), and where the climb stops
(`composer` or wrap-up `prose`); and how many enabled controls carry the
header. No prompt, option, header or answer text is logged.

## Approval and permission cards

**Codex.** An approval control counts only when its complete ancestry reaches
the bound web area through the main landmark, with no complementary,
navigation or workspace tab panel between
(`approval_scope = "main-conversation"`). It is checked at observation and
again before dispatch; incomplete or cyclic ancestry fails closed, so a
review pane's Reject is never pressed. Codex approvals over app-server IPC
are [ADR 0005](adr/0005-desktop-writers.md).

**Claude.** A permission card is a group whose name starts with a profile
prefix (`Permission request:`, or `Claude wants to use ` for computer use).
For an unnamed command panel, match the exact command question and
the smallest container with unique Deny and Allow controls. Show the
request and scope verbatim. Do not infer menu options in this layout.
Rust picks the card's exact enabled buttons, projects its request text, and
binds the interaction id to the content and the elements. The card is read
again before an answer. A named permission card takes priority over a
pending question.

- The one-time permission sits behind "More allow options". Only an "Allow
  once" request expands that menu; reading never opens it, and a persistent
  permission is never substituted.
- An answer applies to the session the card actually belongs to.
- While the screen is locked and the same process runs, the last complete
  card stays visible. It never authorizes input. A waiting card gets one
  read-only inspection through Locked Use per waiting episode.
- A speculative card read that fails shows no toast (only a
  `waiting_approval` read does) and never starts Locked Use.

## Claude Desktop cards

The Shared Rust adapter reads the main session's complete JSONL history and
the desktop session registry. Platform views render Rust projections;
actions use the guarded Accessibility path.

| Card | What Muster supports |
| --- | --- |
| `wrap_up` | `recap`/`outcome`, `ask`/`next_ask`/`next_brief`, `actions`/`next_actions`, `blocked` as a boolean or string, and legacy `needs_user` |
| Replies | Label-only replies and explicit messages; the first two valid candidates, as the desktop shows; UTF-16 truncation, NFC normalization; commands, mentions and invisible characters rejected |
| Native actions | Commit, create PR, merge, fix CI, address comments, resolve conflicts, verify, archive; bound to visible controls inside the matching card |
| Blocked without buttons | A required interaction and a background notification; free text uses the guarded composer and the provider's send receipt |
| Recap only | A status card with no invented pending question |
| Task proposal | `start_session` on Claude's own initiative and legacy `spawn_task`; independent proposals survive unrelated turns |
| Session offer | A required new-session or do-it-here choice, or an ordinary composer reply; starts the person asked for show as results |
| Task lifetime | Start and dismiss results, the registry's started, dismissed and expired states, and a seven-day expiry retire proposals. Only snapshots containing a proposal, including additional cards, consult the registry |
| Plan | Full item lists, done and start updates, boolean or string advance, completion by a successful wrap-up |
| Chapter | Title and summary stay in the transcript |
| Handoff and start targets | A successful handoff shows its title and remaining plan; target discovery shows the returned targets |
| File delivery | Caption and confirmed attachment links; only a successful matching `SendUserFile` result with a validated path enables preview |
| Artifact | Successful `https://claude.ai/code/artifact/…` links |

On macOS and iOS an optional wrap-up opens below the transcript with its
recap, question and reply buttons. Pressing a reply submits it. The close
button folds the card; its context menu offers a custom answer when the
question accepts text.

**Retirement.** A successful wrap-up result means the card was shown, not
answered. Later human input, a replacement wrap-up, a display failure or an
explicit no-box result retires it without inventing an answer receipt.
Internal notifications and sidechain records do not retire human questions.
A complete transcript rewrite retires stale cards; a temporarily unreadable
source keeps them and blocks writes that cannot be revalidated.

**Closing replies.** If Form recovery sees a complete tree with one
composer and no closing question or choices, a selected plain wrap-up
reply may use the same guarded composer. Only the selected label is sent.
The operation must still be unsubmitted. Native actions and ambiguous
cards require their own controls ([ADR 0025](adr/0025-reply-and-upload-display.md)).

**Submitting an option on a card** needs an unchanged source interaction, a verified
session, and enabled, unique controls. The adapter handles separate question
text and the combined recap-plus-question node. It refuses ambiguous cards
and controls outside the card. An action name never runs a shell command.
Composer answers keep the input-generation guard, draft echo, one final
press and receipt reconciliation.

**Plans and files.** Plan updates replace earlier snapshots within a turn.
Successful cards sit outside collapsed tool activity; failures stay ordinary
tool errors. A file link carries an opaque call and index key; the service
checks it against the same session's successful provider result before
reading a regular file. Arbitrary absolute paths and symlinked attachments
are refused, and preview byte limits apply.

**Claude Desktop input.** Prompts use Accessibility and the bound composer.
The AX Agent can assist a failed lookup. Approval and question cards remain
bound to their original controls. Question detection still prevents End
Process from ending a worker awaiting the person's response.

## Diagnostics

All are local and read-only unless noted.

| Command | Reports |
| --- | --- |
| `muster debug ax-dump <pid\|App>` | The whole tree, up to 20,000 nodes in 30 s |
| `muster debug ax-windows <pid\|App> [x,y]` | `AXWindows`, `AXMainWindow`, `AXFocusedWindow`, `AXMenuBar` with AX errors, and the element at a point |
| `muster debug ax-sessions <pid\|App>` | The app's web areas, with title and URL |
| `muster debug ax-question <session>` | Question form matching, selection and Submit availability, and a `miss` summary for each unmatched question; no question or answer text |
| `muster debug key-route [auto\|accessibility\|process\|status]` | The key route and Post Event access; sets the route when given one |
| `muster debug ax-backend [auto\|native\|cua\|status]` | Which code reads and acts for `muster ax` ([ADR 0024](adr/0024-add-ons.md) §4) and how many snapshots fell back to the native one; sets it when given one. It does not change how the profiled apps are driven |

While the screen is locked, including under a Locked Use cover, AX returns
the application element in place of windows for every app, so window reads
there are not evidence of a missing window.

AX recordings are redacted with `src/muster/scripts/redact-ax-dump.py`, which
keeps profile strings and replaces other text, and are kept as fixtures in
`src/muster/crates/muster-agent/tests/fixtures/ax`.

## Testing

- Shared Rust tests run on any system against the recordings through
  `ax_engine::host`'s `ReplayHost`, with scripted changes and injected
  faults.
- `muster-agent/tests/provider_names.rs` keeps provider names out of shared
  engine code; `muster-platform/tests/app_keys.rs` covers the key sender.
- Question tests cover Claude completion, Codex synchronous completion,
  partial asynchronous replies, stale ids, incomplete answers, ambiguous
  selections, rejection and retry, duplicate submission while pending, and
  unknown-outcome blocking.
- Claude card tests cover wrap-up variants, blocking notifications, native
  form scoping, concurrent proposals, registry-only changes, expiry, partial
  JSONL writes, source truncation, plan replay and attachment provenance.
- Device tests are `#[ignore]` and read only. Run them by hand on an
  unlocked Mac with the app open. Each test names its target through
  environment variables (for example `MUSTER_SURFACE_TEST_PROVIDER` and
  `MUSTER_SURFACE_TEST_SESSION` for
  `cargo test -p muster-platform -- --ignored question_form_read_on_device`).
  The set: `displayed_session_surface_and_controls_on_device`,
  `session_list_look_on_device`, `single_window_sidebar_on_device`,
  `outer_web_areas_on_device`, `discovery_on_device`,
  `nested_session_disclosure_on_device`,
  `session_membership_cpu_on_device`, `question_form_read_on_device`,
  `chat_page_read_on_device`, and
  `nested_session_navigation_and_restore_on_device`.
- Never submit a test answer to a real work conversation. A combined
  option-and-Other answer from a phone has been confirmed on a live card;
  multi-page Claude and Codex cards still need a live unanswered card.

## Native AX agent recovery

When direct AX cannot resolve a native Codex or Claude send, the built-in
AX agent selects a read strategy for the failed step. Existing and new
conversations have up to two recovery turns per stage, eight in total
before submission and one separate receipt check. Worker threads share
these limits. A navigation that may have run permits only destination
verification. A possible message submission permits only checking its
original receipt. The controller checks the grant, input generation,
process, window and session or creation binding throughout. The model
cannot supply text, answers, coordinates or a different session.

A failed renderer refresh after dispatch still permits a checked read of the destination.

A stalled echo or Send control requests help after 900 ms. An explicit
send allows two seconds to settle after each admitted recovery, without
repeating focus or typing. A Regions read can spend four seconds on
draft preparation. AXValue must echo the draft. For a whitespace-only
discrepancy the controller can instead verify the entire UTF-16 range
against the draft, preserving interior whitespace and line breaks.

The advisor waits up to 2 s per step, 2.5 s for a creation form or
project and 1.25 s for destination or receipt verification. Total model
wait is capped at 7 s and leaves 2 s of a known console grant for the
controller. A short covered receipt check adds no model wait. On timeout,
exhausted budget or transient transport or server failure the local
strategy reads Regions, Form or Verify as appropriate. Invalid replies,
Stop and unavailable configuration end advice. Diagnostics record stage,
attempt, budget and elapsed time without window content. Background
observation is read-only and rate limited.

**Settings → Agent → Include window image on AX errors** defaults off.
With existing Screen Recording access, a foreground failure can send at most one
JPEG of the signed provider window per operation to the configured AX gateway. This
includes visible conversation content. Require one matching visible window,
a complete AX read without secure fields or dialogs, stable input, and an
unlocked, uncovered console. Skip the image on failed checks. The capture
wait is at most 700 ms. The image is at most 1280 pixels on its longer
edge and 512 KiB. Muster keeps no image file or image log.

When Codex has no usable project or picker action, the creation
advisor can request a new read of a uniquely identified collapsed
Projects section. Muster verifies the same heading before expansion,
selects only the registered project inside it and confirms restoration
before writing. The registered project's Location inspection must still
verify the selected execution context, including after a local Form read.

Creation uses the ledger operation until a session exists. A stalled form
asks for recovery while the original console grant is live. The admitted
Locked Use worker can consult the advisor under its own cancellation and
permission checks. An observer or external add-on cannot use that grant.
Chat navigation and options, suggestions and idle compaction share the
same one-turn limit and evidence-only fallback. The Orca terminal AX
fallback can request evidence verification only (ADR 0030).
