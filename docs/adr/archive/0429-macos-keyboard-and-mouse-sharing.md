# ADR 0429: Keyboard and mouse sharing on macOS: the input adapter, permissions, update deferral and the Flowbar guard

- Date: 2026-12-10
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed; this Mac's own capture is wired in part 3 (3a, the musterd bridge; 3b, the engine thread); source and narrow checks only, coordinator checks and device acceptance pending)
- Domain: desk
- Related: slice S9 of the desk plan
  ([desk-plan.md](../../architecture/desk-plan.md)) and
  [desk-and-displays.md](../../architecture/desk-and-displays.md) §4.4,
  §5.5, §5.7, §5.8, §5.9, §10, §14 items 14 and 16;
  [menu-bar-ui.md](../../architecture/menu-bar-ui.md) §4.11;
  [DESK_INPUT_SPEC.md](../../DESK_INPUT_SPEC.md) R8, R13, R30, R32, R37,
  R44, R73, R79, R86–R94, R96, R102–R105, R107, R111, R113, R114, R116,
  R120, R133–R135, R143–R146, R149–R151;
  umbrella ADR 0421; ADR 0423 (the source engine); ADR 0424 (the
  macOS input shim and its binding), ADR 0427 (session signals), ADR 0428
  (the `desk.v1` service with a fake adapter). It extends ADR 0417's
  update deferral set. Part 3 depends on a change to ADR 0423's source
  engine made on this branch: `Streams::seat` and `Streams::last_input`
  (DESK_INPUT_SPEC §7.16, R149–R151, with R139 items 37–48), which let the
  desk layer seat an admitted visitor in this Mac's arbitration and read
  the activity time it keeps.

## Context

ADR 0428 runs the `desk.v1` service over PeerLink with a fake input
adapter and advertises `desk.v1` only under test. ADR 0424 binds the macOS
input shim to the clean-room engine on its own engine thread. ADR 0427
reports sleep, lock, console and screen signals. Nothing yet connected
them, so a real Mac could not take part in a desk:

- the daemon never started the macOS adapter or advertised `desk.v1`;
- availability ignored the session and the shim's displays;
- nothing released injected input before a sleep, or recovered input a
  crash left down;
- musterd reported no input permission and could not ask for one;
- the hourly updater (ADR 0417) could restart musterd in the middle of
  someone's typing on another Mac;
- Flowbar's Universal Control could run its own tap on the same Mac.

The slice landed in two commits and a round of review fixes. The first
commit wired the adapter, availability, will-sleep, the crash record and
the readiness hand-offs. The second added the permissions, a
first-admission notice (removed again by the owner, §3), the update
deferral and the Flowbar guard. The
review fixes made a panicked engine thread an adapter failure, coalesced
pointer placements, kept `INTERRUPTED` for the interruption limit, gated
the macOS-only items, and recorded the missing capture as an open owner
decision. This record covers all three, and part 3 below.

This Mac's own capture was not part of any of them. The coordinator
decided, under the approved plan, that it lands in S9 as part 3 under this
ADR (Departures). Part 3a is the musterd half on every platform with the
fake adapter; part 3b runs it on the engine thread (Decision §6), and a
round of review fixes on part 3, this record's last commit, follows. With
it a Mac running this build sends its keyboard and mouse to another Mac.

## Decision

### 1. The macOS adapter in musterd (part 1)

- **Which adapter runs.** `desk::adapter::Adapter` is either the fake
  adapter in the desk engine's task (`Adapter::Fake`, every platform's
  tests and the only adapter off macOS) or an engine thread
  (`Adapter::Thread`, `desk::mac::ThreadSide`). On macOS the daemon binary
  sets `DaemonConfig.desk`; a desktop that listens then starts the service
  with `Spec::Mac` (`muster_platform::macos::desk_input::EngineThread`) and
  advertises `desk.v1` (`DeviceInfo.services`). Tests and embedded daemons
  never start it. Tests drive the same wiring with the fake adapter on an
  engine thread of the same kind (`Spec::FakeThread`).
- **The clipboard (integration with ADR 0431).** `desk::start_service`
  takes the adapter `Spec` and an optional clip launcher.
  `Daemon::start_desk_adapter` passes `Spec::Mac` with the bundle's
  pasteboard helper (`clip::panel::PanelLauncher`), so the shipped macOS
  daemon declares `CLIP` and shares the clipboard under ADR 0431's two
  gates. A Pause (`SetEnabled{false}`, also from "Pause Sharing and
  Quit"; menu-bar-ui §4.2 and §4.12) ends the helper and aborts every
  transfer both ways, as the chord and a stopped run do. Clip streams
  bind to the same per-peer links as this Mac's capture and a visitor's
  input. Tests keep their own starts: `start_desk` (no launcher, so no
  `CLIP`), `start_desk_with_pasteboard` (`FakePasteboard`) and
  `start_desk_on_engine_thread` (no launcher).
- **Jobs and hand-offs (R32, R37).** The target engine and the shim handle
  live on the engine thread; the desk engine reaches them through jobs
  (`Runner`, `mac::call` with a timeout). Inbound input is buffered per
  stream in an `InboundQueue` and moved with one job when the buffer goes
  from empty to non-empty. A pointer-only visitor's placements (R92) go the
  same way: only the stream's latest placement is kept and moved with its
  buffer, so a burst of motion is at most one pending job and cannot fill
  the bounded job queue that the will-sleep release, the inhibit and the
  stream releases need.
- **Readiness (R143).** The thread starts with the service whether or not
  sharing is on, so the Mac's displays are known. Its first job replays the
  crash record, applies a recorded inhibit and measures the capabilities,
  which make it ready. Five seconds without readiness are reported once. A
  failure ends the thread (which destroys the handle and restores local
  control); only the owner restarts it, by turning sharing off and on. A
  thread that ends without reporting, as a panic does (its unwinding
  destroys the handle), is the same failure (`AdapterFailure::Thread`): its
  sink owns a guard (`mac::ThreadEnd`) whose drop tells the desk engine
  after any `Stopped` report, so the Mac does not stay ready while every
  job is refused.
- **Tap retry (R87).** `TAP_REENABLE_FAILED` stops the tap and starts it
  again after 3 s, at most three times a minute; then it is an adapter
  failure. The tap runs only while this Mac's capture is armed (Decision
  §6); a retried tap that starts again re-arms capture that is still
  wanted. R87's interruption limit is the desk engine's, which hears the
  engine thread's escapes.
- **Availability (§5.8, R73).** `desk::session::Feed` turns the session
  signals into `Availability` suspensions. The adapter adds `Displays`
  without a usable display (R72) and a failed adapter for one that cannot
  post (R103). The engine thread re-reads displays while the desk is
  active.
- **Will-sleep (ADR 0427).** A will-sleep hook releases everything the
  target engine injected before the sleep is acknowledged, within 900 ms of
  the 1 s hook bound; the visitor is revoked with `ASLEEP` at the next tick.
- **Crash record (R144).** `desk.held` in musterd's state directory follows
  the injected modifiers and buttons (atomic rename, no fsync), is replayed
  when the adapter starts, before anything is armed, and is emptied after a
  recovery and after an orderly stop. An orderly stop joins the engine
  thread, which calls `muster_input_destroy`.
- **Inhibit (R94).** Locked Use's inhibit fence and its clearing are
  answered through `Reach`, on the engine thread within 2 s, or recorded
  and applied when the adapter starts.

