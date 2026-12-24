# ADR 0471: Reply-only servers on the virtual network

- Date: 2026-12-12
- Status: Superseded by [ADR 0002](../0002-network.md) on 2026-12-18 (was: Accepted)
- Domain: network
- Related: [ADR 0404](0404-linux-controlled-only-with-tpm.md), [ADR 0467](0467-paired-administrators.md), [network](../../architecture/network.md)

## Context

A controlled-only member could initiate an ICMP echo even with an empty
scope set. Older peers may apply different service rules. Server operators
require inbound access only, including on mixed-version networks.

## Decision

Supersede the blanket ICMP exception in ADR 0404 for servers. In Shared
Rust check both ends of a server flow against the signed roster. Permit a
server to return TCP and UDP packets for an admitted flow and one matching
echo response per recent inbound ping. Bind the return path to the member,
addresses and ports or echo contents. Reject new connections, expired
replies and fragments on those paths. Preserve direct desktop traffic and
local MTU feedback. Refuse server-originated target RPC and forward requests
locally as well as at the destination.

## Alternatives

Per-host firewall rules would depend on interface names, connection
tracking and unrelated local firewall configuration. Scopes alone do not
cover echo requests.

## Consequences

Servers retain pairing, signed roster synchronization, heartbeats and
transport maintenance. Incoming SSH still uses the receiver's policy and
native authentication. Neither a LAN route nor a physical firewall is
changed. Deploy the server update to enforce the rule toward older peers.

## Verification

Exercise TCP, UDP and ICMP direction, identity, expiry and replay in the
packet filter. Verify real SSH and echo from a member to two Linux hosts
and the reverse refusals after deploying the new daemon.
