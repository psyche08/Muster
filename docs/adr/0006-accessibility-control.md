# ADR 0006: Accessibility control of the desktop agent apps

- Date: 2026-12-18
- Status: Accepted
- Domain: ax-control
- Fact document: [AGENT_CONTROL_DESIGN.md](../AGENT_CONTROL_DESIGN.md)
- Related: [ADR 0004](0004-locked-use.md), [ADR 0005](0005-desktop-writers.md),
  [ADR 0007](0007-native-desktop-sessions.md), [ADR 0009](0009-session-catalog.md),
  [ADR 0011](0011-orca.md), [ADR 0013](0013-agent-providers.md),
  [ADR 0020](0020-mobile-apps.md), [ADR 0022](0022-diagnostics.md),
  [ADR 0024](0024-add-ons.md)

## Context

Muster drives the Codex desktop app (ChatGPT.app) and Claude's desktop app
through the macOS Accessibility (AX) API, and the Windows Codex and Claude
apps through UI Automation. Neither app offers a supported way to answer a
question card, answer a permission card or press a control in an existing
session, so Muster reads the app's accessibility tree and acts on it.

The forces are the same everywhere in this domain. The apps are Chromium
renderers whose trees change between builds and between two reads. A press
can succeed and do nothing. A person may be using the same app at the same
time. A key may reach the wrong window. A delivered action cannot be taken
back, so a second attempt can answer twice. The decisions below keep every
read bounded, every action single and proven, and every failure named.

This record consolidates the archived records listed under "Records it
replaces". Which route a prompt takes (Accessibility first, Codex app-server IPC), the operation ledger and receipts are
[ADR 0005](0005-desktop-writers.md). Creating a desktop session is
[ADR 0007](0007-native-desktop-sessions.md). Driving apps behind a locked
screen is [ADR 0004](0004-locked-use.md). Orca terminals are
[ADR 0011](0011-orca.md).

## Decision

### 1. Policy in Shared Rust, facts from the platform

- Shared Rust (`muster-agent`) decides: which nodes are the composer, a
  question form, a permission card or a sidebar row; whether a step may
  proceed; and what a failure means. The platform adapter
  (`muster-platform::macos`, `muster-platform::windows`) captures trees,
  reports OS facts and performs one bounded action that Rust named
  (was 0095, 0343).
- App-specific strings and layout live in profile data
  (`muster-agent/profiles/*.toml`, `vocabulary.toml`), never in shared code.
  `muster-agent/tests/provider_names.rs` fails the build when a provider
  name appears in shared engine code (was 0343).
- Muster does not use an AX observer. Every look is a bounded capture
  (was 0343).
- Muster drives only the agent apps its profiles name, on macOS and
  Windows. It offers no arbitrary-app actions: no Orca-style `computer.*`
  methods, clipboard paste, arbitrary hotkeys, pointer input, screenshots or
  tree diffs, and no Linux desktop control. The one exception is the AX
  agent add-on, within the limits of [ADR 0024](0024-add-ons.md)
  (was 0414, 0534).

### 2. Accessibility engine

- **One port per process.** `ax_engine::port` lets one walk at a time read
  a target process, in priority order: operation, refresh, observation,
  discovery. A background walk steps aside between two nodes when an
  operation arrives. The gate only orders: a walk that waits past its
  limit (2 s for operation and refresh, 4 s for observation and discovery;
  2 s to resume after stepping aside) proceeds without it (was 0343).
- **Observation backoff.** A failed periodic look at an attached session
  waits 3 s, then doubles to a 15 s ceiling. Operations never wait on it
  (was 0343). For a complete Mac observation without a consumer or
  recent operation, check an idle view every 15 s and a running one
  every 3 s. Demand interrupts the delay. Keep checking the process,
  pending approvals and receipts every second. Skip starting a background
  input watch during recovery cooldown. Admission still checks the
  cooldown atomically. Explicit operations bypass background throttling.
- **Mac discovery.** Subscribe before inventory. Treat workspace and AX
  events only as hints to inspect the corresponding live process. Coalesce
  bursts and recover missed events with a full inventory every minute or
  on overflow. Recheck on watch demand, detach, failed registration and
  deferred work. Maintain separate three-second worker checks, skipping at
  most one idle pass while evidence remains fresh. Rebuild worker ancestry
  from live OS facts and retain signature and launch checks. Neither an
  observer nor a cached PID grants control. Keep explicit operations,
  recovery and attached controllers independent of discovery.
- **Captures and plans.** A walk reads a capture under a plan built in
  Rust from the profile (`ax_engine::plan`). A decision is made only on a
  complete capture of at most 4,096 nodes; a larger tree is incomplete,
  never sampled. No OS element outlives its capture: an action re-resolves
  its node in a fresh capture, then arms and fires once (was 0343).
