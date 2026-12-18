# ADR 0442. Read Claude Desktop's own suggestion before forking

- Date: 2026-12-09
- Status: Superseded by [ADR 0007](../0007-native-desktop-sessions.md) on 2026-12-18 (was: Accepted)
- Domain: native-sessions
- Supersedes in part: [0413](0413-composer-suggestions-from-every-source.md)
  (the Claude Desktop row of its source table, and its alternative "Read the
  desktop app's own ghost text")
- Related: [0083](0083-idle-claude-compaction.md) (idle compaction, the other
  daemon-initiated native operation), [APP_PROFILES.md](../../APP_PROFILES.md)
  ("Composer suggestions", "Native Claude completion")

## Context

ADR 0413 gets a Claude Desktop suggestion from a temporary
`claude --print --resume <id> --fork-session` process. That costs one model
call on the user's account per completed turn, re-reads the session's context
(expensive on long sessions), and its wording can differ from the gray text
Claude Desktop itself shows.

Claude Desktop keeps its own suggestion only in its page: not on disk and not
in the Accessibility tree. The one way to read it is the existing **Read
suggestion** probe (`AgentComplete`, the controller's `complete()`): focus the
verified empty composer, post one application-directed Tab, read the value,
and confirm the empty draft is restored. Until now it ran only when a person
pressed **Read suggestion**.

The owner asked for a source that does not fork.

## Decision

musterd wraps the ADR 0413 predictor in `DesktopFirst`
(`crates/musterd/src/composer_suggestion.rs`). For a Claude session it first
asks the daemon's reader for Claude Desktop's own text; any other provider,
and any skipped or empty read, goes to the ADR 0413 fork as before. Codex
Desktop keeps the fork: it is cheaper, and Codex's Tab path has no device
evidence.

The reader runs only on macOS and only when every condition holds, checked
before it waits and again before each probe:

- The session is a desktop app session (`Domain::App`) with an attached
  Accessibility controller, and its turn is `idle`.
- Accessibility is granted and the Mac is not locked. A suggestion never
  starts a Locked Use lease and never unlocks the Mac.
- Nobody has used this Mac's keyboard or pointer for 30 seconds (`AWAY`).
  The read accepts and then clears the app's ghost text, so it runs only when
  nobody is looking at it.
- The desktop task turn is free at once (`DesktopTasks::try_enter`, new) and
  no Locked Use transaction holds the console. A suggestion never waits behind,
  or jumps ahead of, a person's operation.
- After taking the session's provider queue, `native_surface_ready` confirms
  that this exact session is already on screen. The reader never navigates.

It waits 3 seconds (`SETTLE`) for the app to write its suggestion, probes, and
if the app had none yet, probes once more 5 seconds later (`RETRY`). The probe
is the unchanged `complete()`: it refuses a non-empty or unreadable draft, a
usable send control, local input to the app, or a held modifier key; it never
sends Return. While it runs, `control_guard` stops it if the Mac locks or
Accessibility is revoked.

Invariants from ADR 0413 hold: one suggestion per turn, dropped by a newer
turn; the state reads `pending` while the reader and any fork run, and
`ready` either way. Logs name the session and turn and say "read from the
desktop app" at info level, or the skip word at debug level, never the text.

## Alternatives

- **Tab for Codex Desktop too.** The controller supports it, but no device
  check has shown Codex accepting its suggestion with Tab. Revisit with that
  evidence.
- **Probe while the person uses the Mac.** The probe would flash the
  suggestion into the composer they are looking at and consume the ghost text
  they were about to accept. The fork costs money but nothing on screen.
- **Navigate to the session first**, as a send does. That changes what the
  person sees in Claude Desktop for a background nicety; refused.
- **Use the unattended Locked Use lease on a locked Mac**, as idle compaction
  does. Unlocking under cover for a suggestion is out of proportion; the fork
  answers instead.
- **Passive Accessibility read, transcript, network or Electron debugging
  port.** Unchanged from ADR 0413: the text is not reachable that way, or the
  method is too intrusive.

## Consequences

- When the Mac is unattended and the session is on screen in Claude Desktop,
  the suggestion is the app's own wording and costs no model call.
- After a read, Claude Desktop may not show its ghost text again for that
  turn, because the read accepted and cleared it. A person who comes back to
  the Mac sees an empty composer instead.
- Claude Desktop focus can move to its composer within its own window; the
  app is not brought to the front.
- The fork is delayed by about 3 to 8 seconds when the read finds nothing,
  and by up to the provider queue's wait when another daemon holds the app.
- If Claude Desktop's Tab never accepts a suggestion (nonempty extraction has
  no device evidence yet, see Verification), every read ends empty and the
  fork answers as before; nothing is worse than ADR 0413 except the delay and
  one Tab per attempt.

## Verification

Source and unit tests (macOS, this session's checkout):

- `cargo clippy -p musterd --tests`: compiles; no warnings in the changed
  files. The first version did not compile on macOS: entering the desktop
  task turn with the generic `Turn::run` made the probe's future fail the
  `Send` check of the `async_trait` reader. The reader now holds the turn as
  a guard; nothing in the probe takes the turn again.
- `cargo test -p musterd --lib -- composer_suggestion desktop_tasks`: 8 passed.
  `musterd::composer_suggestion`: Claude uses the desktop text without forking
  and normalizes it to one line; a skipped, empty or blank read falls back to
  the fork; Codex and an unattached reader go straight to the fork; the gate
  refuses a non-desktop session, missing Accessibility, a locked Mac, no
  controller, a busy turn and recent local input. `musterd::desktop_tasks`:
  `try_enter` never waits and never jumps a queued task.
- The coordinating session's integration run of the first version: Linux
  `cargo clippy -p musterd -p muster-agent --tests` compiled with one dead-code
  warning (`try_enter` on Linux, now gated to macOS and tests), Linux
  `cargo test -p musterd -p muster-agent` passed apart from three tests that
  need `git` in the container, and macOS `cargo test -p muster-agent
  prediction` passed.

Not verified: the integration rerun of this version, an installed daemon on a
Mac with a real Claude Desktop session, and in particular whether Claude
Desktop's Tab accepts a nonempty suggestion (earlier device checks saw only
empty suggestions, recorded in
[DESKTOP-RELEASES-2026-09-29-TO-10-26.md](../../validation/DESKTOP-RELEASES-2026-09-29-TO-10-26.md)).
