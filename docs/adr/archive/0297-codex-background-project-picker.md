# ADR 0297: Select a Codex project from the background new-chat form

- Date: 2026-11-23
- Status: Superseded by [ADR 0007](../0007-native-desktop-sessions.md) on 2026-12-18 (was: Proposed)
- Domain: native-sessions
- Related: Amends rule 2 of [ADR 0220](0220-background-only-native-creation.md). See also [ADR 0203](0203-restore-native-navigation.md).

## Context

The Codex sidebar can group conversations under Pinned and Recents without exposing a project-specific new-chat button. On an unlocked Mac this caused requests from an old session to stop at background admission. The operator observed that the sidebar New chat button and the new form's searchable project list responded to background Accessibility actions.

## Decision

Prefer a verified empty form, then a project-specific sidebar action. When another application owns the foreground, allow a unique New chat button in a safe window as a third route. Resolve a unique project label for the requested single root from the provider's local project registry. On the new home form, open its project selector and search for the exact label. Press only a unique matching project in the picker's list. Reuse the selected project ID, root, local mode and composer proofs before submission.

A covered Codex creation observes the actual foreground owner before any activation. When another process owns the foreground it uses the same background routes under its existing Locked Use authority. Pin that foreground owner and keep the lease's system-wide physical-input guard. A takeover, ambiguous owner, or missing safe route refuses the held operation before activation. The existing covered route remains available for a foreground provider or a cold launch.

Keep the foreground and physical input guards throughout navigation and cleanup. If selection fails, clear the search this operation wrote and close its own picker while it still owns the window. A user takeover ends writes, including cleanup. An unlisted root retains the existing Invalid response.

The web project list can expose its own AXGroup with the AXApplicationDialog subrole. Before pressing the selector, require a dialog-free home window. After the press, pin the direct dialog parent of the unique Search projects field on that page. During selection and recovery, allow only that exact dialog. A pre-existing dialog, a replacement, any additional dialog, or a sheet still blocks the operation. Verify this boundary with a regression test and a device request that switches away from the default project.

If the window already exposes the empty home form and project selector, use that selector directly. Reopening New chat can replace the selector during its first press. Electron can expose a project entry as an AXStaticText with an identical AXStaticText child. Count the enclosing entry once and continue to reject separate exact matches. Exercise both shapes in the selection tests and confirm the resulting directory on the device.

## Alternatives

A directory basename can refer to a different project. Opening a folder sheet or using a URL would change the established background navigation contract.

## Consequences

A flat sidebar can start a task from an existing conversation with an empty composer. An ambiguous project, unreadable form or open dialog prevents navigation. Changing the visible conversation follows the existing restoration policy.

## Verification

Exercise covered admission, foreground changes, system-wide input scope, route priority, exact root and label selection, ambiguous and missing choices, picker cleanup and takeover. For device acceptance, check all provider composers before sending a single request from an old chat, observe foreground ownership throughout, and verify the resulting session directory independently.

On macOS the agent and platform library suites passed (446 and 59 tests respectively, seven opt-in cases ignored), and the development daemon built. A read-only check on the local Mac found both New chat buttons, the primary button sharing a group with the Codex mode switch, and no project-specific action. The Codex and Claude composers contained only a placeholder or whitespace. A chat preview exposed as an application dialog prevented the initial acceptance run, and the Mac subsequently locked. The new branch has no physical creation receipt yet.

The covered-route regression exercises another foreground process, takeover, unknown focus, a foreground provider and cold launch. It checks that covered background work retains global input scope and refuses a held request when a safe route is missing. The macOS agent and platform suites passed (447 and 59 tests, seven opt-in cases ignored). All four daemon scheduled-lease tests passed, including revocation and relock.

On November 24 an isolated signed daemon at revision `1a5760bb` ran on an unlocked Mac with another app in front. Creation from an old conversation succeeded for the default project. The provider database confirmed the returned session's directory, and the foreground observer recorded no activations. Requesting a different single-root project exposed the web dialog described above: the old guard rejected it before writing the search and left the empty picker open. That second request did not submit a prompt.

The signed arm64 build at `cef74bb6` completed two cross-project requests on the same unlocked Mac. Before each request both running providers had empty composers, and the other providers had no open editor. The first request reused an empty home and selected a different project. From the resulting conversation, the second pressed New chat, opened the project picker, selected the other single-root project, verified the routed form and submitted. Both operations returned applied. A separate query of the Codex thread database confirmed both receipt IDs had the requested working directories. A process activation observer saw the same other application in front throughout both requests and recorded zero activations. The live list exposed one project entry as an identified AXStaticText containing an identical AXStaticText child.

### Locked Use device acceptance, 2026-11-24

The system LaunchAgent ran the signed `musterd` from `/Applications/Muster.app`, version 1.1.47 (137), built from `main` at `0818fceb`. Before locking, the operator verified that Codex showed an old chat in a flat sidebar with no project-specific button and that every open provider composer was empty.

A change in local input stopped the first request before submission. Once input stabilized on the locked console, a fresh request ran under Locked Use. With another app in front, Codex followed `codex_background_new_chat` → `codex_background_project_picker` → `routed_form_verified` → `submit` for Manager. The foreground observer recorded only the macOS login window, Muster and the return to the login window. After relock, an independent lookup of the returned session ID in the Codex thread database confirmed that its working directory was the requested Manager root. [ADR 0298](0298-desktop-task-execution.md#locked-use-device-acceptance-2026-11-24) records the lease and receipt sequence.