- **Regions.** The control scan and the sidebar walk skip the regions the
  profile names. Claude's transcript region (`transcript_regions`) holds no
  control; complementary landmarks and a landmark region inside another
  region (`skip_panels`) are side panels; the session sidebar sits outside
  the main landmark (`outside_main`). Question and queue walks skip panels
  but not the transcript. Codex sets none of these (was 0307).
- **Codex primary conversation.** In a tabbed Codex window the composer is
  the sole editor in the `Conversation` landmark region of the full-screen
  primary tab, whose title matches the web area and which the main landmark
  encloses. Submit and Stop are scoped to that region (was 0371).
- **Frame states.** `ax_engine::frame::FrameState` names why no usable
  window exists: `ScreenLocked`, `AccessibilityStale`, `WindowsUnreadable`,
  `NoWindows`, `OnOtherSpace`, `NoSessionWindow`, `OnlyMinimized`, or
  `Ready`. `native_scan::merge_windows` counts on-screen and off-screen
  windows so that windows on another Space or in full screen read as
  `OnOtherSpace`, not as no window (was 0343, 0414).
- **Off-screen send surfaces.** If the standard window inventory is
  empty, inspect the application's direct children and the focused
  element's window. Require one same-process session window with a
  positive non-minimized reading. Preserve the original window binding
  and count hidden windows when checking uniqueness. Never change Spaces.
- **Readiness.** An empty or missing web area gets one readiness step:
  reassert `AXManualAccessibility` and `AXEnhancedUserInterface`, nudge a
  hit test, and look again after 100 ms and 250 ms (was 0343).
- **Failure taxonomy.** Every AX failure is an `ax_engine::failure` value
  with a class (`Transient`: nothing changed, the step may repeat within
  its budget; `Definite`: nothing was delivered and the operation stops;
  `UnknownOutcome`: something may have been delivered and nothing repeats)
  and a stable kind name. `kAXErrorAPIDisabled` (-25211) is
  `PermissionMissing`; `kAXErrorCannotComplete` (-25204) after most of the
  messaging timeout is `AppNotResponding`. A delivering call that fails
  with -25202 (`kAXErrorInvalidUIElement`), -25205
  (`kAXErrorAttributeUnsupported`) or -25206 (`kAXErrorActionUnsupported`)
  reached nothing that acts: the first is `Stale`, the other two are
  `NotFound`, and all three are refusals. Any other error on a delivering
  call is `UnknownOutcome` (was 0343, 0414; amended 2026-12-18).
- **Recovery keys.** A failure carries one stable recovery key in
  `OpResult.recovery`: `retry`, `wait_for_app`, `check_app_before_retry`,
  `unlock_mac`, `toggle_accessibility`, `show_window`, `show_window_space`,
  `leave_input_idle` or `check_app_view`. Clients render it through the
  `recovery` catalog domain and never parse error text (was 0414).
- **Trust.** `ax_engine::trust` reads an untrusted result again every
  100 ms for up to 1.5 s, then names the refusal in this order: screen
  locked, Accessibility permission missing, target signature invalid. The
  lock only explains an untrusted reading; it is never a pre-check
  (was 0414).
- **Diagnostic ring.** A failed, incomplete session-list look writes one
  content-free entry (depth, AX role and subrole names, node count, stop
  reason, duration) to `ax-ring/` in the daemon's data directory (0700;
  files 0600): at most 16 entries of 512 KiB, at most one a minute. Nothing
  leaves the device (was 0343).

### 3. One window, one verified session

- **One window per operation.** An operation on an existing session binds
  to one window, chosen in order: focused, main, then first in `AXWindows`,
  excluding minimized windows. It stays bound by AX identity, navigates
  inside that window, and never opens an application-wide URL. Where the
  profile sets `bound_window`, the window that shows the session is the
  binding (was 0208, 0343).
- **Inspection windows.** A read-only inspection may use a window whose
  document or URL already matches the session, including a minimized one,
  and spends up to 1 s on the Claude registry lookup instead of 250 ms
  (was 0216).
- **Shared navigation executor.** `muster_agent::native_navigation` runs
  every navigation: bounded readiness, a total budget, one dispatch, the
  input generation checked before the press, and a fresh proof of the
  destination afterwards. A verified visible session is reused. A known
  native route (a Codex thread id, a unique Claude registry id) is used
  when available, else a guarded sidebar press. A dispatched route is
  never retried or switched. Attachment receives an opaque verified-surface
  token, which is not write authority (was 0095, 0343).