### 2. Permissions (R102–R105)

- **Who reads.** musterd reads its own grants (R102): the shim's
  `permissions` and `request` run on the engine thread. The thread reads
  them when it prepares, every 5 s (`PERMISSIONS_EVERY`) and after a
  request, and keeps the last read in a slot `Reach` shares. The fake
  adapter in the task is read on demand. Nothing prompts automatically.
- **`DeviceState.input_monitoring = 22` and `post_event = 23`.** On macOS,
  "granted" or "missing" (denied or never asked) from that read; "" off
  macOS or while no adapter has read them, as for `screen_recording`.
- **`Request.device_request_input_monitoring = 348`** (local owner only,
  like the other permission prompts) asks Input Monitoring through the
  adapter and answers `DeviceInfo` with the values read again. Off macOS it
  is `UNAVAILABLE`.
- **`DeskRequest.request_permission = 14`** takes the input-spec
  `mi_request` value (0 Accessibility, 1 Input Monitoring, 2 Listen Event,
  3 Post Event), asks once on the owner's explicit action (R105) and
  answers `DeskStatus`. Another value is `INVALID`; without a desk service
  it is `UNAVAILABLE`.
- **`DeskStatus.permissions = 7`** is a `DeskPermissions` message: the four
  R104 `Access` values (`DeskAccess`: unknown, granted, denied, not
  determined) and `restart_required`. That is true when the adapter
  measured a failed tap or cleared key bits under a granted preflight
  (`InputCapabilities.restart_required`), or measured no injection while
  Post Event now reads as granted: macOS caches grants per process, so
  only a restarted musterd (the ADR 0227 full restart) sees them. Absent
  while no adapter runs. The tap is measured by an arm, not at readiness
  (§6): `ThreadSide` keeps what the last arm that could not send measured
  and uses readiness only until then. An arm that can send answers
  without its measurement, so key bits cleared under a granted key
  preflight on a pointer-only arm (R104, R105) are not reported yet
  (Verification, clean-room follow-up).

### 3. No first-admission notice

- **Owner decision, 2026-12-10: the Mac being driven shows no banner.**
  Part 2 had added one (menu-bar-ui §4.11, then item 2): at each source
  Mac's first admission of a local day, musterd showed "Mac-A is using
  this Mac's keyboard and mouse" and "Press ⌃⌥⇧X on it to return"
  through the notice helper. The owner chose to remove it.
- The release hint now appears only in the source Mac's panel while it
  sends or points (`release_hint`) and in Settings › Keyboard and mouse
  (menu-bar-ui §4.11). The driven Mac's own panel keeps its status line
  and Take Back (menu-bar-ui §4.2).
- Removed with it: `desk::notice`, kv `desk.noticed` and
  `DeskStore::first_admission`, `Adapter::shows_notices` and
  `ThreadSide::is_mac`, `DeskSnapshot.notices`, and the catalog keys
  `admission_notice_title` and `admission_notice_body`. A `desk.noticed`
  record that an earlier build of this branch wrote stays in kv unread.
- Kept: the notice helper (`muster_platform::macos::notice::Notice`, ADR
  0087, 0128), which other features use, and musterd's muster-i18n
  dependency (`check-layers.py`, MODULES.md) for the texts in §4 and §5.

### 4. Updates while sharing (extends ADR 0417's deferral set)

- `Daemon::update_deferral` keeps ADR 0417's reasons (a Remote desktop
  session, CLI turns) and adds the desk's: "keyboard and mouse are being
  shared with Mac-B" (`t!(desk::UPDATE_DEFERRED, mac = …)`, the roster
  name). It applies while `Desk::sharing_with` names a Mac.
- The desk engine publishes `sharing_with` every tick (50 ms) and clears
  it when it stops:
  - this Mac's source is Sending or Pointing: the Mac its input is on;
  - otherwise, the visitor admitted here, if its input was seen in the
    last 5 minutes (`OCCUPANT_IDLE`). The admission itself counts as
    input; heartbeats do not, so a pointer parked here stops holding the
    update back after 5 minutes (A16).
- "Or that holds anything" (§5.5) is covered by the same rule: a source
  that holds a key or button sends `Held` at least every 250 ms (R120),
  which is input, and this Mac releases what a stream holds after 1 s
  without input. So a visitor that holds anything always had input in the
  last second.
- As in ADR 0417, only the unattended lease is refused (`BUSY` with the
  reason); the attended lease from Settings is granted.

### 5. The Flowbar guard (D2; desk-and-displays §14 item 16)

- `desk::flowbar` matches a running process whose executable is named
  `FlowbarInput` **and** that runs inside an app bundle whose identifier
  is `local.flowbar.Flowbar`. Flowbar's main app has the same identifier
  and is never matched, so Flowbar may keep running; a `FlowbarInput` in
  any other bundle, or outside one, is not matched either.
- The processes come from a `ProcessLister`. The macOS daemon binary uses
  libproc (`muster_platform::macos::procs::executables_named`,
  `bundle_for_executable`) and Core Foundation
  (`flowbar::bundle_identifier`). Every other daemon, tests included, lists
  nothing unless a test injects a lister
  (`Daemon::set_desk_processes`); no test looks at real processes.
- **Refusal.** `DeskRequest.set_enabled(true)` and `resume` are refused
  with `CONFLICT` "Disconnect Universal Control in Flowbar"
  (`t!(desk::DISCONNECT_FLOWBAR)`) while the helper runs, and write
  nothing. The text never says to quit Flowbar.
- **Stop.** While a desk service runs, a guard task checks at once and
  then every 2 s while sharing is on. If the helper runs, it turns sharing
  off with `stopped_reason = "flowbar"`; the engine sends this Mac's input
  home and refuses visitors. The stop is sticky: sharing stays off until
  the owner turns it on, which checks again. `DeskStatus.mode` is then
  `PAUSED`, and `DeskPolicy.stopped_reason` says why. `INTERRUPTED` stays
  the interruption limit's (`stopped_reason` "interrupted"): menu-bar-ui
  §3.6 shows it as "Sharing stopped after repeated interruptions" with
  "Turn On Again", an action the guard would refuse.
- The check runs off the async runtime (`spawn_blocking`).
- **Since ADR 0450** sharing is on by default, so the guard runs on every
  Mac with a desk service. At service start it looks up whether Flowbar is
  installed (Launch Services, cached for 60 s). Only if it is does it check
  at once and then every 2 s, and it also checks every 2 s while it watches
  a hold an arm found. Every arm still checks for itself. The sticky stop
  above applies only after the owner chose on. While the owner never
  chose, a live helper holds sharing off with nothing written: the status
  reads off with `stopped_reason` "flowbar" and `enabled_by_default` set,
  and sharing is on again by itself once the helper ends.

### 6. This Mac's own capture (part 3)

**Ownership.** Two owners share this Mac's keyboard and mouse. The
clean-room source engine (ADR 0423) arbitrates the whole desk on the
engine thread and crosses at once, as Flowbar does: it routes every event
of this Mac's hardware and is the oracle for where this Mac's input is.
musterd's desk engine (`desk::engine`) owns the source side of
desk-and-displays §5.4 and every frame on the wire: it admits per target,
holds a crossing at the edge until `Admit`, restamps every event, and
vetoes a crossing only after the fact, by a recall the engine thread
applies only if this Mac's stream is still on that Mac. Part 3a built the
musterd half on every platform with the fake adapter; part 3b runs it on
the engine thread.

