# ADR 0502: Orca control is always on, with an Accessibility fallback

- Date: 2026-12-15
- Status: Superseded by [ADR 0011](../0011-orca.md) on 2026-12-18 (was: Accepted; Accessibility fallback built, device acceptance pending)
- Domain: orca
- Related:
  - [0340](0340-orca-app-provider.md): superseded in section 14 (the owner's switch) and decision 10.2 (Orca is never read or driven through Accessibility);
  - [0446](0446-send-to-a-cli-in-an-orca-terminal-through-orca.md);
  - [0482](0482-orca-codex-terminal-receipts.md);
  - [0496](0496-desktop-ipc-health.md).

## Context

ADR 0340 section 14 made Orca's control route depend on an owner's switch:
Orca's bundle ID had to be in this Mac's `LocalPolicy::ax_allowlist`. The
switch was off by default, and the Mac app showed it as "Control Orca
sessions". While it was off, the daemon refused every send, answer,
interrupt, option change and creation on Orca. The daemon advertised
`agent.orca-ide.control.v1` only while the switch was on. Decision 10.2
kept Orca out of Accessibility entirely, so the daemon refused even the
owner's Accessibility diagnostics on Orca.

The owner asked for two things:

- Orca sessions should be controllable with no switch.
- Accessibility should be the automatic fallback when the primary path
  fails, as it is for the Codex and Claude desktop apps: IPC first, then
  Accessibility, with a localized notice.

A read-only inspection of Orca 1.4.310 (an Accessibility dump and the app's
renderer) found that a safe fallback cannot be built yet:

- **No pane identity in Accessibility.** Electron exposes a DOM element's
  `id` and class list to Accessibility, but not its `data-*` attributes.
  Orca identifies terminal panes only through `data-pane-id`,
  `data-terminal-tab-id` and related attributes, and the person can rename
  pane titles.
- **No draft check.** Every pane's input is xterm.js's helper textarea,
  labelled "Terminal input". Its value does not echo a typed draft, so the
  Codex and Claude drivers' check cannot apply: set the draft, read it back,
  then press.
- **The target may not be on screen.** Terminals of worktrees and tabs that
  are not selected are not mounted, and the main window can be closed.
- **No mapping when the RPC is down.** That is exactly when a fallback
  would run, and Muster then has no live mapping from its session to a
  pane.

## Decision

1. **No owner's switch.** Orca's control route is on wherever Orca runs.
   - `LocalPolicy::allows_app` admits Orca's bundle with no allowlist entry.
     Every other app still needs its entry.
   - Every allowlist check uses it: native operations and creation, Locked
     Use, the scheduler's preflight and navigation restoration.
   - An Orca entry stored by an earlier build changes nothing, and removing
     it turns nothing off. The default list stays Claude and Codex.
   - These are gone:
     - the profile's `[runtime].switch` and `App::runtime_control_allowed`;
     - `musterd::control_allowed` and `orca_ide::Switch`;
     - the refusals and their catalog strings;
     - the Mac app's toggle and its two strings.
2. **Compatibility.**
   - Every host with an agent service advertises `agent.orca-ide.control.v1`
     (`muster_proto::ORCA_IDE_CONTROL`), so older clients keep offering
     Orca's operations.
   - Newer clients offer what the profile declares.
   - `ApplicationAccessView.orca_enabled` (field 3) is reserved.
3. **Accessibility is allowed on Orca.**
   - The owner's Accessibility diagnostics (`muster debug ax-dump`,
     `ax-windows`, `ax-sessions`) read Orca like any other app.
   - An Orca send that fails before dispatch may fall back once to an
     Accessibility driver, on the Codex and Claude terms:
     - the same provider queue, desktop lock, Locked Use, delivery guard
       and ledger;
     - one attempt;
     - the localized notice from `explain_native_send`.
   - The driver must identify the exact pane unambiguously and verify the
     draft before it submits. If it cannot, it refuses and reports the
     message as not sent.