- **Background location.** Reuse a proven surface first. For an explicit
  operation on macOS with one session window, prefer the canonical route
  over a title. Address one noninteractive URL event to the verified PID.
  Recheck the mapping, input, window and owner before dispatch and require
  the same sole window and exact destination after dispatch, including
  read-only recovery. Inspections and multi-window operations use the
  bound sidebar without Launch Services or global input. A sidebar row is
  only a locator; the destination's id is verified after the press. A
  provider's "temporarily unavailable" alert is reported, never retried
  (was 0201, 0205).
- **Repeated thread rows.** On a region recovery pass in a single window,
  a complete sidebar may list a catalog-unique thread in both Projects
  and Recents. Only two pressable URL-free buttons with the exact title
  under these sibling sections qualify. Use Recents as the locator and
  require the normal destination ID proof before writing. Other ambiguity
  still stops the operation.
- **Late sidebar rows.** A renderer query can return before the refreshed
  list arrives. In Regions recovery, allow two more reads of a complete
  single list with more than three rows and no candidate or pagination
  control. Recheck the surface, guard and input generation within the
  original deadline. A partial list or ambiguity stops this wait. Never
  replay a press.
- **Collapsed Claude sidebar.** A bound Code window may expose only
  Show sidebar, Back and Forward. On an explicit operation with an owned
  original page, record the borrowed sidebar before one press. Read the
  expanded list afresh before normal session selection. Restore the original
  page first and collapse only a proven expanded sidebar under the same
  ownership checks. A matching button label alone proves neither state.
  A passive inspection never borrows the sidebar.
- **Sidebar grammar.** Claude row names may carry status words: bare
  `Open`, `Merged`, `Merge conflicts`, `SSH`, `Forked from <title>`. A row
  matches when its status-free name or its full visual-order name equals
  the session title. A URL-free row can also end in the exact working
  folder basename registered for the unique Claude session, after the
  title and an optional known status. Require the complete name in visual
  order and the separate passive labels. Unknown labels fail closed.
  The other sidebar reading
  rules (exact row names, metadata, sweeps) are
  [ADR 0009](0009-session-catalog.md) §8 (was 0213, 0224).
- **Claude identity.** `muster_agent::claude_identity` maps a Claude
  desktop id to its CLI session id through the app's local registry only
  when exactly one active local entry maps it. Remote, SSH, archived and
  ambiguous entries never map, and there is no title fallback. A lookup
  answers `Resolved`, `Absent` or `Unproven(reason)` with reasons
  `budget`, `unreadable`, `too_many`, `malformed`, `oversized`,
  `id_mismatch` and `not_unique`. `Unproven` is a transient
  `identity_unproven` failure, never proof of another session
  (was 0099, 0343).
- **Restore after borrowing.** When an operation navigated away from the
  session a person had open, Muster records the foreground app, window,
  session and input generation, and returns there only if none changed.
  An uncovered return runs 35 s later inside the desktop turn, and is
  skipped while Locked Use owns the console; a covered one runs before the
  Mac relocks without extending the lease. An inspection that
  must navigate is refused while local input is younger than 3 s, and the
  client retries once after 35 s (was 0203).

### 4. Local input and quiet rules

- **Target-scoped input.** `muster_agent::local_input` counts only input
  that could reach the target: keys go to the focused app, pointer events
  to the app under the pointer. An unreadable owner counts as the target.
  Activation alone does not count; gaps over 250 ms and out-of-order
  samples do. The platform samples every 50 ms while the generation was
  queried in the last 20 s (`target_input_generation`,
  `element_input_generation`, `target_input_idle`). Locked Use and native
  creation keep their Mac-wide counters (was 0115).
- **Send admission.** Before navigation or a draft write, the target's input
  must be quiet for 250 ms within 3 s, else the operation stops with
  nothing written ("The app is being used locally"). Idle compaction needs
  1 s of quiet within 30 s (was 0115).
- **Quiet route handoff.** During an uncovered Mac send, only the exact
  addressed provider may take the foreground in response to its one URL
  event. Require a quiet outgoing console, unchanged action counters, the
  same process and sole focused window, and fresh foreground admission.
  A third owner or a reverse transition stops the write. Before editing,
  isolated pointer motion can request a fresh destination read after
  250 ms of quiet within 3 s. Never repeat the route or the submit.
- **Motion during editor focus.** On an uncovered macOS Codex or Claude
  send, a successful first focus may coincide with unbuttoned mouse motion.
  Before any edit, discard that read and allow a new input generation only
  after 250 ms quiet within 3 s and fresh proof of the same empty, focused
  editor in the same session. Require an empty editor both before and
  immediately after focus. Count keys, modifiers, button events, drags and
  scrolling anywhere as conflicts. Keep the original live delivery and
  skip clearing. Never repeat focus or relax the guard after an edit.
