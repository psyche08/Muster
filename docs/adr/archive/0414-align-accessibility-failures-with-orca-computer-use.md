# ADR 0414: Align Accessibility failure handling with Orca's computer use

- Date: 2026-12-09
- Status: Superseded by [ADR 0006](../0006-accessibility-control.md) on 2026-12-18 (was: Accepted; slice 1 (macOS failure classes, settle, trust, frames) and slice 2 (Windows UIA bounds, foreground, disclosure, elevated targets) and slice 3 (recovery-key transport) implemented with source tests, installed-device acceptance pending. D8's key measurement and D9's fallback key route are amended by [ADR 0528](0528-one-key-sender-and-a-measured-process-route.md); D10 is amended by [ADR 0534](0534-an-ax-agent-addon-with-background-ax-commands.md), which allows background actions in owner-chosen apps under its admission rules)
- Domain: ax-control
- Related: [ADR 0343](0343-snapshot-first-accessibility-engine.md) (D5, D7), [ADR 0017](0017-claude-question-submit-activation.md), [ADR 0098](0098-focused-question-field-deletion.md), [ADR 0115](0115-target-scoped-local-input.md), [ADR 0131](0131-a-locked-screen-explains-the-missing-windows.md), [ADR 0351](0351-covered-lease-skips-foreground-admission.md), [ADR 0412](0412-display-strings-in-english-and-chinese.md) (slice 3)
- Renumbered from 0401, which `main` had already used

## Context

The user asked to compare the computer-use code of Orca (stablyai/orca:
`native/computer-use-macos`, `native/computer-use-windows/runtime.ps1`,
`native/computer-use-linux/runtime.py` and `src/main/computer`) with Muster's
Agent Halo Accessibility stack, and to align Muster where Orca is better. A
research pass read both trees, and a second pass checked each finding against
the code. Orca was read only, never run.

Muster's design is stronger in most places, and this ADR keeps those parts
unchanged (K1 below): the per-process AX gate with priorities, replayable
snapshot captures, the Transient / Definite / UnknownOutcome failure classes,
sends confirmed by provider receipts with no replay, local-input generations
and `control_guard`, Locked Use, target identity by code signature, renderer
refresh through hit tests, the content-free diagnostic ring, and the closed
Orca.app RPC allowlist.

What Orca adds is a set of measured facts about Chromium, Electron and macOS
that Muster lacked or handled less precisely:

1. **Timeouts.** Orca counts `kAXErrorCannotComplete` (-25204) as "the app did
   not answer" only when the call waited at least 90% of its messaging
   timeout. It treats an unanswered press or value write as "may have taken
   effect", because a fallback after a delivered but unanswered press once ran
   the action twice. Muster called every -25204 a `NodeRead`. Its Stop press
   mapped any error to `Error::Unavailable("AX press failed")` after
   `delivery_attempt()` (`native_app.rs` `interrupt`). The daemon ledgers
   interrupts, and `settle()` in `musterd/src/handler.rs` records any error
   that is not `UnknownOutcome` as `Rejected`, "not sent". A Stop that fired
   while Electron's main thread was busy streaming, when a 0.25 s reply is most
   likely to time out, was therefore reported to the phone as failed, and a
   retry could stop the next turn.
2. **Re-reading after an action.** Orca re-observes for about 1 s after every
   action and flags `suspected_noop`, because an AX call can succeed and do
   nothing. ADR 0343 lists such no-ops on Claude and Codex. Muster returned
   from Stop right after the press and ran one observation after an approval
   press that decided nothing.
3. **Permission and lock.** Orca reads trust again for up to 1.5 s because new
   processes see transient TCC denials, checks the lock before calling
   Accessibility missing, and treats `kAXErrorAPIDisabled` (-25211) as a stale
   grant. Muster took one `AXIsProcessTrusted` reading, merged "not trusted"
   with "signature mismatch" into "desktop Accessibility identity check
   failed", never constructed its own `Kind::PermissionMissing`, and retried
   -25211 as a transient read error.
