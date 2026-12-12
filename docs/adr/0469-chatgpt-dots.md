# ADR 0469: ChatGPT Dots above the Agent list

- Date: 2026-12-12
- Status: Accepted, device acceptance pending
- Related: ADR 0382, [Desktop Chat mode](../DESKTOP_CHAT_MODE.md)

## Context

The desktop catalog already distinguishes ChatGPT work conversations
(origin `tpp`) from ordinary chats. The installed client handles a Dots URL
with an exact conversation ID. Titles overlap across domains.

## Decision

Expose typed work rows as a dedicated, opt-in Dots list on the selected
host. Check ChatGPT and existing desktop-agent access. Reuse desktop chat
operations and their guards. Bind an independent Dot key to the exact
desktop route and a currently listed ID. Never use title matching for a
Dot. When release and development catalogs coexist, prefer the release
catalog only if both name the same single nonempty ChatGPT host or the
development catalog has no ChatGPT host. Recheck that identity in the read
transaction. Never merge accounts or infer freshness from modification time.
Project the group before Pin and Recent in shared app core, with its
own disclosure and no effect on ordinary paging.

## Alternatives

Combining work and ordinary history loses navigation identity. Inferring a
Dot from a title or matching an arbitrary search result is ambiguous.

## Consequences

Older hosts omit this group. Visibility depends on desktop catalog sync.
The typed origin to Dots mapping and accessible navigation must be verified
on installed builds. On macOS the checked application bundle receives the
official Dots link. On Windows a single exact accessible link is required.
A mismatched or unobservable page cannot be driven.

## Verification

Exercise typed catalog and URL selection, access and account boundaries,
independent grouping, stable ordering and old host behavior. Reserve real
navigation, sending and cross-device acceptance for dedicated QA sessions.