- **Held modifiers.** No application-directed key is sent while any
  modifier is held (was 0115, 0528).
- **One desktop turn per host.** Desktop agent UI work on one host runs in
  one FIFO (`musterd::desktop_tasks`), taken before any scheduled unlock or
  UI preparation, beside the per-provider queue and cross-process app lock
  (was 0298).
- **Foreground windows.** Work that needs a foreground window is admitted
  after 3 s with no physical input reaching that window
  (`local_input::FOREGROUND_QUIET`, `quiet_foreground`), bounded at 30 s.
  During covered Codex creation only, the system-wide focused app may
  return cannot-complete or no-value. On those two errors require the
  workspace and the app to agree on foreground ownership and the sole
  window to be both main and focused. Recheck the same window throughout
  the quiet wait and operation. A contrary focus report always stops it.
  Before Muster activates another app, the outgoing foreground window must
  be quiet the same way. Background controls are preferred whenever they
  work (was 0190, 0196, 0298).
- **Windows Claude Chat.** An explicit open or send may restore the one
  signed, responsive, minimized window without requesting activation.
  Use the same window visit as Code mode if the page is fully covered.
  Refresh a stale composer through its scroll pattern and the existing
  foreground check. For background Chat, prevent activation before UIA,
  never request focus, and never activate a window during cleanup.
  An unlocked send may defer ending its existing visit for the reply
  following its confirmed prompt. Release it on completion, a different
  conversation, cancellation, local activity or a bounded deadline.
  Never extend a Locked Use lease. Require a fresh draft read even after
  a successful UIA call. Only restore prior window state while the same window, process,
  console and input generation still match. Receipt observation cannot
  restore, focus, type, navigate or press.
- **No foreground waits inside a provider queue.** Navigation that needs
  the foreground is not waited for while holding a provider queue: it
  returns a conflict. Only the guarded Locked Use OS worker may take
  covered navigation ([ADR 0004](0004-locked-use.md)) (was 0190, 0196).

### 5. Activating controls

- **Bounded delivering presses.** `Element::press_timed` gives a delivering
  `AXPress` 1.5 s and a read 0.25 s. An interrupt checks the live
  authorization immediately before delivery (was 0414).
- **Settle after receipt-less actions.** After Stop or an approval press,
  which leave no provider record, `ax_engine::settle` reads the bound view
  every 200 ms for up to 2 s. A view that read completely and did not change
  is a suspected no-op with an unknown outcome; an incomplete read leaves
  the press unjudged. Nothing presses again (was 0414).
- **Focused Space for Claude commands.** Where the profile sets
  `commands_via_focused_space` (Claude), Submit, Next and Back are
  activated by focus and one application-directed Space. AXPress is never
  tried first, and nothing follows a Space that may have arrived
  (was 0017, 0134).
- **Focus proof.** Before the Space, the form and the control are
  re-resolved and focused once, then sampled up to 6 times within 250 ms,
  25 ms apart, checking authorization and input on each sample. The
  application's focus reads as `Matching`, `Different`, `NotSupplied` or
  `Failed`. Only `NotSupplied` may use the window proof: the control's
  `AXWindow` equals the application's `AXFocusedWindow`. There are no
  refocus loops (was 0019, 0020).
- **One key sender.** `muster_platform::macos::app_keys::send` is the only
  path for single keys: it refuses while a modifier is held, picks one
  route before posting, sends one down/up pair (15 ms apart) and never a
  second route. `muster_agent::native_key::route` chooses the route. The
  default is the Accessibility keyboard call; the owner can switch with
  `muster debug key-route [auto|accessibility|process|status]`, stored as
  `agent.key_route`. The process route posts to the app's pid and counts as
  user activity, which delays the screen saver and auto-lock (was 0414,
  0528).
- **Orca typing fallback.** When Orca's Accessibility fallback types into a
  terminal, its failures use the same Conflict and Unknown wording. The
  fallback itself is [ADR 0011](0011-orca.md) (was 0528).

### 6. Question cards

- **Source of truth.** Claude `AskUserQuestion` and Codex
  `request_user_input` / `request_user_input_async` records are read from
  the transcript. Shared Rust owns question ids, validation, completion and
  submission state; answers are delivered only through the verified native
  form (was 0017, 0028, 0096).
- **Codex asynchronous questions.** They stay open after `task_complete`,
  because the desktop keeps their controls. A later `task_started` retires
  them; a provider answer record resolves them. Retirement is never an
  answer receipt, and an answer still needs the native form proof
  (was 0028).
- **Editor preparation.** Shared Rust clears, refreshes, waits and writes
  once, rebinding the editor on every observation, within 2 s. An editor
  is empty when it reads empty, or shows its placeholder with a character
  count of zero. Claude's renderer is refreshed after a clear (was 0096).