4. **Windows on another Space.** `AXWindows` leaves out a window on another
   Space or in full screen until something has read it, while the app still
   names it as its focused or main window. Muster's window choice outside
   inspection kept the focused and main windows only when `AXWindows` also
   listed them (`session_window.rs`, `native_scan::preferred_window`), and it
   reported an app whose windows are all on another Space as having none.
5. **Recovery guidance.** Orca maps each error code to next steps. Muster's
   messages are free English built at each call site, so no shell can localize
   them or give the same guidance twice.
6. **Windows.** Orca checks for hung windows with `WM_NULL` and
   `SMTO_ABORTIFHUNG`, measures the foreground around UIA pattern calls,
   chooses Expand or Collapse by state, and refuses elevated targets. Muster's
   UIA client has no IUIAutomation2 timeouts, its Chat-mode readiness step
   calls `SetFocus`, and `press` always expands.

Measured on the three Macs of the fleet before this change (musterd logs
since late September 2026, counts only):

| Mac | `send_press` stages | `press_result=Ok` | press errors | `echo_miss value=whitespace` | other `echo_miss` |
| --- | ---: | ---: | ---: | ---: | ---: |
| M1 Max | 865 | 340 | 0 | 0 | 45 |
| m4mini | 2235 | 803 | 0 | 0 | 52 |
| m4pro | 500 | 197 | 0 | 1 | 7 |

No press error and no `AX press failed` line was logged in that period. The
timeout classification is a correctness fix for the ledger, not a response to
an observed rate.

## Decision

The decisions below port Orca's measured facts and pure policies into Shared
Rust (`muster_agent::ax_engine`). The platform adapters only report facts
and perform bounded actions. No Orca code is copied, so no Orca license
notice is needed; the policies credit Orca's design in their module comments.

### D1. Timeouts and delivering calls are classified in one place (slice 1)

`ax_engine::failure` gains `Kind::AppNotResponding` (Transient before
delivery) and a pure `classify_status(stage, code, elapsed, timeout,
delivering)`:

- -25211 (`kAXErrorAPIDisabled`) is `PermissionMissing` (Definite): the system
  refused the call, and nothing reached the app.
- -25204 after at least 90% of the timeout is `AppNotResponding`. Sooner, it
  is an ordinary `NodeRead`.
- On a delivering call (a press, a value or focus write), -25202 (invalid
  element) and -25205 (action unsupported) reached no control that acts. They
  stay `Stale` and `NotFound`. Every other error on a delivering call reached
  the app and may have taken effect. It becomes `UnknownOutcome`, and nothing
  repeats it.

The macOS adapter adds `Element::press_timed()`. It raises that proxy's
messaging timeout to `DELIVERY_TIMEOUT` (1.5 s) for the press only, measures
the elapsed time, and restores the 0.25 s read timeout. Walk reads keep 0.25
s. The Stop, approval, navigation and send presses use it. Stop and approval
map a press failure through the classifier, so an interrupt whose press
errored is now `UnknownOutcome`, which the ledger keeps undecided instead of
"not sent". A navigation press that may have switched the view says so but
stays "not sent", because no submission happened. The send path already
waited for a provider receipt after any press result; it now records
`press_status`, `press_ms` and `took_foreground` in its trace.

`interrupt` now calls `control_guard::check()` before
`delivery_attempt()`, as `respond` does.

### D2. Stop and approval presses are read again (slice 1)

`ax_engine::settle` is a pure policy over two reads of the bound view. After
the press it reads every 200 ms for at most 2 s and returns
`Changed{StopGone | CardGone | CardChanged}`, `SuspectedNoop` or `Unjudged`.
It never presses again. An incomplete read proves nothing: `SuspectedNoop`
needs at least one complete read after the press, and a budget spent on
incomplete reads only is `Unjudged`.