**The view (`desk::capture`, pure).** The source engine routes over the
desk engine's view (`CaptureView`: the layout stamp, the topology, the
sharing members and the walls):

- **Walls** leave the topology, so a moving pointer stops at their edges
  and never skips past them:
  - no entry here, not a roster candidate, or incompatible;
  - linked with no `Status` yet;
  - a seat known to be busy (`LOCAL_ACTIVE`, or `REMOTE` for another
    source);
  - an available Mac that does not grant this Mac input (not granted);
  - `REMOTE_CONTROLLED` (menu-bar-ui §4.2, a Remote host);
  - a relayed path the Mac does not allow (§14 item 9);
  - a refusal hold (`REFUSAL_HOLD`, 2 s) after a refused or unanswered
    `Enter`, lifted early by the Mac's next `Status`, a new layout stamp or
    a new run epoch;
  - a resume wall (`RESUME_WALL`, 10 s) after the link to the Mac this Mac
    was entering or on was lost, or went silent under a captured crossing
    (its link and its last `Status` outlive the silence until the link
    times out), lifted early once it links again and sends its `Status`
    (§4.6 step 5). It replaces ADR 0428's
    `RESUME_WINDOW`: no `Enter` goes out by itself; the person still
    pushing into that Mac crosses again, under a new generation.
- **Offline members** are skipped, not walls (§5.8, R91): an `UNAVAILABLE`
  Mac, whatever the reason (sharing `PAUSED`, the desk `STOPPED`, asleep,
  covered, …), and a Mac with no link.
- Every other Mac is a member from its `Status`: `POINTER_ONLY` with
  placement is a cursor target (R92); a locked Mac is a pointer source
  (R93). This Mac's own panels and the Mac a crossing is entering or on
  are never walls.
- **Pinning (§5.10).** The view is pinned to the layout a crossing entered
  under while it lasts and re-pinned at Home, and given to the engine
  thread only when it changed.

**The desk engine (§5.4).** It holds Home, Entering(T, request),
Sending(T, generation) and Pointing(T, generation):

- **Entering.** The source engine's first event for T while Home sends
  `Enter` (the event's desk point; pointer-only when T is a cursor target
  or this Mac a pointer source) under the pinned layout, and waits up to
  max(300 ms, 2 × RTT). The events that follow wait in `Pending`, bounded
  like an input stream (R32: 256 events or 256 KiB, motion coalesced; a
  discrete event that does not fit resets it).
- **Restamping.** `Admit` flushes them in order, restamped for the
  admission: T's generation, sequences from 1, the run's epoch, and their
  source time in nanoseconds of the engine clock (R13). Later events take
  the next sequence; `ReleaseAll`, which shares the events' counter (R28
  item 2), and `Leave` both carry the one after the last event sent. The engine thread's stamps are informational. A
  discrete event that does not fit the input stream goes Home with
  `OVERLOADED` (R32, §4.7).
- **Leaving.** The source engine leaving T sends `ReleaseAll` and `Leave`;
  an event for another Mac stands for that release if it was not seen. A
  late `Admit` is answered with `ReleaseAll` and `Leave` as before.
- **Guarded recall and holds.** A refusal or the `Enter` timeout recalls
  the source engine and holds T (`REFUSAL_HOLD`); a revoke, silence and a
  lost link (both with the resume wall) and a run stop recall it. The engine
  thread recalls only if this Mac's stream is still on T
  (`SourceEngine::target() == Some(T)`), so a recall that crosses a newer
  route does nothing. Outputs for a Mac the desk engine recalled from are
  dropped until it is seen leaving it or routing elsewhere; then a recall
  still waiting for room on the engine thread is dropped too, so it cannot
  undo a later crossing into that Mac. Keystrokes
  typed while Entering are dropped with a refusal (Departures).
- **Pointing.** A pointer-only admission is `DeskMode` `POINTING`: only
  motion goes (R92, R93); a placement (`Outgoing::Place`) becomes a motion
  to its point without a delta (`Motion { at, 0 }`); T is a cursor target
  while it lasts.

**Arming** follows `muster_desk::policy::Sharing`: started when sharing
turns on or the run becomes active (interruptions count afresh), paused
for good when the owner turns sharing off or the run stops, paused and
re-armed when this Mac's availability, readiness or displays change (R73,
R143); other Macs' changes only change the view. An arm needs sharing on,
the run active, the adapter ready and this Mac available or pointer-only,
and never runs while Flowbar's Universal Control is connected (D2: it
turns sharing off instead). Escapes go to the policy: the release chord
stops the run on every Mac (R89, R90); the third interruption within 60 s
turns sharing off with the sticky `stopped_reason` "interrupted" (R86,
R87, §5.9), which `DeskStatus` shows as `INTERRUPTED`.

**On the engine thread (part 3b).** `desk_input::Engine` gains the
capture calls, which `desk::mac::ThreadSide` sends as jobs:

- `capture_arm(epoch, topology, members, fresh)` reads the permissions,
  starts the filtering tap unless it runs, measures what it captures (R44,
  R103), and arms the source engine over the view only if this Mac can
  send its pointer (R105); `fresh` clears the interruption count. It
  answers `Armed { epoch }`, or `NotArmed { caps }` after stopping the
  tap. The tap does not run before the first arm.
- `capture_disarm(trigger, stop_tap)` disarms (which returns this Mac's
  stream home with R113's order) and stops the tap when sharing ends;
  `set_view` applies a new topology and members and syncs; `recall(from,
  trigger)` is the guarded recall above. The source engine keeps its own
  edge rules: no crossing while a button is held (R111), the park point
  away from hot corners (R114) and entry by a posted motion (R116).
- **R30 on the engine thread.** Input for another Mac is coalesced per
  target (motion within 4 ms, scroll changes within 8 ms); key, button and
  phase-boundary events flush it first, as do a `Release` and input for
  another target. The engine thread parks no longer than the next
  coalescer deadline.
- **R107.** Events the source engine routes to this Mac itself are
  delivered here through the target engine on this Mac's own stream, with
  its `Release` releasing there; they are not sent to the desk engine. A
  placement for this Mac is dropped. Of several placements for one target
  only the latest goes, before the next other output.
- **Own-hardware takeover (R8 item 1, §5.6 rule 1, D17).** A visitor's
  stream is seated in this Mac's arbitration when it opens, at the
  `Enter`'s desk point (`Streams::seat`, R149). A seat refused because
  this Mac's own input is active within 1.5 s or holds a key or button
  closes the stream again, and the desk engine revokes the visitor with
  `LOCAL_INPUT`. While the source engine is disarmed the seat is recorded
  and made at the next arm. Once seated, this Mac's own input that claims
  its displays makes the source engine emit `Ended { visitor, this Mac }`:
  the engine thread closes the visitor's stream (its `release_all`, so
  nothing more of it is injected) and the desk engine revokes it with
  `LOCAL_INPUT`. While this Mac's own stream is on another Mac, a seat
  keeps it from coming back onto the seated displays (R145, R150). Every
  path that closes or releases a visitor's stream unseats it
  (`Streams::end`).
