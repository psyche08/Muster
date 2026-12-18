# ADR 0467: One mobile and one desktop administrator

- Date: 2026-12-12
- Status: Superseded by [ADR 0003](../0003-identity-and-access.md) on 2026-12-18 (was: Accepted, device acceptance pending)
- Domain: identity-access
- Related: [identity and trust](../../architecture/identity-and-trust.md), ADR 0218, 0284, 0404

## Context

The existing signed roster permits any number of administrators. Restricting
replay of old role grants would invalidate already signed descendants.
Muster 1.8.0 needs two equal administrators, one phone and one desktop.
Servers remain controlled only.

## Decision

Use the existing access editor. The first effective role change issued by the
updated daemon activates a signed roster rule in that same entry. Probe
all active consumers for decoder support before activation. Older histories
remain verifiable. Require an unambiguous pair or singleton after the edit.
A legacy network with excess administrators can demote them before activation.
Do not replace another administrator implicitly or demote the last one.
Keep the normal role, presence and service checks for both administrators.
A scope alone cannot grant roster management.

Enforce the rule in Shared Rust on issuance, validation and deterministic
replay. Resolve concurrent claims in canonical topological order. Suppress
conflicting changes as a whole. A removal or demotion cannot orphan the
network. Scope edits alone do not change roles.

## Alternatives

A picker-only limit would leave direct RPC and remote signed changes open.
Resetting the roster would break existing membership and device identities.

## Consequences

All members need the new decoder before the first transition. Thereafter
ordinary administration remains possible when the other administrator is
offline. A solo administrator first promotes a device of the opposite class
before handing off its own seat.

## Verification

Check legacy replay, wire round trips, both orders of promotion, concurrent
claims and demotions, removal, server exclusion and phone administration.
Paired hardware acceptance and distribution remain separate.
