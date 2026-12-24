# ADR 0489: Show the single ChatGPT Dots home conversation

- Date: 2026-12-13
- Status: Superseded by [ADR 0007](../0007-native-desktop-sessions.md) on 2026-12-18 (was: Accepted)
- Domain: native-sessions
- Related: Supersedes the catalog mapping in [0469](0469-chatgpt-dots.md), [0475](0475-session-continuity.md)

## Context

Work conversations carry the tpp origin, including unrelated projects.
The desktop Dots entry opens one persistent conversation. On macOS its
web area exposes the generic app address, a Dot controls group in the
chat toolbar and the customization control. The mode menu can still say
Codex. The page uses speaker headings on individual articles.

## Decision

Expose one home row per verified ChatGPT catalog identity. Deduplicate the
same identity across devices in the aggregate list, preferring the local
host. Preserve the selected host for navigation and authorization. Exclude
legacy per-Work rows on new viewers. Never redirect old thread handles.
Launch the verified application at `codex://dots` and require independent
page confirmation. Require a fresh catalog binding on observation.
Treat the speaker heading as metadata only in this view.

## Alternatives

The latest Work conversation and a title search can both open unrelated
content. A single global ID could mix accounts. Neither is safe.

## Consequences

Hosts and viewers need the new mapping. Missing or ambiguous account and
page evidence prevents attachment. Existing histories stay in place.
This follow-up does not change the published 1.8.0 packages.

## Verification

Exercise zero and multiple Work rows, disjoint accounts, duplicates across
devices, old hosts, exact controls, speaker roles, ordinary chats and
spoofed content. Cross-check native builds and the paired read-only view.
Do not send test prompts into the owner's persistent Dots conversation.

## Evidence and remaining checks

The focused Rust tests passed for the desktop parser, account changes,
catalog filtering and multi-device projection. Windows x64 cross-check
passed with warnings. The installed Mac catalog returned one Dots row.
The paired pre-fix hosts returned multiple Work rows. A redacted replay
of the native Mac view preserved the article count, including both the
direct speaker heading and the single-group wrapper. One composer and
one send control were identified. No message was sent. Installed paired
navigation and write acceptance with the new hosts and viewers remain
unverified. Other UI languages can require additional control labels.