- **Local use.** While sharing is wanted, the desk engine samples this
  Mac's own use every tick (`Streams::last_input` and the physically held
  set, R151), which feeds its seat's occupancy; the sample also brings
  the crash record up to date (R144).
- `ThreadSide` keeps a pending disarm, the arm asked for after it, the
  latest view (an equal one is not queued again) and one recall, and
  queues them again in that order at the next tick when the job queue is
  full: an arm never replaces a disarm, which must release the crossing
  first (R96), since `capture_arm` re-arms an armed source engine without
  disarming it. The desk engine takes its capture as disarmed when it asks
  for the disarm, and `ThreadSide` drops the answer to an arm that a
  later disarm overtook, so a late `Armed` never re-marks it armed.
  Without an engine thread an arm is answered `NotArmed` and a disarm
  `Disarmed` at once. `adapter_message` routes the engine thread's
  outputs, acknowledgements, samples and Secure Input to the desk engine.
- **The tap retry (R87)** runs only while the tap is wanted (armed since
  the last disarm that ended sharing): a disarm that ends sharing drops a
  pending retry, a tap failure after it only stops the tap, and a retry
  that finds the tap running (an arm started it since) leaves it, where a
  second `tap_start` would be refused and counted as a failure.
- **The end of the engine thread.** Only a running engine thread polls
  Secure Input, and a new one reports it only once it is on, so its end
  (`Stopped`, or the thread's `Ended`) reports Secure Input off. A desk
  engine whose task ends without its orderly stop (a panic) drops
  `ThreadSide`, which stops and joins the engine thread: `Reach` shares
  the runner, and the thread must not keep this Mac's capture armed and
  its input suppressed with nobody reading it.

**Secure Input (R133, R134; owner decision D9).** The engine thread polls
it; while it is on, this Mac's edges are solid and a crossing comes home
(`ReleaseTrigger::SecureInput`), so the Mac it was on hears `ReleaseAll`
and `Leave` with `SECURE_INPUT`. `SECURE_INPUT` is added to
`DeskStatus.reasons` and changes neither the mode, this Mac's seat nor its
`Status`.

**Status.** Pointing is `DeskMode` `POINTING`, ranked where Sending is (a
visitor here still shows as receiving); the update deferral covers it as
it covers Sending (§4).

**Hooks left for S10.** Placement and Locked Use: this Mac offers no
placement as a member (`capture::own_member`), and a locked source keeps
the filtering tap it armed with, where R93 asks for a listen-only tap of
motion only. The Remote viewer's capture (R146) reaches the source engine
through `SourceEngine::set_remote_viewer_capture`, which nothing calls
until `DeskRequest.remote_capture` lands. A Remote host on another Mac is
already a wall (`REMOTE_CONTROLLED`).

### Departures from the design

- **This Mac's own capture: resolved by part 3 (§6).** The first two
  commits left it unwired and asked the owner where it lands. The
  coordinator decided under the approved plan (desk-plan S9, whose device
  acceptance moves a real pointer between Macs): part 3 of S9, before S9
  merges, with `desk.v1` advertised. Part 3a wired the desk engine with the
  fake adapter; part 3b wires the engine thread.
- **Departures of part 3 that remain:**
  - `ReleaseAll` and `Leave` for an exit the engine starts (it moved on,
    came home, was disarmed or answered a recall) carry reason `NONE`,
    except `SECURE_INPUT` while Secure Input is on; the design names no
    reason for them.
  - Keystrokes typed while Entering are dropped when the `Enter` is
    refused or times out: the source engine suppressed them and routed
    them to T, and a recall does not re-inject them here.
  - A Mac that cannot send its pointer (`receive_only`, or a measured tap
    without the pointer types) never arms its source engine, so it does
    not detect its own hardware taking a visitor's place: its visitor's
    seat is recorded but not made until an arm.
  - menu-bar-ui §4.2 makes a Mac whose owner has not turned sharing on a
    wall ("Mac-C isn't sharing"); desk-and-displays §5.8 makes a `PAUSED`
    or `STOPPED` Mac traversable like an offline one, and R91 skips it.
    This ADR follows §5.8; the owner and S16 reconcile the panel text.
- **Part 3a's choices where the bridge design was silent or the code
  differs:**
  - The not-granted wall applies only to an available Mac. A target
    reports no input right whenever its own state refuses every right
    (muster-core `allows` needs sharing on, the run active, no cover and
    no lock), so the design's rule would make a paused or stopped Mac a
    wall, where §5.8 and R91 make it offline.
  - This Mac's member state comes from all of its conditions with the
    sharing switch and the run taken as on (`capture::own_member`), not
    from the session alone: a cover, a blackout, a Remote host session or
    a failed adapter also make it unavailable.
  - The desk engine, not the adapter, records the arm, the view and the
    recalls (`DeskSnapshot.capture`), which the engine thread's
    acknowledgements fill.
  - The test handle's `capture` takes a list (`capture_all`) so a burst
    lands in one turn of the desk engine. `secure_input` and
    `remote_host` stand in for the engine thread's Secure Input report and
    a Remote host session in tests.
  - Events dropped after a recall or while pointing are counted in
    `DeskSnapshot.capture.dropped`; no `DeskDropBucket` fits them and part
    3 changes no proto. An overflow while entering also counts
    `INPUT_OVERLOADED`.
  - A placement with no captured input before it takes the desk engine's
    clock as its source time. Part 3b keeps this: `Outgoing::Place`
    carries no time from the engine thread, and this Mac sees a
    placement target only once another Mac offers placement (S10).
  - A Mac admitted pointer-only without offering placement stays a cursor
    target while this Mac points on it, not until its next `Status`: the
    target's first `Status` after the admission (occupancy `REMOTE`)
    would end it at once.
  - A crossing whose target has no link or input stream recalls the
    source engine with `PEER_LOST` and holds the Mac for `REFUSAL_HOLD`.
  - The desk engine does not check its own walls before sending `Enter`:
    the source engine routes only within the view it was given, and a
    target whose seat changed since then refuses, which is the recall
    and the hold above.
  - The arm's Flowbar check lists the processes on the desk engine's task,
    once per arm, rather than off the runtime like the guard.
- **Part 3b's choices where the bridge design was silent or the code
  differs:**
  - On `Ended { visitor, this Mac }` the engine thread closes the
    visitor's stream with `TAKEN_BACK` rather than only releasing it, so
    nothing more of the visitor's is injected before the `Revoke`; the
    desk engine revokes the visitor whatever its own source state, because
    the source engine emits `Ended` before the release of the Mac this
    Mac's stream came back from.
  - A seat refused by R149 closes the stream on the engine thread and
    reports `SeatRefused`, which revokes that admission with `LOCAL_INPUT`
    rather than letting the visitor drive a Mac its owner is using.
  - This Mac's own stream is delivered here with every gate open: it is
    this Mac's own hardware, and a lock disables the tap first (R135).
  - Of placements for one target only the latest goes, before the next
    other output (as the target already coalesces placements, part 1).
  - An arm that cannot send stops the tap; a disarm that only
    pauses (a display or availability change) keeps it running, and one
    that ends sharing stops it.
  - Readiness no longer starts the tap (`ThreadSide` prepares with capture
    off); the first arm starts and measures it. `restart_required` comes
    from the last arm that could not send (§2).
  - A captured crossing whose link went silent leaves the resume wall, as
    one whose link closed: the design's silence rule (§4.6) names no hold,
    and the Mac's last `Status` may still show it free.
  - The test handle's `deafen`, `lose_status` and `hear` stand in for a
    path that loses a peer's frames, or only its `Status`, while its
    links stay open.
  - The engine thread's Secure Input report reaches the desk engine
    (`Effect::SecureInput`) in place of the test handle's stand-in.
- **`DeskStatus.permissions`** is one `DeskPermissions` message rather than
  the design sketch's `repeated PermissionState` (§4.4). The four R104
  values and `restart_required` are what app-core needs to build the
  menu-bar-ui `PermissionRow`s (`PermissionState` there is an app.proto
  ViewModel type).
- **Display language.** The two texts musterd sends over RPC, the update
  deferral's reason and the Flowbar `CONFLICT`, render in the daemon's
  language until ADR 0412 slice 3 sends keys that the client renders (ADR
  0412 rejects translating daemon text in place; menu-bar-ui §10 item 5).
  They are catalog entries now, so slice 3 only has to send their keys.
  The desk shows no text of its own on this Mac's screen (§3).
- **The Flowbar stop in the panel.** menu-bar-ui has no row for it. The
  stop reports `PAUSED` with `stopped_reason` "flowbar" (Decision §5). For
  S16: when `stopped_reason` is "flowbar", show "Disconnect Universal
  Control in Flowbar" and offer no plain "Turn On Again", which musterd
  refuses with that text while the helper runs.
- **The R105 re-read cadence.** musterd re-reads every 5 s whenever the
  adapter runs, not only while Settings is open: the reads are preflight
  calls and never prompt.
- **The first-admission notice** that menu-bar-ui §4.11 asked of S9 is
  not built: the owner removed it (§3), and menu-bar-ui §4.11 and §9.4
  and desk-plan S9 were changed to match.

### Proto numbers

Part 3 adds no proto field: `DeskMode` `POINTING` (3) and `DeskReason`
`SECURE_INPUT` (28) already exist.

On 2026-12-10 every local and `origin` branch and `HEAD` (54 refs) were
checked: none used these numbers in these messages, and none defined the
new names.

- `DeviceState`: `input_monitoring = 22`, `post_event = 23`.
- `Request` (oneof `req`): `device_request_input_monitoring = 348`, with
  the new empty message `DeviceRequestInputMonitoringRequest`.
- `DeskRequest` (oneof `op`): `request_permission = 14`. 12 and 13 stay
  left for `remote_capture` (S10) and `restart_adapter`.
- `DeskStatus`: `permissions = 7`.
- New message `DeskPermissions` (1 `accessibility`, 2 `input_monitoring`,
  3 `listen_event`, 4 `post_event`, 5 `restart_required`) and new enum
  `DeskAccess` (0 unknown, 1 granted, 2 denied, 3 not determined).

## Alternatives

- **Read the permissions in `device_state` directly.** The shim's
  permission functions are handle-less (R37), but the Rust binding reaches
  them through the engine thread's `Shim`, and a TCC preflight on every
  device state build is wasteful. The engine thread's last read, at most
  5 s old and refreshed after every request, is enough.
- **Count heartbeats as occupant input.** A parked pointer would then hold
  updates for as long as the link stays up, which §5.5 and A16 rule out.
- **Track held keys separately for the deferral.** R120 already makes a
  holding source send input at least every 250 ms, so a second held-key
  tracker in musterd would only repeat the target engine's.
- **Stop the whole desk (the run register) for Flowbar.** The conflict is
  two taps on one Mac; stopping every Mac's desk would punish the others.
  Turning this Mac's sharing off is local and sticky.
- **Match Flowbar's bundle identifier alone.** That would also match
  Flowbar's main app, which stays installed and running where it hosts
  other services (D2).
- **Keep a first-admission notice on the driven Mac**, shown by musterd
  because the app may not run while musterd shares (menu-bar-ui §4.12).
  Part 2 built it; the owner removed it on 2026-12-10 (§3).

## Consequences

- A macOS desktop that runs the daemon binary advertises `desk.v1`, sends
  its own keyboard and mouse to other Macs while its sharing is on, and
  takes visitors with the real adapter; it is unavailable while asleep,
  locked, off the console, with its screens asleep or without a usable
  display.
- The desk engine holds the whole §5.4 source protocol, walls, holds and
  the sharing policy; the engine thread arbitrates and crosses at once,
  coalesces per target and delivers this Mac's own stream locally. ADR
  0428's resume window is gone: after a lost link nothing enters a Mac by
  itself.
- This Mac's own hardware takes its displays back from a visitor (D17)
  only while its source engine is armed: a Mac that cannot send does not
  detect it.
- An engine thread that panics leaves the Mac `ADAPTER_DOWN` until the
  owner turns sharing off and on, like any other adapter failure.
- The app can show permission rows from `DeviceState` and `DeskStatus` and
  offer "Request Access" and a restart; that UI is a later slice.
- Unattended updates wait while this Mac shares keyboard and mouse,
  extending ADR 0417's deferral set; ADR 0417 itself is unchanged. An idle
  parked pointer no longer holds them after 5 minutes.
- Flowbar can stay installed and running; only its Universal Control must
  be disconnected for Muster's sharing to run.
- No banner appears on the driven Mac: the release hint is on the source
  Mac's panel while it sends and in Settings (§3).
- musterd gains a muster-i18n dependency.

## Verification

### Run by the slice author (2026-12-10, macOS build Mac)

Every cargo run followed `cargo clean -p muster-proto -p muster-i18n -p
muster-platform -p musterd` in the same build lock, because other
worktrees share the target directory.

**Part 1 (`302be1f0`)** recorded no runs of its own, so only the trees of
part 2 and of the review fixes below were checked. Part 1's six
integration tests are among the 36 `desk_service` tests that pass there:
`release_all_before_will_sleep_ack` (required by desk-plan S9 and
desk-and-displays §11), `session_signals_suspend_the_desk`,
`crash_record_follows_and_is_replayed`,
`locked_use_inhibit_releases_then_fences`, `engine_thread_follows_displays`
and `adapter_failure_waits_for_the_owner` (the last two on macOS only).
Its unit tests `desk::mac::tests::tap_retry_then_failure`,
`desk::mac::tests::readiness_deadline` and the `desk::held` and
`desk::session` tests are among the `desk::` unit tests.

**Part 2 (`d6f50a41`):**

- `gen-protos.sh` for Swift and HarmonyOS (the cached protobufjs-cli
  1.3.3), then `swift build --target MusterCore`: pass. Part 2 generated
  the Swift with `protoc-gen-swift` 1.43.0 rather than the pinned 1.38.1
  (`Package.resolved`); the review round regenerated with 1.38.1 and the
  committed files did not change (below).
- `cargo check -p muster-platform -p musterd --tests`: pass, no warnings.
- `cargo clippy --no-deps -p muster-platform -p musterd --tests`: no
  finding in a changed file, the integration tests included. The findings
  it prints are existing ones in untouched files (`build_info.rs:37`,
  `desktop_session/host.rs:420`, `service_access.rs:151-152`,
  `desktop_tasks.rs:120`, `tests/access.rs:719-724`), so `-- -D warnings`
  stops there. Without `--no-deps` it stops earlier, at the existing
  `muster-agent` `projection.rs:240` `clone_on_copy`.
- `cargo fmt --check` on the two packages: only the untouched
  `musterd/examples/local-dev.rs` and `desktop_session/occupancy.rs`
  differ, as before.
- `cargo test -p musterd --test desk_service`: 36 pass, three runs in a
  row, with these 5 new:
  - `update_deferred_while_sending_or_occupied`
  - `parked_visitor_stops_deferring_after_idle`
  - `flowbar_input_helper_blocks_arm`
  - `first_admission_noticed_once_a_day`
  - `input_permissions_reported_and_requested`

  The first run of the new tests failed once, in
  `flowbar_input_helper_blocks_arm`: it asserted that the test handle's
  `Enter` is refused while sharing is off, which ADR 0428's minimal source
  does not do (it goes Home at the next tick; Departures). That assertion
  was removed.
- `cargo test -p musterd --lib desk::`: 29 pass, including the new
  `desk::flowbar::tests::only_the_input_helper_in_flowbar_counts`,
  `desk::notice::tests::local_days_are_consecutive` and
  `desk::store::tests::first_admission_is_once_per_mac_per_day`, and
  `desk::tests::desk_requests_refused_from_a_member`, which now covers
  `request_permission`.
- `cargo test -p musterd --lib --
  setup_permission_tests::screen_recording_prompt_is_local_only` (now also
  Input Monitoring): pass.
- `cargo test -p muster-platform --lib -- lists_executables_by_file_name`
  (new): pass.
- `scripts/check-adr.sh origin/main`, `scripts/check-public-content.py`,
  `scripts/check-i18n.py` and `src/muster/scripts/check-layers.py`: pass.

**Review fixes:**

- `cargo check -p muster-platform -p musterd --tests`: pass, no warnings.
- `cargo clippy --no-deps -p muster-platform -p musterd --tests`: no
  finding in a changed file; the same existing findings in untouched files
  as above.
- `cargo fmt --check` on the two packages: only the same two untouched
  files differ.
- `cargo test -p musterd --lib -- desk::`: 31 pass, with the new
  `desk::mac::tests::engine_thread_panic_is_a_failure` and
  `desk::mac::tests::placements_coalesce`.
- `cargo test -p musterd --test desk_service`: 36 pass, two runs in a row;
  `flowbar_input_helper_blocks_arm` now expects `PAUSED`.
- `cargo test -p musterd --lib -- setup_permission_tests` (15) and `cargo
  test -p muster-platform --lib -- lists_executables_by_file_name`: pass.
- The shim test (`DeskInputTests.m` with `DeskInput.m`, built with `xcrun
  clang` as block O documents): all tests passed (529793 checks).
- `gen-protos.sh` for Swift with the pinned `protoc-gen-swift` 1.38.1 and
  for HarmonyOS with protobufjs-cli 1.3.3: `git status` shows no change to
  `muster.pb.swift`, `app.pb.swift`, `muster.js` or `muster.d.ts`. Then
  `swift build --target MusterCore`: pass.
- `scripts/check-adr.sh origin/main`, `scripts/check-public-content.py`,
  `scripts/check-i18n.py` and `src/muster/scripts/check-layers.py`: pass.
- Not run: anything off macOS. The three items only macOS uses
  (`adapter::restart_required`, `Adapter::shows_notices`,
  `session::Feed::asleep`) are now gated, by reading every new item's
  callers; only the Linux job (L) shows that no dead code is left there.

**Part 3a (`21ab7c86`, on the merge of the source admission branch):**
only `musterd` changed, so every cargo run followed
`cargo clean -p musterd` in the same build lock.

- `cargo check -p musterd --tests`: pass, no warnings.
- `cargo test -p musterd --lib desk::capture`: 8 pass, all new:
  `classify_busy_remote_controlled_ungranted_relay_and_unknown_are_walls`,
  `classify_unavailable_paused_stopped_and_unlinked_are_offline_members`,
  `classify_pointer_only_with_placement_is_cursor_target`,
  `classify_never_removes_own_panels_or_current_target`,
  `holds_lift_on_status_stamp_epoch_or_after_two_seconds`,
  `resume_wall_lifts_on_relink_status_or_after_ten_seconds`,
  `pending_bounds_reset_and_restamps_from_one` and
  `pending_pointer_only_keeps_motion_and_turns_place_into_zero_motion`.
- `cargo test -p musterd --lib desk::diagnostics`: 2 pass; `cargo test -p
  musterd --lib desk::`: 39 pass.
- `cargo test -p musterd --test desk_service`: 54 pass, three runs in a
  row on the committed code (the last after a clean), and once before the
  last engine change, with 18 new `capture_*` and `update_deferred_while_pointing` tests
  and `resume_only_previous_target_after_reconnect` rewritten for the
  resume wall (no `Enter` by itself; a crossing after the relink enters
  under a new generation). `late_admit_after_enter_timeout_frees_seat`,
  `update_deferred_while_sending_or_occupied`,
  `flowbar_input_helper_blocks_arm` and
  `diagnostics_percentiles_from_sim_schedule` (now fed source times in
  nanoseconds) still pass.
- `cargo clippy --no-deps -p musterd --tests`: no finding in a changed
  file; the existing findings in untouched files listed above.
- `rustfmt --edition 2024` on the changed files: applied; the untouched
  `desktop_session/occupancy.rs`, which it also reaches, was left as it
  was.
- `scripts/check-adr.sh origin/main`, `scripts/check-public-content.py`,
  `scripts/check-i18n.py` and `src/muster/scripts/check-layers.py`:
  pass, with the new files staged.
- Not run: anything off macOS, the engine thread's arms (no-ops until
  3b), and whole-crate tests of `musterd` beyond the `desk_service` binary
  and the `desk::` unit tests.