- **Codex field deletion.** A Codex question field is cleared with one
  application-directed Backspace, only after proof that its whole value is
  selected: settable, unchanged, UTF-16 range `(0, len)`, and focused.
  Selection settles within 250 ms. No second delete follows (was 0098).
- **Empty projections.** A single free-text question whose field shows a
  profile reply hint (`editor_placeholders`, Codex `Reply…`), with a
  character count equal to the UTF-16 length, selection `(0, 0)`, and the
  card's Submit disabled, is empty and is written without deletion. A Codex
  field holding one line feed, selection `(0, 0)`, no other placeholder and
  a disabled Send, is empty too; neither rule applies to multi-select cards
  (was 0101, 0463).
- **Command resolution.** The command resolver stops at the nearest
  matching button in the card, even a disabled one, and refuses two
  same-label buttons. A missing Next on a non-final page fails at once with
  "The question's Next button is not available". Claude's pager arrows
  ("Previous question", "Next question") are read as Back and Next
  (was 0101, 0134, 0461).
- **Claude pages.** Claude's first recommended option carries the profile's
  ` (Recommended)` suffix as a badge and matches with it. Shared Rust waits
  up to 3 s for the next page, refreshing the renderer on a miss. A later
  page needs its own unique enabled Back, and after Back the exact preceding
  page must show (was 0465).
- **Checked state.** A choice's checked state is read from `AXValue` first;
  `AXSelected` is a fallback only when the control has no value, and a
  mixed value is unconfirmed (recorded only in the former question-card
  fact document; no archived record).
- **Split prompts.** An optional Codex question may match a complete prompt
  split over adjacent static text siblings within one group. Exact matching,
  unique controls and the guard before any action still hold; a miss
  refreshes the renderer within the existing deadline. (was 0492)

### 7. Approval and permission cards

- **Codex approval scope.** A Codex approval control counts only when its
  complete ancestry reaches the bound web area through the main landmark,
  with no complementary, navigation or workspace tab panel between
  (`approval_scope = "main-conversation"`). This is checked at observation
  and again before dispatch; incomplete or cyclic ancestry fails closed
  (was 0018).
- **Claude permission cards.** A card is a group named by a profile prefix
  (`Permission request:`, `Claude wants to use `). Rust selects its exact
  enabled buttons and projects its request text. The interaction id binds
  to the content and the elements. The card is read again before an answer.
  A named permission card takes priority over a pending question
  (was 0099). Claude also uses a command heading without a named card.
  Require its exact question and the smallest group containing both
  uniquely matched decisions and request text. Exclude button captions
  from that text and offer only enabled, directly exposed decisions.
  This fallback cannot infer a one-time choice from a persistent grant.
- **Retained while locked.** The last complete Claude permission card stays
  visible while the screen is locked and the same process runs. It never
  authorizes input. A waiting card gets one read-only inspection through
  Locked Use per waiting episode ([ADR 0004](0004-locked-use.md))
  (was 0100).
- **Quiet speculative reads.** A speculative card read that fails shows no
  toast; only a `waiting_approval` read does. A speculative read never
  starts Locked Use (was 0213).
- **One-time menu.** An approval answers the session it actually belongs
  to. Claude's one-time permission sits behind "More allow options"; only an
  "Allow once" request expands that menu, reading never opens it, and a
  persistent permission is never substituted (was 0481).

### 8. Claude Desktop prompts and answers

- All Claude Desktop Code prompts use the bound AX composer. Questions and
  approvals use the original controls. A scoped AX Agent may recover a
  failed lookup. After a possible press, only evidence can be refreshed.
  [ADR 0005](0005-desktop-writers.md) defines the send route. Detection
  of unanswered questions still protects End Process.

### 9. Accessibility diagnostics

- Local, read-only debug actions: `muster debug ax-dump <pid|App>`,
  `ax-windows <pid|App> [x,y]` (windows, main and focused window, menu bar
  and element at a point, with AX errors), `ax-sessions`, `ax-chat` and
  `ax-question <session>` (form matching, selection and Submit
  availability, with no question or answer text). `key-route` reports and
  sets the key route. Under a locked screen AX returns the application
  element in place of windows, so window reads there are not evidence
  ([ADR 0004](0004-locked-use.md)) (was 0129, 0134).
- A question-controls timeout logs `why=` with counts and roles only (the
  prompt's exact, partial and fragment matches, per-option control counts,
  ancestor fits, editor and header presence), never text. The
  `ax-question` probe shows the same summary as `miss` (was 0134).