- **Stop.** The "before" read is one bounded `LiveHost` controls capture
  (budget 600 ms) of the bound web area. Each later read is another capture
  with the same budget, not a live walk (ADR 0343 D4). A complete capture
  whose composer button is no longer Stop is `StopGone` and returns `Ok`.
  `SuspectedNoop` returns `Error::UnknownOutcome("Stop was pressed but the
  turn still shows running; check the app before pressing it again")`. A
  "before" capture that does not show exactly one enabled Stop as the
  composer's button cannot be judged against. It keeps today's `Ok` and
  records `settle=unjudged`.
- **Chat-mode Stop** (`native_chat.rs`, shared by macOS and Windows) had the
  same fault: a press error after `delivery_attempt()` became "not sent". Any
  press error there is now `UnknownOutcome`, because the Windows adapter
  cannot tell a refused pattern call from an unanswered one yet. The press is
  then settled against snapshots of the conversation: `StopGone` when the
  located conversation no longer offers Stop.
- **Approval.** The "before" read is the observation `respond` already makes.
  Later reads run the same observation, and the card is fingerprinted by its
  interaction id and offered option titles. A card that left or changed its
  options returns `Ok`. `SuspectedNoop` returns `UnknownOutcome`, and the card
  stays pending.
- **Send** keeps its provider receipt. The "composer emptied and Stop shown"
  signal already exists as `WorkingQueuePress` (ADR 0343), so no second signal
  is added.
- **Question answers** keep their own resolution check through the question
  source.

The budget is 2 s rather than Orca's 1 s because Claude can take longer to
end a turn that is running a tool. A slower effect reads as an unknown
outcome, never as a failure.

### D3. Trust is settled and explained in a fixed order (slice 1)

`ax_engine::trust` holds the policy:

- `settled()` reads trust again every 100 ms for up to 1.5 s while it says no.
  A trusted process answers on the first read and never waits.
- `Refusal::of(trusted, locked, signed)` checks in order. A lock explains an
  untrusted reading (`ScreenLocked`). Untrusted with the screen unlocked is
  `PermissionMissing`. A signature mismatch is `Error::Invalid`.

`select_session` and controller `attach` use it through `admission()`.
Attach runs it on a blocking thread, because an untrusted reading can wait
1.5 s. The lock only explains an untrusted reading. It is never a pre-check,
so Locked Use (ADR 0131, ADR 0351) still drives apps behind the lock.

-25211 becomes `PermissionMissing` everywhere it is classified:
`classify_status`, `AxFailure::stopped` for a walk that stopped on it,
`native_scan::repeat_scan` (no longer repeated), and a new
`FrameState::AccessibilityStale` for a window list refused with it. The
message tells the person to turn Muster off and on in System Settings.

### D4. Windows on another Space are named, and the app's own window counts (slice 1)

- `native_scan::merge_windows` adds the focused and main windows to the
  `AXWindows` list where it left them out. `session_window::selected` uses it
  on every path, as `sole()` and inspection already did. A window on another
  Space that the app names as focused or main is now chosen instead of being
  reported as missing.
- `frame::Windows` gains `on_screen` and `off_screen`. These are counts of the
  process's layer-0 windows of at least 100 × 100 points with non-zero alpha,
  read from `CGWindowListCopyWindowInfo`. The read takes owners, layers,
  bounds and alpha only. It reads no titles and needs no Screen Recording
  permission. It runs only when Accessibility listed no window at all.
- `FrameState::OnOtherSpace` is the state when Accessibility lists none while
  the window server holds the app's windows off screen and none on screen.
  Its failure is the new `Kind::OtherSpace` (Definite), and its message asks
  the person to show one window on this Space once.

The window server cannot tell a window on another Space from a window the app
has ordered out without destroying it. Orca uses the private
`SLSCopySpacesForWindows` for that, and Muster does not. An app that keeps a
hidden window after its last window was closed is therefore reported as
"on another Space or in full screen" rather than "no open window". Both are
Definite refusals, and showing the app's window fixes both.

