# ADR 0360: Show one session activity and the originating client in the catalog

- Date: 2026-12-02
- Status: Accepted
- Related: [ADR 0212](0212-forced-mask-tiles-and-session-launch.md), [ADR 0340](0340-orca-app-provider.md), [ADR 0356](0356-bound-sdk-catalog-rows.md)

## Context

The macOS catalog could show both unknown and process alive for one session. Native CLI discovery initialized activity to unknown even when its journal contained a settled turn. The stacked launch category and provider label could also obscure which client created the session.

## Decision

Project one list activity in Shared Rust. A live pending request takes precedence. Working and verified session-bound process liveness share an active badge; the explanation distinguishes their evidence. An explicit latest CLI turn outcome survives daemon restart. A later submission supersedes that outcome. Keep liveness, action eligibility and provider routing independent of presentation.

Show the originating application or CLI once, followed by its device. Use recorded Orca agent metadata for supported Orca variants. With incomplete metadata show the known provider name.

## Alternatives

Elapsed time, directories and session titles do not establish turn completion or client identity. Treating a stored running turn as a live process after restart would misreport interrupted work.

## Consequences

Older peers still supply state and process evidence. A cached row on an offline host shows unconfirmed activity. A peer without new historical metadata cannot establish the last CLI outcome. Legacy CLI group records that do not identify a client omit the client badge. No migration of stored sessions is required.

## Verification

Exercise the status precedence, journal replay across restart and client mapping. Verify the installed host and paired viewer against existing sessions without changing a provider session.
