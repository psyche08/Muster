# ADR 0112: Ignore native catalog read failures in the interface

- Date: 2026-11-03
- Status: Superseded by [ADR 0009](../0009-session-catalog.md) on 2026-12-18 (was: Accepted; verification pending)
- Domain: session-catalog
- Related: [ADR 0110](0110-native-groups-paging-and-session-entry.md), [ADR 0111](0111-native-organization-ax-and-file-confirmation.md)
- Renumbered from 0107 when [ADR 0107](0107-l4forwarder-in-muster-app.md) landed on `main` first;
  the decision and its evidence are unchanged.

## Context

Transient native Pin, Section and Project metadata read failures repeatedly appear
in the session list. The owner requests that these reads be silently ignored.
This supersedes only ADR 0110's unavailable-notice presentation decision.

## Decision

Shared Rust keeps native read failures internally, preserving the last complete
provider metadata snapshot when available. Missing initial metadata contributes
no grouping information. Do not project those notices into catalog responses or
promote catalog notices from older peers into UI errors. An older peer lacking
native pagination also falls back silently. Preserve actual transport errors,
search coverage notices and mutation rejection/unknown-result reporting.
Native mutations still require current readable metadata and file confirmation;
a cached display snapshot does not authorize a change.

## Alternatives

Repeated warnings obscure the usable catalog. Dropping the previous valid
snapshot makes transient reads move sessions between groups. Suppressing all
errors would hide failed mutations and transport failures. Retrying native UI
operations would violate the existing unknown-outcome rule.

## Consequences

A temporarily stale group may remain visible without an alert. A user-requested
mutation can still report that current metadata is unavailable. This is a Rust
presentation policy shared by desktop and mobile, with no platform fallback.

## Verification

Exercise repeated catalog responses containing read notices and retained group
metadata; ensure they do not add UI errors. Verify transport errors still appear.
Existing provider retention and fail-closed mutation tests remain required.
Record source checks, builds, device installation, OTA publication and native
operation acceptance separately. No device acceptance is implied by unit tests.

Source verification: 523 agent/app-core/platform library tests passed, with five
existing ignores; strict Clippy passed. The initial sandbox run could not create
Unix sockets; the same suite passed when local sockets were permitted. Mac/iOS
builds, installation and OTA publication remain pending for this candidate.

## Concurrent device subscriptions

An initial refresh waits for the first result from each requested device.
A live subscription can deliver many frames during that same refresh. Counting
frames as devices finishes the refresh too early, and draining a shared error
list lets one device's next frame erase another device's refusal.

Shared Rust will track initial replies and the latest catalog error by device ID
inside the existing refresh epoch. Publish the collected errors after all
initial replies, in a stable order. Further replies replace only that device's
outcome. A refresh with no eligible devices clears obsolete errors immediately.
Provider metadata notices remain silent. Verify duplicate and late deliveries,
two independent failures, recovery and an empty set of eligible devices.

The Windows agent guide verifies the per-device result with a bounded,
catalog-only subscription. Count the RPC's list changes and classify its end
from the error envelope or CLI diagnostic. This lets an operator see a
healthy sibling stream and a specific refusal without logging conversation
titles. Exercise both outcomes with the same CLI used by the desktop.

In a Windows device check, relay-connected desktops delivered initial
snapshots and remained subscribed until the observer cancelled. A reachable
direct peer refused catalog access. Filtering the installed GUI to the
refusing peer showed the policy error. Filtering to an allowed peer showed
its catalog rows. Returning to all devices restored the refusal. The guide's
probe was run verbatim against both kinds of peer.