- AX trees are recorded with `src/muster/scripts/redact-ax-dump.py`, which
  keeps profile strings and replaces other text, and kept as fixtures in
  `muster-agent/tests/fixtures/ax` (was 0307, 0343).

### 10. Windows UI Automation

- The Windows Codex and Claude adapters use `IUIAutomation2` with 2 s
  timeouts, probe a hung window with a 500 ms `WM_NULL` round trip, focus
  only when `native_send::may_focus` allows, expand a disclosure through
  `desktop_chat::toggle_disclosure`, and refuse an elevated target ("the
  app runs as administrator") (was 0414).
- A Chromium window that is fully covered, or behind a display that is off,
  does not update what UI Automation reads. The Claude adapter puts it above
  the others for the time of a send, without activating it, and then puts
  the order and the keyboard back
  ([ADR 0005](0005-desktop-writers.md) §8). The Codex adapter does not yet:
  its link normally brings the app to the front.

## Alternatives

- **AXPress first, Space as fallback** for Claude commands: rejected,
  because a press that only focuses looks the same as one that worked, and
  a Space after a possibly delivered press could answer twice (was 0017,
  0134).
- **Title matching for Claude sessions**: rejected; two sessions can share
  a title, and only a unique registry entry proves identity (was 0099).
- **Mac-wide input counters for sends**: rejected for ordinary sends,
  because a person typing in another app would block every send. They stay
  for Locked Use and creation (was 0115).
- **The process key route by default**: rejected for this build. Every app
  Muster keys takes the Accessibility call, and the process route counts as
  user activity (was 0528).
- **An AX observer as the source of truth**: rejected; notifications are
  lossy, so they could only ever be a hint, and they are not implemented
  (was 0343).
- **Relaying a person's answer through the Claude peer**: rejected; the
  answer must arrive as the person's own input (was 0505).

## Consequences

- Every new layout of the apps can break matching. Region and label facts
  belong in profiles and fixtures, so a change is one profile edit plus one
  recording, not new shared code (was 0307, 0343).
- A press with no provider receipt can end as a suspected no-op or as
  unjudged. The client then shows `check_app_before_retry` and never
  presses for the user (was 0414).
- Foreground work waits up to 30 s for a quiet window, and a person using
  the target app stops a send with nothing written. This favours the
  person over the operation (was 0115, 0298).
- The deprecated `AXUIElementPostKeyboardEvent` call remains the default
  key route. If a macOS release stops delivering it, the switch is
  `key-route process`, with the user-activity cost (was 0414, 0528).
- Parts of the snapshot-first engine plan remain unbuilt: the shared send
  state machine and several state-machine moves to Shared Rust. The
  platform adapter still holds part of the send and question sequencing
  (was 0343).
- Records about CatDesk control are obsolete: that app is no longer
  supported (was 0343; see [ADR 0013](0013-agent-providers.md)).

## Verification

- Shared Rust unit tests: `muster-agent/src/ax_engine/*` (capture, plans,
  controls, sidebar and nested sidebar, question, settle, trust, frame,
  failure, ring, port) against the recordings in
  `muster-agent/tests/fixtures/ax` through `ReplayHost`;
  `native_navigation` and `native_navigation/restore.rs`;
  `local_input.rs`; `control_guard.rs`
  (`quiet_admission_is_bounded_and_revocable_and_idle_is_immediate`);
  `questions.rs` (asynchronous retirement, wrap-up retirement, placeholder
  and empty-line rules); `native_send.rs` (focus admission, deletion proof,
  editor waits); `native_approval.rs`
  (`locked_display_retention_never_survives_process_or_permission_loss`);
  `claude_identity.rs`; `claude_cards/tests.rs`; `claude_peer.rs`
  (`awaits_person`); `native_key.rs`; `native_sidebar.rs` (bare badges,
  forked titles); `profile.rs`.
- `muster-agent/tests/provider_names.rs` keeps provider names out of
  shared engine code.
- `muster-platform/tests/app_keys.rs` covers the key sender.
- `muster-app-core` update tests cover quiet speculative reads
  (`a_running_workers_speculative_read_never_takes_the_locked_use_path`)
  and the inspection retry.
- Ignored on-device tests, run by hand on an unlocked Mac with the app
  open: `displayed_session_surface_and_controls_on_device`,
  `session_list_look_on_device`, `single_window_sidebar_on_device`,
  `outer_web_areas_on_device`, `discovery_on_device`,
  `nested_session_disclosure_on_device` and
  `session_membership_cpu_on_device` in `macos/native_app.rs`;
  `question_form_read_on_device` in `macos/native_questions.rs`;
  `chat_page_read_on_device` in `macos/native_chat.rs`;
  `nested_session_navigation_and_restore_on_device` in
  `macos/navigation_restore.rs`.
- Open acceptance: a live multi-page Claude and Codex question card
  answered from a phone; restore of a borrowed session on an installed
  build; Windows UI Automation behaviour on an installed Windows build.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0017](archive/0017-claude-question-submit-activation.md) | Activate Claude question Submit through its verified keyboard focus | In force: §5, §6; focus proof amended by 0020; extended to Next and Back by 0134 |