**Part 3b:** `muster-platform` and `musterd`
changed. The first check after the edits failed to resolve
`muster_core::policy::DeskRight` and `muster_proto::desk` from another
worktree's stale artifacts in the shared target directory; every cargo
run after it followed `cargo clean -p` of muster-core, muster-proto,
muster-desk, muster-platform and musterd (or of the crates changed since
the previous run) in the same build lock.

- `cargo check -p muster-platform -p musterd --tests`: pass, no warnings.
- `cargo test -p muster-platform --lib --` with the 11 new
  `macos::desk_input::tests` names: 11 pass, on the committed code:
  `deliver_own_device_events_locally_r107`,
  `deliver_ended_releases_visitor_taken_back`,
  `coalesces_motion_per_target_within_4ms_r30`,
  `flushes_coalesced_before_release_and_retarget`,
  `serve_parks_until_coalescer_deadline`,
  `set_view_applies_members_and_walls`,
  `recall_only_if_still_on_that_target`,
  `open_stream_seats_visitor_and_close_unseats`,
  `capture_arm_only_when_can_send_and_clears_interruptions_when_fresh`,
  `capture_disarm_stops_tap_when_asked` and
  `local_use_from_last_input_and_physical_held`. Their first run failed
  once, in the R107 test, which expected a key up where the target engine
  releases with `release_all`; the test now asserts the posted motion,
  key down and release all. Before the last two engine changes (the R107
  assertion and stopping the tap only while one runs), `cargo test -p
  muster-platform --lib -- macos::desk_input` ran the whole module: 32
  pass, the existing tests included. The second change made the existing
  `desk::mac::tests::tap_retry_then_failure` fail (it feeds
  `TAP_REENABLE_FAILED` with no tap running and expects a stop), so the
  tap retry keeps part 1's unconditional `tap_stop`; it passes again.