The remote-token lookup of other-Space windows (private API) and
`_AXUIElementGetWindow` window ids are not adopted. They would need their own
ADR.

### D5. Failures carry a stable recovery key (vocabulary in slice 1, transport in slice 3)

`Recovery` is a fixed vocabulary with stable keys: `retry`, `wait_for_app`,
`check_app_before_retry`, `unlock_mac`, `toggle_accessibility`,
`show_window`, `show_window_space`, `leave_input_idle`, `check_app_view`.
`Kind::recovery()` maps every kind to one key. `AxFailure::recovery()`
returns `check_app_before_retry` for any failure met after a delivery
attempt, whatever its kind. Every `ax_failure` log line now carries
`recovery=<key>` after `class=`. The existing fields keep their names and
order.

The transport is a later slice. An additive `OpResult.recovery` string
carries the key from the operation's `control_guard::Delivery` to the
client. The client renders it through `muster-i18n` (ADR 0412 slice 3), not
through a catalog of this ADR, so the Mac's language never reaches the phone.
That slice regenerates the Swift and HarmonyOS protobuf bindings. Clients
branch on the key, never on the message.

Slice 3 carries the key this way:

- **Noted where the error is made.** `AxFailure::into_error` notes the
  failure's recovery and the error's message on the operation's
  `control_guard::Delivery` (the last one noted wins; outside a delivery
  scope nothing is kept). `failure::unknown_outcome` does the same with
  `check_app_before_retry` for undecided outcomes that have no kind of their
  own: a Stop or approval a settle saw no effect of (D2), a chat-mode Stop
  press error, and a question answer that failed after a write.
- **Taken only for its own error.** After `ledgered` settles a tracked
  operation (send, respond, interrupt) as `REJECTED` or `UNKNOWN`, it sets
  `OpResult.recovery` (field 5) only when the result's message contains the
  noted error's message. A failure the operation recovered from, or an error
  from elsewhere, adds no key. The ledger line logs `recovery=<key>`. A
  duplicate replay of an earlier result carries none, because the ledger
  stores no key.
- **Rendered by the client.** `muster-app-core` maps the key through
  `Recovery::from_key` to the `recovery` domain of the `muster-i18n` catalog
  and appends the hint to the host's message (`{message} — {hint}`) before
  any view sees the result. Toasts, the answer card's error and the send
  row's error all show it, with no shell change. An empty or unknown key
  leaves the message as it is, so an older client ignores a newer key and a
  newer client shows nothing extra for an older host.

### D6. Delivering steps record whether they brought the target forward (slice 1)

The send, approval and Stop traces record `took_foreground=0|1`. It is 1 when
the frontmost process after the step is the target and was another one
before. Only the pid comparison is recorded. Orca notes that Electron
activates itself a run-loop turn after a press, so Stop and approval sample it
after their settle reads. Send samples it right after the press.

No new refusal is added. The target-scoped input generation (ADR 0115)
already refuses keys after self-activation once a person types. The trace
measures how often activation happens.

### D7. Windows: bounded UIA calls, foreground and patterns (slice 2)

- `IUIAutomation2` gets connection and transaction timeouts (2 s), so a hung
  provider no longer holds a call for UIA's default. A `WM_NULL`
  `SendMessageTimeout` with `SMTO_ABORTIFHUNG` (500 ms), or a window Windows
  already marks hung, fails the read (`stopped by the hang probe`) or the
  call with `UIA_E_TIMEOUT` before anything reaches the window. It runs
  before each tree read and each element call, in Chat mode and in the
  Codex desktop adapter alike. Chat mode does not use `ax_engine` failure
  classes yet, so the error keeps today's mapping: unavailable before a
  delivery attempt, and `UnknownOutcome` for a Stop press after one (D2).
  Naming it `Kind::AppNotResponding` waits for Chat mode to adopt those
  classes.
