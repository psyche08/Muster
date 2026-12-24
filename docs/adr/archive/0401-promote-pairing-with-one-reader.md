# ADR 0401: Keep the existing reader when promoting a pairing connection

- Date: 2026-12-04
- Status: Superseded by [ADR 0002](../0002-network.md) on 2026-12-18 (was: Accepted)
- Domain: network
- Related: ADR 0380, ADR 0385 and architecture section 3.5

## Context

The accept loop starts a stream and datagram reader on an incoming pairing link before membership is approved. Approval already puts the connection in the member pool. Adoption also starts a second reader, so the same QUIC connection can notify the close observer twice.

## Decision

Separate adopting a member link from starting its reader. Start a reader for a newly dialed or accepted member link only when adoption chooses it. On pairing approval the existing reader continues. Keep generation, membership, duplicate selection, presence, gossip and heartbeat checks in their existing owners.

## Alternatives

Changing transport timeouts would leave the two readers alive. Delaying the initial reader until approval would prevent the pairing stream from reaching the approver.

## Consequences

Promotion keeps one stream accept loop and one datagram consumer. Concurrent independent connections can still compete when both ends dial. This change does not establish the cause of every replacement during a transport rebuild.

## Verification

Approve a join while membership enforcement runs, confirm the admin holds the connection, then shut down and count close notifications for the peer. Run the link and transport repair tests with the existing default timeouts.

### Paired desktop verification, 2026-12-04

Before the change the regression observed two close notifications for the same approved pairing connection. After the change it observed one. The network library and the five pairing/link integration cases passed. The application flow suite also passed once at default and once at background priority.