4. **The Accessibility fallback for Orca terminals.**
   - **When it runs.** Once, and only when all of these hold:
     - a prompt to a session that runs in an Orca terminal found Orca's
       runtime unreachable before anything was dispatched, because the
       runtime was gone while the same Orca process ran or a read before
       the send returned `NotSent`;
     - the delivery had not started.

     It stays in the same provider queue, ledger entry and delivery guard.
     The response carries the `explain_native_send` notice.
   - **Mapping.**
     - Every successful runtime read records a mark per session: the
       worktree ID, pane key, agent title, the other agent panes in the
       tab, Orca's state, and Orca's process `(pid, start)`.
     - The fallback refuses when:
       - there is no mark, or the mark is older than five minutes;
       - the tab holds other agents;
       - the state is not idle;
       - Orca's process changed;
       - the transcript changed after the read.
   - **Target.** Shared Rust reads one Accessibility capture with class
     names, then checks the worktree, the tab and the terminal in turn.
     Anything not unique, or not consistent with the mark, is refused as
     not sent.
     - *Worktree.* The worktree is its sidebar row, whose DOM ID
       (`worktree-list-option-…`) embeds the worktree ID. It must be the
       only matching row and the only selected one. Otherwise the row is
       pressed once and the capture is matched again.
     - *Tab.* Among several tabs, one is chosen only where Orca states
       which tab is selected and exactly one tab carries the agent's title.
     - *Terminal.* Exactly one mounted terminal (`xterm`) with an input
       must remain, and it must take the focus (`focus` class) before
       anything is typed.

     Orca 1.4.310 states no selected tab, so there a worktree with more
     than one tab, or a tab with more than one pane, is refused.
   - **Typing.**
     - Only a single line, with no control character, is typed.
     - It is inserted into the focused terminal input as an editing command
       (`AXSelectedText`). Return follows as an application-directed key
       event. The clipboard is never used.
   - **Receipt.**
     - Orca 1.4.310 exposes no terminal text:
       - the DOM renderer's rows are `aria-hidden`;
       - the default WebGL renderer draws on a canvas;
       - screen-reader mode is off.

       So the draft cannot be checked before Return.
     - Delivery is confirmed by the provider's transcript. A new user
       message equal to the text is applied. Another new user message, or
       none within twelve seconds, is an unknown outcome and is never typed
       again.
   - **Code.** The decisions live in `muster_agent::orca_ide::ax_fallback`.
     The platform code (capture, press, focus, insert, Return) lives in
     `muster-platform`'s macOS `orca_terminal`.

## Alternatives

- **Adding Orca to the default allowlist.** A list stored before the change
  would keep blocking Orca, and removing the entry would turn the list back
  into a switch.
- **Keeping the switch but turning it on by default.** That is still a
  switch, and the owner asked for none.
- **A fallback that types into the focused terminal.** It can prove neither
  the target nor the draft, so it could type into another agent's terminal.
- **Falling back through Orca's CLI.** It uses the same runtime RPC, so it
  fails exactly when the RPC fails.

## Consequences

- Orca sessions can be controlled on every Mac that runs Orca, with no setup.
  A device still needs the `agents:orca-ide` scope and the usual grants.
- Muster now uses the credential Orca keeps for its own clients without a
  per-Mac opt-in. Removing that opt-in is the owner's decision.
- A new client talking to an older daemon whose switch is off shows Orca's
  operations, and that daemon refuses them with its existing message.
- An Orca send whose runtime cannot be reached is typed into its terminal
  only in the narrow case decision 4 proves. Anything else still reports
  "not sent".
- A draft already in the agent's prompt cannot be seen. If one is there,
  Return submits it with the message, and the receipt reports a different
  message rather than preventing it.

## Verification

- Source tests:
  - `muster-core`: `orca_is_allowed_without_an_entry_and_others_need_theirs`;
  - `muster-agent`:
    - `route::orca_offers_its_declared_control_everywhere`;
    - `orca_ide::live::the_runtime_is_read_and_driven_without_an_owners_switch`;
    - the `orca_ide::ax_fallback` tests: matching, ambiguity refusals,
      pressing a worktree then matching again, the focus check, a failed
      insertion never submitted, and the transcript receipt;
    - `live::terminal::mark_tests`;
  - `musterd`: per-operation admission and the scheduler preflight;
  - `muster-app-core`: `an_orca_session_offers_control_on_every_mac`.
- The fallback's captures are synthetic, derived from Orca 1.4.310's
  renderer. No live window was recorded, because Orca's window was closed.
- Not yet verified on a device:
  - Orca's real Accessibility tree (row IDs, tab classes, `xterm` and
    `focus`);
  - whether `AXSelectedText` reaches xterm and Return reaches the focused
    terminal;
  - the transcript receipt for Codex and Claude Code;
  - an older client against a new daemon.