- The Chat-mode Focus readiness step calls UIA `SetFocus`, which may
  activate the window. `native_send::may_focus` lets it run only when the
  target owns the foreground window or a console lease covers the
  operation. Otherwise the step is skipped and readiness times out as "send
  button not ready" instead of taking the foreground. A Focus that ran logs
  `took_foreground` from `GetForegroundWindow` before and after. macOS
  focuses through `AXFocused` without activating the app, so the rule never
  skips it there.
- `press` on an `ExpandCollapse` element toggles it, as `AXPress` does on
  macOS: Shared Rust's `toggle_disclosure` picks Collapse for an expanded
  element, Expand for a collapsed or partly expanded one, and refuses a
  leaf. Windows used to expand whatever the state.
- Chat mode (`require_chat_process`) and the Codex desktop adapter
  (`attach_code`) read the target's token integrity level. A target above
  the daemon's level fails at once ("runs as administrator"), because UIPI
  drops the input Muster would send it. An unreadable level counts as not
  elevated, as before.

### D8. Measured first, then decided

- **NBSP and CRLF in the draft echo (Orca's `sameText`).** One whitespace echo
  miss was found in about 3600 send presses across three Macs (table above).
  The echo and the provider receipt both stay exact. Relaxing the echo while
  the editor submits NBSP would turn a safe "not sent" into an unknown outcome
  that blocks later writes. `echo_mismatch` still labels the case. Revisit
  only with transcripts that show the provider storing NBSP.
- **Electron AX activation (Orca F1).** The gap is real.
  `enable_manual_accessibility` writes both attributes on every discover,
  select and attach. Orca says each request restarts Chromium's 2 s enable
  wait, and D5's re-looks of 100 and 250 ms may be too short for a cold tree.
  But `locked_use.rs` enables manual accessibility on loginwindow on purpose,
  and Orca warns that the broad switch can corrupt native trees. Changing which
  attribute is written, or rate-limiting it per process launch, needs Locked
  Use acceptance (harness AX-10) and the measurement in ADR 0343 Verification
  item 1 first: relaunch Claude and Codex, run AX-03 and AX-02 at once, and
  record the time to the first complete capture and whether the first press
  took effect. Not changed here.
- **Typing by keys (Orca's Unicode key events with insertion readback).** Not
  adopted. Orca has no tests for its readback. Its key events always run
  inside a key-window scope built from private SkyLight records, so nothing
  shows that pid-posted key events reach a background Chromium window without
  them. The first measurement would be whether such events arrive at all
  without the key-window scope, and whether `CGEventPostToPid` advances the
  `HID_SYSTEM_STATE` counters that local-input detection reads.
- **A window-stamped, pid-posted click (Orca F5).** An experiment only. It
  needs private SkyLight symbols, a notarization decision and a comparison
  against ADR 0017's Space activation. Not started.

### D9. The deprecated single-key route stays, with a check

`AXUIElementPostKeyboardEvent` has been marked deprecated since macOS 10.9.
Muster uses it for Tab, Space, arrows, Return and Backspace, including ADR
0017's Space activation of Claude's question Submit and ADR 0098's Backspace in
Codex question fields. Orca never uses it. It posts `CGEvent`s to the pid
inside its key-window scope instead.

Replacing it now is not safe:

- The replacement needs the same proof as the typing route in D8: delivery to
  a background window, and no movement of the HID counters that local-input
  detection reads.
- The deprecated call still works on the macOS 27 builds the fleet runs.

The decision is to keep it and add a check. On every new macOS beta, before
promoting a build, run harness AX-06 (Claude question Submit) and the ADR 0098
deletion case and record whether each key still arrives. If one fails, the
fallback is a `CGEventPostToPid` key route behind the same Shared Rust key
policy. That route is admitted only after the HID counter measurement above.

### D10. Out of scope

- Orca's Linux AT-SPI backend (`native/computer-use-linux/runtime.py`). Muster
  drives no Linux desktop apps: `muster-platform` has only macOS and Windows
  adapters, and Linux devices are controlled only (ADR 0404).
- Orca's `computer.*` RPC methods, clipboard paste, arbitrary hotkeys,
  LLM-oriented stable element indexes and tree diffs, and foreground-restore
  flows. None of them is added to the Orca.app RPC allowlist, because they
  would drive arbitrary apps outside `control_guard` and Locked Use.
- Vision capture of the bound window instead of the largest one (Orca F13).
  It needs a CGWindowID for the AX window, and the only ways to get one are
  `_AXUIElementGetWindow`, a private API, or `AXWindowNumber`, which is not
  reliable. Deferred to an ADR that decides on private symbols together with
  D4's remote-token lookup.
- Scroll-outcome classification for Chat-mode history paging (Orca F15). Its
  current stop rules (three stable rounds, the history-exhausted marker, a
  120-page cap) end correctly, only later. Deferred, as low priority.

## Alternatives

- **Port Orca's helper whole.** Rejected. It serializes every request behind
  one lock, so a hung app held it for every agent until the 60 s RPC timeout.
  It also lacks Muster's capture replay, failure classes, receipts and Locked
  Use.
- **Raise every AX timeout to 3 s, as Orca does.** Rejected. Walk reads would
  block the per-process gate twelve times longer on a hung app. Only
  delivering calls get the longer timeout.
- **Report a suspected no-op Stop as a failure.** Rejected. The press may yet
  take effect, and "failed" invites a retry that could stop the next turn. An
  unknown outcome asks the person to look first.
- **Pre-check the lock before every operation.** Rejected. It would break
  Locked Use. The lock only explains an untrusted reading.
- **Carry the recovery key by changing `Error`'s variants.** Rejected. About a
  hundred matches on `Error::UnknownOutcome` alone would change, and a missed
  arm could turn an unknown outcome into "not sent". The key travels on the
  operation's delivery state instead (D5).

## Consequences

- A Stop or approval press that errored after it may have reached the app is
  now `Unknown` in the ledger and on the phone, never "not sent".
- Stop and approval presses take up to 2 s longer to answer when the view does
  not change. A press that worked but showed its effect after 2 s reads as an
  unknown outcome.
- A press on a busy app can hold the AX gate for up to 1.5 s instead of
  0.25 s.
- A daemon without Accessibility waits up to 1.5 s before each refused select
  or attach.
- A stale grant (-25211) stops being retried and says how to fix it.
- An app whose windows are all on another Space is named as such. One that
  keeps an ordered-out window after closing its last one is named the same
  way (D4).
- Every `ax_failure` line gains `recovery=`. Since slice 3, a rejected or
  unknown send, answer or Stop also tells the person what to do next, in the
  client's language. The host's own message stays in the host's language
  until ADR 0412 slice 3 keys it too.
- Manual prerequisites: none for slice 1 beyond the device checks below.

## Verification

Source and tests (slice 1), run on m4mini:

- `muster-agent` unit tests:
  - `ax_engine::failure`: the 90% boundary, unanswered and refused delivering
    calls, -25211, a recovery key for every kind, and the log line.
  - `ax_engine::settle`: Stop gone, the budget, incomplete reads, unjudged
    views, and card resolution.
  - `ax_engine::trust`: refusal order, locked but trusted, and the settle
    schedule.
  - `ax_engine::frame`: stale grant and other-Space states.
  - `native_scan`: merging focused and main windows, and -25211 not repeated.
- `musterd` regression: an interrupt whose press failed after a delivery
  attempt settles as `Unknown`, never `Rejected`.
- Native macOS `cargo fmt --check`, `cargo clippy` for `muster-agent`,
  `muster-platform` and `musterd` with tests, and the full library tests of
  those three crates.
- Linux container `cargo clippy --workspace --tests` and `cargo test` for the
  changed crates.
- `scripts/check-adr.sh origin/main` and `scripts/check-public-content.py`.
- GitHub Actions is disabled on the repository, so the pull request reports no
  checks. The steps above stand in for it.

Installed-device acceptance, pending. It needs an installed build of this
branch on a host with dedicated test conversations:

- AX-05 (Stop during a long streaming reply) on Claude and Codex. Expected: the
  trace shows `settle=stop_gone` with `settle_ms`, and the op settles as
  `Applied`. A Stop under load reports `Unknown`, never `Rejected`.
- AX-07 (approval). Expected: `settle=card_gone` or `card_changed`, with the
  card resolved once.
- AX-02 with another app in front. Record `took_foreground` and `press_ms`.
- Claude in full screen on another Space, and Codex with its only window on
  another Space. AX-01 and AX-02 should choose the window through
  AXFocusedWindow, or name `on_other_space`.
- Revoke and re-grant Accessibility; replace the binary without re-granting;
  lock the screen during discovery. Each should log its own `ax_failure`
  kind: `permission_missing`, `permission_missing` with code -25211, and
  `screen_locked`.
- AX-10 (Locked Use), to confirm that a trusted daemon behind the lock is
  still admitted.

Slice 2 (Windows), source and tests, run on m4mini:

- `muster-agent` unit tests: `native_send::may_focus` (no foreground taken
  without a lease where focus activates the window) and
  `desktop_chat::toggle_disclosure`.
- `cargo check` and `cargo clippy --tests` for `muster-platform` and
  `muster-agent` with `--target x86_64-pc-windows-gnu`. The host has no
  MinGW, so C dependencies were built with a stub compiler that writes
  empty objects: the Rust code is type-checked and linted, nothing is
  linked or run.
- Native macOS `cargo fmt --check`, `cargo clippy` with tests and the
  `muster-agent` tests, for the shared Chat-mode changes.
- GitHub Actions is disabled; the pull request reports no checks.

Windows device acceptance, pending. It needs an installed Windows build of
this branch:

- AX-09 Chat mode (ChatGPT and Claude) and the Codex desktop rows with the
  target in front, behind another window with no lease (the send stops at
  "send button not ready" and the foreground does not change), and under a
  console lease.
- A hung target (a debugger break on its UI thread): reads stop with
  `stopped by the hang probe` within about 0.5 s, and nothing is pressed.
- Expand and collapse a reasoning disclosure through `press`.
- The target started as administrator: attach fails with "runs as
  administrator".

Slice 3 (recovery-key transport), source and tests, run on the M1 Max
under the shared build lock (narrow checks only; the coordinating session
runs the full builds and tests after its serial merge):

- `muster-agent`: `control_guard` and `ax_engine::failure` tests, including
  a failure noted on a blocking worker, matched only by its own error, and
  replaced by a later one.
- `musterd` `interrupt_settle_tests`: an errored Stop after delivery returns
  `UNKNOWN` with `check_app_before_retry`, a vanished element `REJECTED`
  with `retry`, and another error or an applied result no key.
- `muster-app-core` `recovery_tests`: a known key appends its hint, an
  unknown or empty key changes nothing, and every key the host can send has
  text. `muster-i18n` tests (the catalog builds with the `recovery` domain).
- `cargo clippy -p muster-agent -p muster-app-core -p musterd -p
  muster-platform --tests`: nothing in the changed files. `rustfmt --check`
  on the changed files.
- `scripts/check-i18n.py` (481 Rust entries), `scripts/check-public-content.py`
  and `scripts/check-adr.sh origin/main`.
- The Swift (`protoc-gen-swift` 1.38.1) and HarmonyOS (`protobufjs-cli`
  1.3.3) bindings were regenerated with their scripts; before the schema
  change both scripts reproduced the checked-in files byte for byte.

Not run for slice 3: the full workspace tests, Linux, the Apple and
HarmonyOS builds, and installed-device acceptance (an AX-05 Stop that
reports `UNKNOWN`, and a locked-screen attach, should show the hint in the
phone's language).
