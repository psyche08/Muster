# ADR 0498: Device controls and bounded send failure reporting

- Date: 2026-12-14
- Status: Superseded by [ADR 0003](../0003-identity-and-access.md) on 2026-12-18 (was: Accepted)
- Domain: identity-access
- Related: ADRs 0214, 0391, 0395, 0426, 0494, 0497. Supersedes the device roster in ADR 0437 and narrows §5.11 of desk-and-displays to a selected source.

## Context

The Mac panel duplicates the device list. Network rename is difficult to find.
A host with no agent installed needs a quiet empty state. Desk locks need an
explicit source and support needs bounded evidence of failed Agent sends.

## Decision

Keep the full device list and signed administrator rename in the app. Remove
the menu roster and its keyboard stops. Omit empty agent availability noise.
Select a single shared Mac by stable ID in receiver-owned policy. Use
authenticated direct desk links, current input grants and a fresh lock edge.
The owner selects this Mac as publisher or a peer to follow. Only followers
offer a single-use token on their selected link. Pause, sleep, covers, stale
pairings and revocation prevent a lock. Old peers without a token stay quiet. Never
unlock or forward a received lock.

Submit only classified Agent send failures through the existing sealed
report endpoint. Keep a durable per-install daily budget of three automatic
submissions and carry excess counts into the next eligible failure. Exclude
message bodies, raw errors, files from the session, device labels and logs.
Manual reports remain independent. A device counts attempts on the sending
host by local calendar day. A failed upload returns its counters for the
next eligible failure. A duplicate ledger operation or uncertain outcome
cannot trigger a submission. The signed envelope includes the device public
key, kind, version and build commit. Omit network ID and member names.
The report endpoint follows the existing release configuration and opt-out.

## Alternatives

Local aliases disagree across peers. Following any peer widens authority.
Uploading a diagnostic bundle for every error exposes unnecessary data.

## Consequences

Unconfigured peers stay independent. Reporting depends on the configured
report service. A quiet day does not flush overflow on its own.

## Verification

Exercise the menu and rename entry, empty and failing agent states, lock
selection and rejection including feedback, and quota rollover across
restart. Check Rust and Swift builds, localization and public content.
Keep real locks, external submissions and installed acceptance separate.
