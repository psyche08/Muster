# ADR 0028 — Refresh places for the selected provider

- Date: 2026-12-22
- Status: Accepted
- Domain: mobile-apps, ax-control
- Fact document: [Mobile apps](../MOBILE_APPS.md)
- Related: supersedes the mixed directory list in [0020](0020-mobile-apps.md), continues [0027](0027-new-session-targets.md)

## Context

The form reused one device listing across providers and openings. A registered
project could appear under another app. Standing Unlock also held the console
write lock against a folder read because browsing requires Agent control.

## Decision

The scoped Codex response can also carry a bounded list of display
names and desktop effort suggestions from the target's local model
catalog. Only visible model names and known level labels are projected.
The list follows the same refresh sequence as places. The live menu
still decides what can be applied. No additional desktop interaction
is allowed during a directory read.

Shared Rust refreshes the selected device and provider on open, selection and
explicit refresh. Only the current request can populate that picker, including
an empty answer. Show registered Codex projects, local Claude environments or
recent folders for the selected CLI, Orca workspace family or standalone DSH.
Request only one app's registrations through an optional DirectoryList
field, filtering mixed answers from older hosts. Load folder names on demand. Apple presents
the corresponding picker and clears incompatible input on a target change.
DirectoryList retains the Agent control grant. It reads names and metadata
without driving a window and takes no console write lock. Creation retains
its separate checks.

## Alternatives

A short cache lifetime can still show a different provider's folders. Loading
all session histories would increase latency and require unnecessary reads.

## Consequences

Switching targets costs a fresh bounded read. Recent workspaces depend on
the host's session catalog. App presets can differ from live menu entries,
so the app still verifies the destination before sending a message.

## Verification

Exercise selection changes, empty and late replies, provider isolation and
the console lock classification. Build and verify signing separately. Check
paired browsing during Standing Unlock on an installed Mac and distinguish
listing success from acceptance of a first message by each desktop app.

## Amendments

- 2026-12-23. Supply model-dependent suggestions on a cold form without
  opening a session's menus. Test filtering and stale responses.