- `cargo test -p musterd --test desk_service --` with the four new
  `threaded_*` names: 4 pass, three runs in a row on the committed code:
  `threaded_capture_follows_sharing`,
  `threaded_flowbar_input_helper_blocks_capture_arm`,
  `threaded_display_change_disarms_and_rearms` and
  `threaded_seated_visitor_taken_back_by_own_input`. The whole
  `desk_service` binary: 58 pass, once before the last engine change and
  once on the committed code.
- `cargo test -p musterd --lib -- desk::mac::tests desk::engine::tests
  desk::capture::tests desk::fake::tests`: 16 pass on the committed code
  (existing tests whose calls changed).
- `cargo test -p muster-desk`: 182 pass.
- `cargo clippy -p muster-platform -p musterd --tests -- -D warnings`
  stops at the existing `muster-agent` `projection.rs:240`
  `clone_on_copy`; without `-D warnings` it reports no finding in a
  changed file, only the existing ones in untouched files listed above.
- `rustfmt --edition 2024` on the changed files but `lib.rs` (a one-line
  change; it reaches the untouched `desktop_session/occupancy.rs`, which
  differs as before): applied.
- `scripts/check-adr.sh origin/main`, `scripts/check-public-content.py`,
  `scripts/check-i18n.py` and `src/muster/scripts/check-layers.py`: pass,
  with the changed files staged.
