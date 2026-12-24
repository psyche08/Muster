# ADR 0031 — Recover a Codex project dialog on an empty form

- Date: 2026-12-22
- Status: Accepted
- Domain: ax-control, native-sessions
- Fact document: [Native sessions](../NATIVE_SESSIONS.md)
- Related: [0030](0030-native-ax-recovery.md), supersedes the no-dialog rule of [0007](0007-native-desktop-sessions.md) only for the project control below

## Context

The installed web renderer nests Search projects below a group inside its
dialog. Requiring the direct parent to be the dialog stranded an empty
picker. Every later creation stopped before the controller could use it.

## Decision

Bind the unique picker dialog by live membership of the search control
and constrain selection to its list. After normal routing fails, an
admitted creation can ask the AX advisor to re-read the single window's
unselected local Codex home. Only select an already visible unique exact
registered project in an unchanged empty picker. Never type into or
dismiss an inherited picker. Pin the controls across the advisor call.
Verify the selected project, full path, mode and composer again before
writing. Other dialogs, user input and ambiguous evidence still stop.

## Alternatives

Closing arbitrary popovers or sending Escape can disrupt independent
work. Retrying the whole operation can duplicate submissions.

## Consequences

An already filtered picker or an offscreen project can need manual
intervention. Only a picker opened by this operation permits search and
cleanup.

## Verification

Exercise nested membership, unrelated dialogs, ambiguous results and
changed input in tests. Check paired creation separately from build,
signing and installation. No public release is implied.
