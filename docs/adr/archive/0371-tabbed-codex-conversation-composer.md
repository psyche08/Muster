# ADR 0371: Recognize the primary Codex conversation in a tabbed window

- Date: 2026-12-03
- Status: Superseded by [ADR 0006](../0006-accessibility-control.md) on 2026-12-18 (was: Accepted)
- Domain: ax-control
- Related: ADR 0062, ADR 0343, ADR 0370

## Context

On a paired send the selected session matched and the complete control scan saw one enabled composer. The scan discarded it because the app now nests its main conversation inside a tab panel. Two distinct requests were rejected before drafting.

## Decision

In a complete Codex main-conversation capture, recognize the sole editor in the named Conversation region of the shell's fullscreen primary tab. Require the panel title to match the already resolved web area, a main landmark enclosing the panel, and unambiguous panel and editor evidence. Scope submission and stop candidates to that region. The platform supplies the AX identifier in the existing batched read. Shared Rust makes the selection.

## Alternatives

Accepting every tab panel or choosing the focused text area could write into a tool panel. Retrying a rejected operation cannot resolve the same structural mismatch.

## Consequences

Other panel layouts require their own evidence. Session binding, draft echo, operation receipts and permission-card rules continue to apply.

## Verification

Replay the observed structural pattern and variants with a different panel, competing editors, auxiliary ancestors and a foreign Send button. Use a dedicated paired session for AX-02. Record installed-device evidence separately.

The shared agent library passed 747 tests (four ignored). The macOS platform library passed 49 tests (12 ignored). The focused regression covers a primary editor, foreign Send, competing editors, panel title mismatch, nested navigation and multiple panels.

A Developer ID signed host build at `cac62938` passed bundle verification and the staged installer's peer confirmation. From a paired Mac the installed daemon selected the dedicated session's native AX controller, echoed the draft and applied the send after the provider receipt. The provider history database contained one user item and one assistant item for the unique token in that session and none in the control session.

The test session was seeded with the provider CLI and opened in the desktop app after native creation reported that the new-session form was not ready. Its displayed editor was under Main and Conversation without a tab panel. The multi-tab layout was observed on the affected host before installation and replayed in the regression test. A separate unbundled read-only probe could not acquire a native window. These results cover distinct paths.
