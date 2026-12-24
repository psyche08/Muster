# ADR 0528: One key sender for desktop apps, with a measured process route

- Date: 2026-12-17
- Status: Superseded by [ADR 0006](../0006-accessibility-control.md) on 2026-12-18 (was: Accepted; source and tests verified, measured on one Mac (macOS
  27.3) against test apps, installed-device acceptance pending. Amends
  [ADR 0414](0414-align-accessibility-failures-with-orca-computer-use.md)
  D8 (the key measurement) and D9 (the fallback key route), and step 4 of
  the "Effort keys" list in
  [ADR 0181](0181-native-create-model-and-effort.md).)
- Domain: ax-control
- Related:
  - [0017](0017-claude-question-submit-activation.md): the Space key, and
    no second route after an error;
  - [0098](0098-focused-question-field-deletion.md): the Backspace key;
  - [0111](0111-native-organization-ax-and-file-confirmation.md): the
    Right key for an organization submenu;
  - [0115](0115-target-scoped-local-input.md): no key while a modifier is
    held, and the input counters local-input detection reads;
  - [0448](0448-reconnect-a-display-when-none-is-left-active.md): "someone
    at the Mac" is Muster's HID idle reading;
  - [0510](0510-locked-use-cover-is-black-before-the-screen-wakes.md) and
    [0511](0511-standing-unlock-under-the-locked-use-cover.md): Locked Use
    declares user activity itself and holds the display awake.

## Context

The owner asked Muster to follow Orca's computer use and send input in the
background as far as possible.

Muster writes text and presses controls through Accessibility. It also
sends single keys where a desktop app offers nothing else:

| Key | App | Use |
| --- | --- | --- |
| Tab | Claude, Codex | accept a completion |
| Space | Claude | a question's Submit, Next or Back (ADR 0017) |
| Backspace | Codex | clear a question field's draft (ADR 0098) |
| Right, Left, Return | Claude, Codex | effort and Power levels (ADR 0181) |
| Right | Claude, Codex | open an organization submenu (ADR 0111) |
| Return | Orca | submit typed text when Orca's runtime failed before dispatch |

Each was posted to the application element with
`AXUIElementPostKeyboardEvent`, after the caller proved the exact focused
element and window. The call does not activate the app. It has been
deprecated since macOS 10.9. Each call site had its own copy of the key
code and the error text. Four of them refused a key while a modifier was
held (ADR 0115). The organization submenu's Right and Orca's Return had no
such check.

Orca posts `CGEvent`s to the app's pid instead. Its key events run inside
a key-window scope built from private SkyLight event records. ADR 0414 left
two questions open:

- D8: would pid-posted keys reach a background Chromium window without that
  scope?
- D9: would a `CGEventPostToPid` route move the HID counters that
  local-input detection reads? That route was admitted only after this
  measurement.

