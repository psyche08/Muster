# ADR 0032 — Claude model update notice during creation

- Date: 2026-12-23
- Status: Accepted
- Domain: ax-control, native-sessions
- Fact document: [Native sessions](../NATIVE_SESSIONS.md)
- Related: [0030](0030-native-ax-recovery.md), [0031](0031-codex-project-dialog.md), extends [0007](0007-native-desktop-sessions.md)

## Context

A Claude Code model upgrade notice remained in the sole window. Creation
refused the dialog before navigation and the advisor could only check for
a receipt. The chat profile already identifies Dismiss as a close control.

## Decision

On a failed route, request a fresh read under the original AX grant. Only
the same informational model upgrade notice with the exact heading and
Undo / Dismiss pair in an idle, draft-free Code window qualifies. Bind
the window, dialog, heading and Dismiss button across reads. Only press
Dismiss. Resolve the button by its exact label in either traversal
order. The diagnostic tree visits the nested Undo first and the live
breadth-first traversal visits the shallower Dismiss first. Require the notice to disappear and resolve the normal in-app
route again. Preserve all directory, draft, input and delivery checks.

## Alternatives

A generic dialog closer could answer a question or hide an approval.
Ignoring the dialog could target a covered form.

## Consequences

The shortcut to undo an automatic change disappears with the notice.
Muster makes no model choice. Unknown or translated notices still block.

## Verification

Test exact and near-miss announcements and dialog actions. Verify the
gateway turn, dismissal, independent session identities, provider replies
and cross-session isolation separately on paired devices. A validation
build does not imply release.

## Amendments

- 2026-12-24: a stack of notices is dismissed in one creation. Claude showed
  57 notices at once, 56 model upgrades and one "Archived 72 sessions", and
  every creation for more than an hour was refused as an ambiguous native
  control. The rule above accepted one notice only. Inside a stack a notice
  also has a different layout: only the front one wraps Undo in a group. Now
  every open dialog must be a recognized notice of a finished change, or none
  is pressed. Each notice is read again right before its own Dismiss, and the
  window must be free of dialogs afterwards, within 20 seconds. "Archived N
  sessions" counts as finished too: only the Undo shortcut is lost, and the
  sessions stay in the app's archive. A read-only check of the running app
  recognized all 57 in 105 ms. On a Mac the first creation then cleared all
  57, but reported a failure, because one press was refused; the caller's next
  attempt a minute later created the session. A refused press is therefore
  passed over and the stack read again. That last change was not run against
  a real stack.
