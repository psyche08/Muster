# ADR 0029 — Open an explicitly exported image from its old link

- Date: 2026-12-22
- Status: Accepted
- Domain: conversation-ui
- Fact document: [Conversation](../CONVERSATION_WORKBENCH.md)
- Related: [0010](0010-conversation-view.md), [0026](0026-original-conversation-images.md)

## Context

An assistant supplied a Markdown link to a local screenshot stored outside
the project. A phone could see the link but had no right to read that path.

## Decision

Keep the workspace boundary. An operator can copy the chosen image into
the session project and send the resulting path to current viewers. New
viewers can resolve a previous absolute local image link to that same copy.
Use a fixed workspace directory and a SHA-256 of the decoded source path.
The digest names a copy, never grants access. No viewer asks the host to
open the original path. Reject malformed paths, nonlocal links and traversal.

## Alternatives and consequences

An extension allowlist alone would expose private screenshots. A link in
model output cannot authorize a read. Export requires an explicit local
action. Files absent from the workspace remain unavailable. Inline message
images retain their original transfer and validation rules.

## Verification

Test URL encoding, file URLs, same names in different folders, unsupported
targets and missing exports. Compare the exported bytes with the original
through a session file read. Check phone interaction separately.
