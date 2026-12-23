# ADR 0025 — Missing Claude reply cards and uploaded images

- Date: 2026-12-22
- Status: Accepted
- Domain: ax-control, conversation-ui
- Fact documents: [Agent control](../AGENT_CONTROL_DESIGN.md), [Conversation](../CONVERSATION_WORKBENCH.md)
- Related: amends [0005](0005-desktop-writers.md), [0006](0006-accessibility-control.md) and [0010](0010-conversation-view.md)

## Context

A complete Claude AX scan after Form recovery contained neither the closing
question nor either option. Repeating the same lookup left a valid text
choice unanswered. A separate Codex transcript carried an upload appendix
and an encoded leading space. Its reader retained two submitted rows after
the user messages arrived and could not preview the upload outside the project.

## Decision

Only after a complete Form recovery misses the whole Claude wrap-up may a
validated plain reply go through the same session's AX composer. Use only
the visible label chosen by the user. Keep the original operation, live
question, generation, write lock, draft checks and provider receipt. A
native action, a partial match or a possible submission cannot take this path.

Render a complete receiver-generated upload appendix as filenames. Bind new
uploads to their host session and file digests. Only the configured private
upload root supplies these previews. Preserve the original provider prompt
and compare the displayed user turn with the admitted draft independently
of the ledger. Normalize Codex boundary spaces for display accounting.

## Alternatives and consequences

Longer polling cannot recover absent controls. Executing a provider action
or its hidden description would expand the user's choice. Opening arbitrary
transcript paths would expand file access. Older unbound uploads therefore
keep names without granting access to bytes.

## Verification

Test missing and ambiguous controls, action refusal, changed sessions,
escaped upload markup, malformed paths, changed files, inline thumbnails
and repeated sends. Check installed gateway, upgrade and extension
separately from an end-to-end answer. Never replay a user's failed choice.