- Not run: anything off macOS, a real tap, posted events or a TCC prompt
  (every test uses a fake shim or the fake adapter), and whole-crate
  tests of `muster-platform` and `musterd`.

**Review fixes on part 3 (this record's last commit):** only `musterd`
changed. Two reviews of part 3 found that a disarm waiting for room in
the job queue could be replaced by the arm after it, leaving a crossing on
its target; that a late `Armed` re-marked a disarmed capture armed; that a
recall waiting for room could undo a later crossing; that a captured
crossing whose link went silent left no wall while the Mac's last
`Status` still showed it free; that a panicked desk task left the engine
thread running with capture armed; that Secure Input stayed on in the
desk engine after its engine thread ended; that a tap retry could restart
an unwanted tap, or stop a running one; that `restart_required` ignored
what an arm measured; and that no test showed the arm's own Flowbar
check. Decision §2 and §6 and the Departures record the fixes.

Clean-room follow-up (`desk_input.rs`, not changed here):
- `desk_input::Engine::capture_arm` should disarm a source engine that is
  not disarmed before it re-arms, in both its `Armed` and `NotArmed`
  branches, so an arm alone never leaves this Mac's stream on its target
  (R96). `ThreadSide` now always queues the disarm before the arm, so
  this is defence in depth.
- `desk_input::CaptureAck::Armed` should carry the `InputCapabilities`
  the arm measured (R44, R104, R105), so `restart_required` also reports
  key bits cleared under a granted key preflight on a pointer-only arm.

Every cargo run followed `cargo clean -p` of the crates it checks in the
same build lock (muster-core, muster-proto, muster-desk, muster-platform,
musterd and muster-cli for the first, musterd and muster-cli after).

- `cargo check -p muster-desk -p muster-platform -p musterd -p muster-cli
  --tests`: pass, no warnings.
- `cargo clippy -p muster-desk -p muster-platform -p musterd --no-deps
  --tests -- -D warnings` stops at the existing findings in untouched
  files (`build_info.rs:37`, `desktop_session/host.rs:420`,
  `service_access.rs:151-152`, `desktop_tasks.rs:120`); without `-D
  warnings` it also lists `tests/access.rs:719-724` and nothing in a
  changed file.
- `cargo test -p muster-desk`: 182 pass. `cargo test -p muster-platform
  desk_input`: 32 pass.
- `cargo test -p musterd desk::`: 43 unit tests pass, with the new
  `desk::mac::tests::tap_retry_follows_sharing`,
  `disarm_then_arm_in_order_and_stale_answers_dropped`,
  `dropped_side_stops_the_engine_thread` and
  `secure_input_off_when_the_engine_thread_ends`, and
  `tap_retry_then_failure`, which now arms first and checks
  `restart_required` after an arm whose tap did not start.
- `cargo test -p musterd --test desk_service`: 60 pass, with the new
  `capture_silent_target_walled_until_it_links_again` and
  `capture_rearm_checks_flowbar_before_the_guard`. The first failed at its
  wall assertion with the silence hold taken out, and its first version,
  without `lose_status`, passed either way (Mac-B's last `Status` showed
  it busy), so it was rewritten.
- `rustfmt --edition 2024` on the changed files: applied.
- `scripts/check-adr.sh origin/main`, `scripts/check-public-content.py`,
  `scripts/check-i18n.py` and `src/muster/scripts/check-layers.py`: pass.
- Not run: anything off macOS, a real tap, and whole-crate tests of
  `muster-platform` and `musterd`.

### Integration with clipboard sharing (2026-12-10, macOS build Mac)

S9 was merged onto main, which already had S11 (ADR 0431). Then the
macOS daemon's `Spec::Mac` start was given the `PanelLauncher` (Decision
§1). The checks below ran after `cargo clean -p muster-core -p
muster-proto -p muster-desk -p muster-platform -p musterd -p muster-cli`,
in the build lock:

- `cargo check -p muster-desk -p muster-platform -p musterd -p muster-cli`,
  with and without `--tests`: pass, no warnings.
- `cargo clippy --no-deps` on the same crates with `--tests`: no finding in
  a changed file. Only the known findings in unchanged files remain.
- `cargo test -p musterd --test desk_service`: 64 pass. These are S9's
  tests with S11's four clipboard tests appended, including
  `clipboard_stops_on_pause_and_chord` and
  `clipboard_three_nodes_8mib_no_echo_input_unaffected`.
- `cargo test -p musterd desk::`: 46 unit tests pass.
- `cargo test -p muster-platform desk_input`: 32 pass.
  `cargo test -p muster-platform pasteboard`: 6 unit and 2 integration
  tests pass.
- `cargo test -p muster-cli desk`: 4 pass. `cargo test -p muster-desk`:
  186 pass.
- Both `gen-protos.sh` scripts were run: the Swift one with the pinned
  `protoc-gen-swift` 1.38.1, the HarmonyOS one with protobufjs-cli 1.3.3.
  The auto-merged `muster.pb.swift`, `muster.js` and `muster.d.ts` equal
  the fresh output.
- `rustfmt --edition 2024 --check` on the changed files,
  `scripts/check-public-content.py`, `scripts/check-i18n.py`,
  `src/muster/scripts/check-layers.py` and `scripts/check-adr.sh
  origin/main`: pass.
- Not run: anything off macOS (no `x86_64-unknown-linux-gnu` target on
  this Mac), and a test that starts the bundle's helper through the desk
  service. `PanelLauncher` is still covered only through its client and
  helper tests (ADR 0431).

### Removing the first-admission notice (2026-12-10, macOS build Mac)

The owner's decision (§3) removed the banner after the integration above.
Only `musterd`, the muster-i18n catalog, `check-layers.py`'s comment and
the documents changed; `muster-desk`, `desk_input.rs` and
DESK_INPUT_SPEC.md did not. The tests that part 2 added for the banner
(`first_admission_noticed_once_a_day`,
`desk::notice::tests::local_days_are_consecutive` and
`desk::store::tests::first_admission_is_once_per_mac_per_day`) are
removed. The checks below ran after `cargo clean -p musterd -p muster-cli
-p muster-i18n`, in the build lock:

