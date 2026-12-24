# ADR 0530: Align the Windows workspace with the Mac desktop

- Date: 2026-12-17
- Status: Superseded by [ADR 0019](../0019-windows-app.md) on 2026-12-18 (was: Accepted, Windows form tests verified, installed acceptance pending)
- Domain: windows-app
- Related: [ADR 0275](0275-windows-workspace-layout.md), [ADR 0389](0389-mobile-devices-sessions-voice-and-keyboard.md), [ADR 0263](0263-windows-back-and-settings-shortcuts.md), [ADR 0086](0086-dsh-session-chrome-and-trace.md)

## Context

Windows already splits the directory from the reader. Its toolbar presents
every destination like a command, omits the conditional Multica entry and
keeps the switcher on secondary pages. Device selection takes a menu even
for one host. Session navigation competes with composer actions.

The running Mac 1.9.2 accessibility tree at 1841 × 1050 points showed a
460-point directory, four equal workspace segments and search at the right
of the toolbar. The device strip sits directly above New session. A parent
row has its own disclosure button beside its title and metadata.

## Decision

Follow the Mac root and split-page rules for the workspace switcher. Show
Multica only when Rust projects it as visible. On split conversations hide
the redundant Back button, superseding that visibility rule alone in ADR 0263.
Keep Alt+Left bound to the core's path-checked Back action.

Move Agents search to the right of the toolbar and group Settings and
Refresh in Tools. Support inline disclosure, the context menu and arrow
keys on parent rows. Share a device strip between Agents and Terminals.
Use the existing picker when choices exceed the available space.
Render catalog hierarchy, session
context, underlined tabs and file actions using existing projections. Keep
Windows utilities, native keyboard controls and high contrast. Rust owns
navigation, device choices, session identity and action availability.

## Alternatives

Changing colors alone leaves navigation and action placement inconsistent.
A new shell would duplicate native accessibility and input handling.

## Consequences

The same directory stays beside files and Git. Compact windows may need a
menu to select a device. Windows retains its native window frame.

## Verification

Exercise synthetic WinForms projections at wide and narrow widths, inspect
captures and check switcher visibility, device intents, session selection,
tabs and file actions. Run Windows catalog and worktree tests and repository
checks. Record installed-device acceptance separately from local form runs.

WindowsAgentCatalog exercised the desktop reference size and widths of 1160
and 760 logical pixels at 192 DPI. WindowsWorktree passed its tab, reader
and preview checks. Only the Mac Agents root was measured on a running Mac.
Screen capture was unavailable, so colors and effects were not compared
pixel by pixel. No signing, publication, installation or paired-device test.
