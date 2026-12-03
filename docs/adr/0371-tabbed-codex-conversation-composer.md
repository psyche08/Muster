# ADR 0371: Recognize the primary Codex conversation in a tabbed window

- Date: 2026-12-03
- Status: Accepted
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