- `cargo check -p musterd -p muster-cli -p muster-i18n --tests`: pass, no
  warnings.
- `cargo test -p musterd --test desk_service`: 63 pass.
- `cargo test -p musterd desk::`: 44 unit tests pass.
- `cargo test -p muster-i18n`: 5 pass. `cargo test -p muster-cli desk`: 4
  pass.
- `rustfmt --edition 2024 --check` on the changed Rust files,
  `scripts/check-public-content.py`, `scripts/check-i18n.py`,
  `src/muster/scripts/check-layers.py` and `scripts/check-adr.sh
  origin/main`: pass.
- Not run: anything off macOS. musterd still uses muster-i18n on every
  platform (the update deferral in `lib.rs` and the Flowbar refusal), so
  the dependency stays.

### Review fixes on the integration (2026-12-10, macOS build Mac)

The review of the integration compiled musterd off macOS for the first
time. It found three warnings that S9 brought in, against the review-fix
record above, which said the macOS-only items were gated:
`InputCapabilities` and `Access` were imported in `desk/adapter.rs` for
every platform but used only by the macOS `restart_required`, and the
`Desk.feed` field is read only by the macOS `Desk::feed()`. The two
imports are now gated on macOS. The field is still written on every
platform (`lib.rs` builds the desk with it), so it takes
`#[cfg_attr(not(target_os = "macos"), allow(dead_code))]`, as the
`session.rs` items do. Nothing changed on macOS. The Departures sentence
on display language now says the desk shows no text of its own, because
other features still use the notice helper (§3).

Every cargo run followed `cargo clean -p` of the crates it checks for its
target, in the build lock:

- `cargo check -p musterd --tests --target x86_64-pc-windows-gnu`: the
  three warnings are gone, and no other warning is in a file this branch
  changed. The 48 lib warnings left are existing ones in unchanged files
  (`multica`, `locked_use/mod.rs`, `desktop_session/host.rs` and
  muster-agent's `catdesk_app.rs` and `deepseek_app.rs`).
- `cargo check -p musterd --tests --target aarch64-apple-ios`: the lib
  has no warnings. The lib tests have 2, in the unchanged
  `desktop_session/occupancy.rs` and `desktop_session/engine.rs`.
  `cargo check -p muster-ffi --target aarch64-apple-ios`: no warnings.
- `cargo check -p muster-desk -p muster-platform -p musterd -p muster-cli
  -p muster-i18n`, with and without `--tests`: pass, no warnings.
- `cargo clippy --no-deps` on muster-desk, muster-platform, musterd and
  muster-cli with `--tests`: no finding in a changed file. Only the known
  findings in unchanged files remain.
- `cargo test -p musterd --test desk_service`: 63 pass. `cargo test -p
  musterd desk::`: 44 unit tests pass. `cargo test -p muster-platform
  desk_input`: 32 pass. `cargo test -p muster-platform pasteboard`: 6
  unit and 2 integration tests pass. `cargo test -p muster-i18n`: 5 pass.
  `cargo test -p muster-cli desk`: 4 pass.
- `rustfmt --edition 2024 --check` on the changed Rust files,
  `scripts/check-public-content.py`, `scripts/check-i18n.py`,
  `src/muster/scripts/check-layers.py` and `scripts/check-adr.sh
  origin/main`: pass.
- Not run: Linux and Android, because this Mac has no
  `x86_64-unknown-linux-gnu` target and no Android NDK. The desk code
  has only macOS and not-macOS paths, so Linux takes the same paths as
  the Windows and iOS checks above. The Linux job (L) still confirms it
  under `-D warnings`.

### Coordinator checks still to run

The full checks for S9 in the desk plan:
- C (the check suite);
- R `-p muster-platform -p musterd` (whole-crate tests; only the
  `desk_service` binary and the named unit tests above were run here);
- G (generated bindings);
- O (`DeskInputTests.m` again);
- X+ios;
- L+apple+swift (the Linux container and native macOS checks, including
  the app targets that consume `muster.pb.swift`). The Linux job is the
  first build of the desk modules off macOS, under `-D warnings`.

None of these were run here, for any part. Part 3 changes no proto and
no shim, so G and O have nothing new from it; R and L are the first runs
of `desk::capture` and the engine thread's capture with the whole crates
and off macOS. Whole-crate tests of
crates other than muster-desk, `cargo test --workspace`, `swift test` and
`xcodebuild` were out of scope. muster-app-core and muster-cli were not rebuilt; they build
`DeviceState` and `DeskRequest` with `..Default::default()` or by variant
and should not need a change.

### Only devices can show

Nothing here was run on a device: every part runs only with fake shims
and the fake adapter.

The desk plan's S9 list, on Mac-A, Mac-B and Mac-C with grants and Take
Back through the `muster desk` CLI:

- input-spec D1–D6, D8–D14, D15, D16–D22, D24 and D25;
- desk-and-displays A1, A2, A3, A4, A5, A6, A11, A12, A13 and A16;
- A10, the input and desk-stop half: the desk stops, there is no
  automatic resume, and `muster desk resume` on Mac-B starts it again;
- the Flowbar guard: with Flowbar's Universal Control connected on Mac-A,
  turning sharing on is refused with "Disconnect Universal Control in
  Flowbar"; after Disconnect in Flowbar, with Flowbar still running, it
  succeeds; connecting Universal Control while sharing is on turns it off;
- record OPEN-2, OPEN-3, OPEN-4, OPEN-5, OPEN-7, OPEN-8, OPEN-9 and
  OPEN-11, and A13's numbers, which decide S21.

This Mac's own capture (part 3) adds what to observe on those runs:

- the time from the push at the edge to the first event on the target,
  against the `Enter` timeout of max(300 ms, 2 × RTT), over a direct link
  and over a relayed one;
- a refused or unanswered `Enter`: the cursor stays at the edge, the
  keystrokes typed while it waited are dropped (Departures), and the Mac
  is held for 2 s;
- after the link to Mac-B drops while Mac-A is on it, Mac-A crosses again
  only into Mac-B, under a new generation, once Mac-B links again and
  sends its `Status` (A12; the resume wall);
- Secure Input on Mac-A (a password field focused): its edges are solid,
  a crossing comes home with `SECURE_INPUT`, and Mac-A's status shows it;
- the release chord ⌃⌥⇧X stops the run on every Mac;
- three interruptions within 60 s (for example tap timeouts) turn sharing
  off as `INTERRUPTED` until the owner turns it on again;
- a locked Mac-A moving the pointer across the desk (R93, R135): what
  part 3's filtering tap allows before S10's listen-only tap;
- the rates R30 leaves on the wire: motion at most one per 4 ms and
  scroll changes one per 8 ms per target, under a fast mouse and a
  trackpad.

**R102 TCC attribution is unverified.** R102 expects the grants to be
attributed to the Muster bundle, while today Settings asks the person to
enable musterd's own entry for Accessibility
(`src/native/apple/MusterApp/Sources/MusterUI/DesktopSetupView.swift:59-67`,
signed `dev.linsheng.musterd`). Which identity macOS attributes the
preflight and prompt answers to, and whether `restart_required` then
clears after a restart, only a device shows.