| [0018](archive/0018-codex-approval-conversation-scope.md) | Scope native Codex approvals to the conversation | In force: §7 |
| [0019](archive/0019-submit-focus-sampling.md) | Sample Submit focus immediately before activation | Amended by 0020: §5 |
| [0020](archive/0020-submit-window-focus-proof.md) | Verify Submit focus within the addressed application window | In force: §5 |
| [0028](archive/0028-codex-async-card-completion.md) | Keep asynchronous Codex cards after turn completion | In force: §6 |
| [0095](archive/0095-shared-ax-navigation-and-preparation.md) | Share AX navigation and reuse verified preparation | In force: §3; Claude title fallback reversed by 0099 |
| [0096](archive/0096-question-editor-preparation.md) | Rebind and refresh question editors during preparation | In force: §6 |
| [0098](archive/0098-focused-question-field-deletion.md) | Delete a proven question-editor selection through the application | In force: §6 |
| [0099](archive/0099-local-claude-identity-and-permission-cards.md) | Bind local Claude sessions and permission cards by identity | In force: §3, §7 |
| [0100](archive/0100-locked-claude-permission-cards.md) | Observe and retain local Claude permission cards across lock | In force: §7 |
| [0101](archive/0101-question-placeholder-projection.md) | Recognize the empty optional question reply projection | In force: §6 |
| [0115](archive/0115-target-scoped-local-input.md) | Count only local input that could reach the target app | In force: §4 |
| [0129](archive/0129-ask-ax-for-windows-by-name.md) | Ask the Accessibility API for windows by name, not by walking children | Premise withdrawn by 0131 (locked screen); diagnostic in force: §9 |
| [0134](archive/0134-activate-claude-next-and-back-by-keyboard-focus.md) | Activate Claude's Next and Back through keyboard focus | In force: §5, §6, §9 |
| [0190](archive/0190-background-desktop-admission.md) | Admit desktop operations on the executor without taking foreground | Amended by 0298: §4 |
| [0196](archive/0196-foreground-waits-and-provider-queue.md) | Keep foreground handoffs out of occupied provider queues | Amended by 0298: §4 |
| [0201](archive/0201-background-claude-card-selection.md) | Locate a Claude approval card through its background sidebar | Amended by 0205: §3 |
| [0203](archive/0203-restore-native-navigation.md) | Restore a borrowed native session after an operation | In force: §3 |
| [0205](archive/0205-background-native-tasks.md) | Locate desktop sessions in the background for every operation | In force: §3 |
| [0208](archive/0208-one-window-per-native-session-operation.md) | Bind existing desktop session operations to one window | In force: §3 |
| [0213](archive/0213-bare-sidebar-badges-and-quiet-speculative-card-reads.md) | Recognize bare sidebar badges and keep speculative card reads quiet | In force: §3, §7 |
| [0216](archive/0216-background-approval-window.md) | Resolve a background Claude window for approval inspection | In force: §3 |
| [0224](archive/0224-claude-sidebar-status-in-row-name.md) | Match Claude sidebar rows whose name includes their status word | In force: §3 |
| [0298](archive/0298-desktop-task-execution.md) | Serialize desktop tasks and admit quiet foreground windows | In force: §4 |
| [0307](archive/0307-claude-scans-read-only-their-own-region.md) | Claude's scans read only their own region of the window | In force: §2, §9 |
| [0343](archive/0343-snapshot-first-accessibility-engine.md) | Snapshot-first Accessibility engine with one port per target process | In force as built: §1, §2, §3; unbuilt parts listed under Consequences; CatDesk parts obsolete |
| [0371](archive/0371-tabbed-codex-conversation-composer.md) | Recognize the primary Codex conversation in a tabbed window | In force: §2 |
| [0414](archive/0414-align-accessibility-failures-with-orca-computer-use.md) | Align Accessibility failure handling with Orca's computer use | In force: §2, §5, §10; key route amended by 0528; out-of-scope item amended by 0534 ([ADR 0024](0024-add-ons.md)) |
| [0463](archive/0463-codex-empty-answer-line.md) | Recognize a single empty line in a Codex answer field | In force: §6 |
| [0465](archive/0465-claude-question-page-readiness.md) | Match Claude's recommendation badge and wait for the question page | In force: §6 |
| [0481](archive/0481-claude-approval-publication.md) | Preserve approval results and bind Claude's one-time menu action | In force: §7 |
| [0505](archive/0505-answers-to-claude-go-through-ax.md) | Answers to a Claude question are typed, not relayed | In force: §8; route order is [ADR 0005](0005-desktop-writers.md) |
| [0528](archive/0528-one-key-sender-and-a-measured-process-route.md) | One key sender for desktop apps, with a measured process route | In force: §4, §5 |