Every app Muster sends keys to is built on Chromium. Claude, Orca and
Codex ship Electron (Codex's framework is a renamed Chromium). The native
ChatGPT app never matches Muster's signing requirement, and Desktop Chat
sends no keys.

### What was measured

All measurements ran on one Mac with macOS 27.3. The targets were an
AppKit test app with a focused text view and a Chrome with its own profile
serving a textarea page, both started for the purpose. Each target logged
the keys it received. No key went to an app a person was using.

**1. Does the key arrive?** A probe posted keys to a background window, 3
repetitions per case.

| Target window | Accessibility call | `CGEventPostToPid` (private, HID or NULL source) | Private SkyLight window records, then a pid-posted key |
| --- | --- | --- | --- |
| AppKit, behind the frontmost app | 0/3 | 3/3 each | make-key records: 3/3 |
| AppKit, app hidden | 0/3 | 3/3 | focus and make-key records: 2/2 |
| Chrome, never activated | 0/3 | 0/3 each | Orca's focus record alone: 0 of 9; focus and make-key records, given the window number: 3/3 |
| Chrome, after a record once made it the key window | 3/3 | 3/3 each | not needed |
| Chrome, never activated, app hidden | 0/1 | 0/3 | focus and make-key records: 0/3 |

None of these steps moved the HID system state's event counters Muster
reads, or the combined-session counters the probe also read. None reset
Muster's idle reading or changed the frontmost app.

Setting `AXFocused` first, or a window-stamped pid-posted click, did not
help a never-activated Chrome window.

**2. Muster's sender.** A first version of this change had three routes:
process, Accessibility, and Orca's key-window scope. An ignored device test
sent Space, Tab, Backspace, Return, Left and Right through
`app_keys::send` to the test Chrome.

| Chrome window | process | accessibility | key-window |
| --- | --- | --- | --- |
| Never activated | none arrived | none arrived | none arrived: with no `AXFocusedWindow` or `AXMainWindow`, it had no window to name |
| Once activated, later hidden and shown again behind the frontmost app | 6/6 | 6/6 | 6/6, but the window lost and regained focus for every key, about 0.43 s each |

The frontmost app never changed and the input counters never moved.

**3. Does macOS count the key as user activity?** For this run nobody
touched the Mac. Each case read IOHIDSystem's `HIDIdleTime` and the power
assertions before and after one key.

| Case | `HIDIdleTime` | Key arrived |
| --- | --- | --- |
| No post (control) | not reset | n/a |
| `CGEventPostToPid`, private source with local events permitted (this change's process route) | reset to about 0 s | yes |
| The same with a NULL, HID or combined-session source, `CGEventPostToPSN`, a user-data stamp, or a hidden target | reset | yes |
| The same to a process with no window | reset | n/a |
| A `kCGEventFlagsChanged` or `kCGEventNull` event alone | reset | n/a |
| `AXUIElementPostKeyboardEvent`, window visible or app hidden | not reset | yes |
| SkyLight focus or make-key records alone | not reset | n/a |

Every reset came with a new `UserIsActive` assertion held by
WindowServer. It was named
`com.apple.iohideventsystem.queue.tickle.nxevent` and gave the poster's
pid.

The poster's stack shows how this happens:

1. `CGEventPostToPid` reaches SkyLight's `CGSTickleActivityMonitor`.
2. That calls `IOHIDPostEvent` with a null event.
3. IOHIDSystem treats the null event as user activity, the same path real
   input takes.

Calls closer together than about 5 s were throttled. A poster that
replaced `IOHIDPostEvent` with a no-op did not reset the timer.

Muster's own idle reading (`CGEventSourceSecondsSinceLastEventType` on the
HID system state) and counters stayed unchanged in every case. Nothing in
Muster reads `HIDIdleTime`.

## Decision

### D1. One sender for every application-directed key

`muster-platform`'s `app_keys::send(app, key)` sends every key in the
Context table. It does three things, in this order:

1. It refuses while a modifier is held (ADR 0115).
2. It decides one route.
3. It posts one key down/up pair by that route.

It never tries a second route after an error (ADR 0017). The eight
per-key Accessibility methods become one `ax_key_pair`.

Failures say whether a key may have arrived:

- A held modifier, or a key event that could not be created, means nothing
  was sent. These map to `Conflict`, with "no key was sent".
- An error from the Accessibility call maps to `Unavailable`, with "the key
  may have arrived". Callers keep their no-retry wording.

Orca's typing fallback words its own outcomes:

- It checks for a held modifier before it inserts any text, and refuses as
  not sent, like its other refusals before typing. Before, it typed the
  text and posted Return with no modifier check.
- A Return that is not posted after the text went in is a `Conflict` that
  says Muster typed the message but did not press Return, so it waits in
  the terminal. That covers a modifier pressed after the check, and the
  console authorization ending in between. Before, it was reported as a
  pressed Return whose transcript had not caught up.
- A failed insertion, or a Return that may have been posted, is an unknown
  outcome that says which. Before, these too were reported as a pressed
  Return whose transcript had not caught up, though the transcript was
  never read.

### D2. The route is a Shared Rust policy, and the default stays Accessibility

`muster_agent::native_key` holds three enums and the route function:

- `Key`: Tab, Space, Left, Right, Return, Backspace.
- `Route`: `Accessibility` or `Process`.
- `Setting`: `auto` (the default), `accessibility` or `process`.

`route(setting, post_access)` returns:

- `Process` only for the `process` setting, and only when the OS lets
  Muster post events (`CGPreflightPostEventAccess`).
- `Accessibility` for every other case, so `auto` means the Accessibility
  call in this build.

The process route posts with a private event source, local events
permitted during its suppression interval, and no flags. Key up follows
15 ms after key down. Each key is logged with its route, the setting and
the pid.

The Accessibility call stays the default for three measured reasons:

- For a Chromium window, the process route reaches nothing the
  Accessibility call misses (table 2).
- It declares user activity to macOS on every action (table 3).
- That restarts the screen saver, display-sleep and auto-lock timers of a
  Mac its owner left. A Mac controlled from a phone would stay unlocked
  longer than its owner set.

The Accessibility call declares nothing.

### D3. The owner's switch

```sh
muster debug key-route [auto|accessibility|process|status]
```

The command is local only. It keeps the choice in the daemon's store as
`agent.key_route` and prints the setting, what it means, and whether Post
Event access is granted.

The daemon hands the stored choice to the policy as soon as it is built,
before it attaches desktop apps or accepts any request. An unknown or
unreadable value reads as `auto`, with a warning.

### D4. ADR 0414's open questions are answered

- **D8:** Pid-posted keys arrive without Orca's key-window scope wherever
  the Accessibility call does. They move none of the counters local-input
  detection reads. They do count as user activity to macOS.
- **D9:** The fallback route now exists behind the Shared Rust policy. The
  macOS beta check stays the same. If harness AX-06 or the ADR 0098
  deletion case stops delivering on a beta, the owner can run
  `muster debug key-route process` at once. A later build can make `auto`
  choose `Process` and record the user-activity cost in its own ADR.

Step 4 of ADR 0181's "Effort keys" list posts its key through this sender.
Its key is the Accessibility call unless the owner chose `process`.

## Alternatives

- **`auto` chooses the process route, as in Orca.** This was the first
  version of this change. It was rejected after table 3: it gains no
  delivery for any app Muster keys, and every keyed action would postpone
  the owner's screen saver and auto-lock.
- **Orca's key-window scope.** It was implemented and measured, then
  removed:
  - It needs a window number. A never-activated window has none that the
    callers' focus proofs accept, and those proofs refuse the key first
    anyway.
  - Where the plain routes deliver, it adds nothing.
  - It makes the window lose and regain focus for each key, which Electron
    apps see.
  - It depends on private SkyLight symbols.
- **Typing text by key events (Orca's Unicode route).** Not needed. Muster
  writes text through `AXValue` and `AXSelectedText`.
- **Suppressing the activity declaration.** The probe's no-op
  `IOHIDPostEvent` replacement worked. It was rejected because it means
  patching a system function inside a signed, hardened app.

## Consequences

- With the default setting, every key takes the same Accessibility call as
  before.
- Changes with the default:
  - a held modifier now refuses the organization submenu's Right, and stops
    Orca's fallback before it types; both were posted before;
  - "nothing was sent" key errors are `Conflict`;
  - Orca's fallback no longer reports a Return it did not press: a Return
    not posted after typing says the message waits in the terminal, and an
    error while typing or on Return says which step failed.
- With `process`, each action that sends keys counts as user activity, at
  most once every 5 s or so:
  - the screen saver, display sleep and auto-lock start over;
  - Muster's own presence reading does not change, so the standing unlock,
    recovery's presence check and Locked Use's local-input end behave as
    before;
  - under Locked Use the display is already held awake (ADR 0511).
- Keys are never sent to a locked console. Every key-bearing request is a
  Locked Use operation, and the handler queues or refuses it while the Mac
  is locked.
- A never-activated window gets no key by either route, and the callers
  refuse before posting. A background cold launch that leaves the new
  window inactive is a separate follow-up.
- Windows is unchanged. Its status line says Post Event access is not
  reported.

## Verification

- Unit tests:
  - `cargo test -p muster-agent --lib native_key`: the route table, setting
    parsing and status text.
  - `cargo test -p muster-agent --lib orca_ide::ax_fallback`: includes "a
    held modifier types nothing and says nothing was sent", "a Return
    refused after typing says the text waits unsubmitted" and "a Return
    that may have been pressed is an unknown outcome that says so".
  - `cargo test -p muster-platform --lib app_keys`: key codes, failure text
    and the `Conflict` mapping.
  - `cargo test -p musterd --lib key_route`: the switch is kept, reported,
    and outlives the daemon; bad values read as `auto`.
- The ignored device test `muster-platform/tests/app_keys.rs` takes a pid
  and a command line that the operator started. Before every key it checks
  that the pid still runs that command and is not frontmost. It then checks:
  - the route matches the setting;
  - no counter moved and Muster's idle reading kept running;
  - for the Accessibility route, macOS's `HIDIdleTime` was not reset. For
    the process route, it prints `HIDIdleTime`.
- Results from the final code, once per case. Each run sent Space, Tab,
  Backspace, Return, Left and Right to the test Chrome, with Post Event
  access granted:

  | Chrome window | Setting | Test | Route | `HIDIdleTime` before → after | Keys the page received |
  | --- | --- | --- | --- | --- | --- |
  | Never activated | `auto` | pass | Accessibility | 398.1 s → 399.1 s | none |
  | Never activated | `process` | pass | Process | 408.0 s → 1.1 s | none |
  | Once activated, behind the frontmost app | `auto` | pass | Accessibility | 34.8 s → 35.8 s | 6/6 |
  | Once activated, behind the frontmost app | `process` | pass | Process | 44.6 s → 1.0 s | 6/6 |

  The frontmost app never changed. The counters and idle reading Muster
  uses did not move. For a never-activated window both routes report the
  key as posted although nothing arrives. That is why callers prove the
  focused window first.
- The measurements above were made with a probe kept outside the
  repository.
- Not verified:
  - an installed build;
  - keys to the Claude, Codex or Orca apps themselves (the targets were
    test apps);
  - what a reset does while the display is off or the session is locked;
  - `process` without Post Event access, and an app with no pid, on a
    device (the unit tests cover the route choice);
  - Windows.