## Amendments

- 2026-12-29 — Recover omitted off-screen windows and distinguish a quiet provider transition from user input. Verify one-way ownership, fresh evidence and rejection on competing input.

- 2026-12-29: Separate workspace and AX window notifications from worker
  polling to avoid repeated idle captures. Test coalescing, overflow,
  timer races and scoped process discovery. Check paired delivery and
  AX recovery separately on installed Macs.

- 2026-12-29: Bound idle process enumeration while preserving active
  discovery. Test watch lifetimes, worker states and the freshness
  boundary. Verify paired sends and receipts separately.

- 2026-12-29: Avoid redundant observations of unwatched windows and
  unused input watches. Verify cadence and cooldown boundaries in the
  port and daemon tests, and check paired delivery separately.

- 2026-12-28 — Avoid rejecting a still-empty editor solely because the
  pointer moved while focus settled. Exercise bounded quiet, stale proof,
  revocation, intentional input and the submission boundary with paused
  time. Verify native sends and delivery counts on paired Macs.

- 2026-12-28 — Separate Windows Claude Chat delivery from completion of
  the subsequent reply. Minimizing immediately after the user echo froze
  the accessibility tree. Verify the latest turn and stream state in
  shared tests, then check reply visibility and foreground events on
  a paired Windows desktop, both minimized and fully covered.

- 2026-12-27 — Handle frozen Chromium accessibility trees without a
  second draft write or submit. Check minimized and background sends,
  guarded focus and exact echo on the Windows desktop.

- 2026-12-25. Recognize the heading-only Claude command panel to keep
  its scope and command visible. Verify exact buttons, disabled controls,
  split menus, ambiguous groups and changed requests in native approval tests.

- 2026-12-25. Prefer the UUID in a single bound window because generated titles
  drift or disappear. Verify the navigation fixtures for stale titles,
  additional windows and a missing destination. Paired app acceptance remains open.

- 2026-12-24 — A working-folder label hid a Claude session from both
  completion and delivery. Bind it to the desktop record and allow the
  refreshed list to settle. Tested the captured row shape, wrong folders,
  duplicate titles, delayed rows and local input during recovery.

- 2026-12-24. Apply the native input requirement to all Claude prompts.
  Verify the bound recovery scope and no replay after a possible press.

- 2026-12-23 — A display cover can make system focus unavailable.
  Accept corroborated per-app window evidence for covered Codex creation
  only. Test changed owner, absent focus and multiple windows.

- 2026-12-23 — Recognize mirrored project and recent rows after a duplicate
  prevented navigation. Replay tests cover the pair and ambiguous layouts.

Later changes to this decision rewrite the sections above and add a dated
entry here: what changed, why, and how it was verified.

- 2026-12-18: the failure table follows the system header. `ax_engine::failure`
  had named -25205 "action unsupported"; the header calls it
  `kAXErrorAttributeUnsupported`, and `kAXErrorActionUnsupported` is
  -25206. A press on an element without the action therefore came back
  `UnknownOutcome` and asked the person to check the app although nothing
  had happened. Both codes on a delivering call are now `NotFound`
  (`Definite`, `check_app_view`), and neither is treated as delivered. The
  constants are `ATTRIBUTE_UNSUPPORTED` and `ACTION_UNSUPPORTED`. Verified
  by the `failure` unit tests in `muster-agent`, which also pin both values
  to the header's.
- 2026-12-22. A question panel lookup expired in both providers, and
  repeated frame scans exhausted their node budget. The AX agent may
  choose a bounded recovery tool inside the original native task. The
  controller retains the target, form, user choice, write guard and delivery
  record. A possible delivery permits evidence checks only. Replaying the
  RPC could repeat a submission. Periodic reads share a cooldown. Verify
  control recovery, changed input, incomplete trees, rate limiting and
  delayed receipts separately from installed paired acceptance.
- 2026-12-23. A complete three-button Claude sidebar concealed all sessions.
  Refreshing the renderer left it collapsed. Both states exposed the same
  button name on a Mac. Verify the surrounding controls, the current session
  and the window before operating the toggle. Replay tests cover both
  states and ambiguous layouts. Navigation tests cover cancellation, one
  dispatch and destination verification. Paired writes are checked separately.
