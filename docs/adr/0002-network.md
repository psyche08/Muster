# ADR 0002: Network transport, recovery and the virtual network

- Date: 2026-12-18
- Status: Accepted
- Domain: network
- Fact document: [architecture/network.md](../architecture/network.md)
- Related: [ADR 0003](0003-identity-and-access.md) (membership, grants and
  the one authorization function), [ADR 0004](0004-locked-use.md) (Locked
  Use over forwarded calls), [ADR 0013](0013-agent-providers.md) (cloud task
  paging), [ADR 0017](0017-desk-and-displays.md) (desk lanes),
  [ADR 0019](0019-windows-app.md) (the Windows network node)

## Context

Muster devices reach each other over PeerLink: one authenticated QUIC
connection per member pair, direct or through `muster-relay`. It carries
service streams, forwarding streams and vnet datagrams. Desktops keep two
relay carriers, QUIC over UDP and TLS over TCP, on public port 9443 with a
three-second failure deadline (architecture D13). Phones keep one carrier at
a time. Shared Rust owns routing, deadlines and lifecycle; apps only display
state.

The decisions below answer the forces seen in use: carrier switches that
flapped on one RTT line, lost probes that tore down live carriers, local
socket failures that Quinn reports only on the send path, a slow peer that
blocked unrelated RPC on a shared socket, a helper open that finished after
its deadline with nobody waiting, a pairing link that stayed "offline", and
controlled-only servers that must not start traffic.

This record consolidates the archived records listed under "Records it
replaces". The fact document describes the current state; this record holds
the decisions in force and why.

## Decision

### 1. Relay carriers and probes

- Failover is immediate. A carrier that fails or stops answering probes is
  left at once. (was 0136)
- RTT selection has a gap between leaving and returning, in
  `muster-net::secure_relay`. Traffic leaves QUIC for TLS only when QUIC's
  smoothed RTT is above 1.5 times TLS's and above TLS's plus 20 ms. While
  traffic is on TLS, or nothing is chosen, QUIC is preferred unless it is
  above 1.25 times TLS's and above TLS's plus 10 ms. (was 0136)
- An RTT-driven switch waits until the other carrier has been preferred
  without a break for `SETTLE` (30 s), with at least three probe successes.
  This replaces the earlier 10 s dwell. (was 0136)
- Samples are clean. A reply to a resent probe proves the carrier is live
  but is not an RTT sample (Karn's rule). A carrier's first sample is the
  round trip of its first full-frame probe, not its connection time. Both
  rules also apply to the phone strategy. (was 0136)
- Switch log lines keep their prefix and name both RTTs, for example
  `relay carrier Some(Quic) -> Some(Tls) (rtt quic=84ms tls=25ms)`, so a log
  reading can tell an RTT decision from a failover. (was 0136)
- A pending liveness probe resends the same nonce every second inside its
  original three-second window. Retries never extend the deadline or replay
  application operations. ACK matching, MTU validation, TLS fallback and
  hysteresis are unchanged. A healthy probe is sent once, and phones still
  send no periodic probes. (was 0002)

### 2. Transport recovery under one owner

- `musterd` keeps one `Arc<Node>` for its whole life. Automatic repair and
  a relay change replace only the transport generation (socket and
  endpoint), through the Node's single recovery owner. Node identity,
  service subscriptions and the datagram channel stay. (was 0004)
- Global recovery has three triggers: the endpoint receive driver ends;
  `PlainUdp` latches a structural local socket error from a send or writable
  call (`ENOTCONN`, `EBADF`, `ENOTSOCK`); or two consecutive random local UDP
  challenges, sent to the socket's own address every five seconds, go
  unanswered. Peer timeouts, relay outages, ICMP errors and path MTU errors
  never trigger it. On Windows the three codes are Winsock's (`WSAENOTCONN`,
  `WSAEBADF`, `WSAENOTSOCK`). (was 0004)
- Rebuilds back off exponentially up to one per minute, also when a new
  generation fails at once. A network-change notification cannot skip the
  minimum interval. Shutdown cancels pending recovery and cannot publish a
  replacement afterward. The control-frame receive loop yields after 64
  packets. Recovery never replays application writes. (was 0004)
- The vnet keeps its Node, packet loops, flow filter, TUN descriptor and
  helper connection through every recovery. No second reader, TUN or helper
  is created. (was 0004)
- On Apple platforms one address-unavailable error from a UDP receive is
  retried within the same receive poll. A repeated immediate error, and every
  other fatal socket error, goes to the transport supervisor above; the
  independent local receive-health probe stays. (was 0303)
- On Windows a receive error that concerns one datagram is skipped and the
  socket is read again: `WSAECONNRESET` and `WSAENETRESET`, an ICMP answer to
  something sent earlier, and `WSAEMSGSIZE`, an incoming datagram longer than
  the buffer, which Unix cuts instead. Anyone can send the long one, so it
  must never end the endpoint.

### 3. Vnet startup

- Each daemon has one tracked vnet startup task. Callers observe its
  completion for at most three seconds. The deadline does not stop the task:
  it awaits the one blocking helper open and publishes the vnet as soon as
  the result arrives, after it rechecks shutdown and the signed address
  plan. A failed attempt is logged and completes; no timer retries and no
  service restart. (was 0008, 0004)
- Shutdown closes admission, cancels and joins the startup task, and aborts
  the packet tasks before it releases the helper. The job that opened a
  descriptor owns a late result and drops it. RPC readiness never waits for
  the helper. (was 0008, 0004)
- On Windows the daemon remembers a failed adapter open for its current
  signed address and subnet and reports `can_retry_vnet` in device state. A
  local-only `NetworkRetryVnet` request admits one new attempt through the
  same startup worker while that plan still matches the active member.
  Remote principals, a disabled vnet and a changed plan are refused. Settings
  offers the action only when the daemon reports it. (was 0271)

### 4. Forwarded RPC

- Routing and request lifecycle live in Shared Rust (`muster-rpc`). The RPC
  server dispatches an addressed call without blocking its connection
  reader. Connection setup is serialized per target, never across targets.
  (was 0005)
- Every forwarded call, and every embedded remote operation, owns its own
  service stream on the peer's pooled, authenticated QUIC connection
  (`Node::open`). A watch owns its stream until it ends; its history
  reconciliation uses a separate stream. There is no cross-operation stream
  cache. A new stream never opens a new connection: exhausted stream credit
  waits inside the existing connect and service-open deadline. (was 0146)
- At most 256 forwarded calls are active (`MAX_FORWARDED_CALLS`).
  Cancellation and socket EOF cancel pending setup, and an abandoned call is
  never forwarded later. A dropped call queues its cancellation; if the
  bounded writer cannot take it, the connection closes. (was 0005)
- Cancellation after dispatch is an unknown outcome, never proof that a
  mutation did not run and never a retry trigger. A forwarded cancellation
  drains for two seconds, so watch acknowledgements and confirmed mutation
  receipts survive it. (was 0005, 0006)
- A unary call drains events while it waits for its response, so a response
  after more than 256 events cannot deadlock. Session-list and Locked Use
  deadlines are not enlarged for this. (was 0005)

### 5. Pairing links and member presence

- After `Node::join` installs the verified roster, the admin is marked
  online only if it is now an active member and its current connection is
  alive. Relay registration or roster membership alone never mark a member
  online. (was 0012)
- Adopting a member link and starting its reader are separate. A pairing
  link keeps the reader it started with when approval promotes it; a reader
  starts only for a newly dialed or accepted member link that adoption
  chooses. Each connection reports one close. (was 0401)

### 6. Reply-only servers on the vnet

- The packet filter checks both ends of a flow against the signed roster. A
  controlled-only server may send TCP and UDP only on flows a member opened
  to it, and one matching echo reply per recent inbound ping. The return
  path is bound to the member, addresses and ports, or to the echo contents.
  New connections, expired replies and fragments from a server are dropped.
  This replaces the blanket ICMP exception servers had before. (was 0471)
- The sending daemon and the destination both refuse target RPC and forward
  requests that a server originates. Servers keep pairing, roster sync,
  heartbeats and transport maintenance. (was 0471)

### 7. Local network policy in Settings

- Settings reads and saves the local daemon's policy, whichever member is
  selected elsewhere. The selected-device flow outside Settings is
  unchanged. The daemon parses and commits the complete policy and rejects
  an invalid list without a partial write. The Windows form edits one port
  rule per line and saves with the latest reported values of the other
  fields. (was 0262)

### Model connections on the Mac VNet

For [model routes](0033-model-gateway.md), resolve the signed network and
active device on the live VNet. Bind both the helper-owned utun interface
and its source VIP. Use the numeric peer VIP and configured TCP port.
Keep the receiving VNet packet policy in force. Stop on loss of the
binding. Platforms without this binding cannot make device requests.

## Alternatives

- Only lengthening the dwell keeps switching on one sample. Never switching
  for RTT would strand traffic on a shaped UDP path. Comparing minimum RTTs
  needs a sample window and data to tune it. (was 0136)
- A longer relay timeout breaks the three-second detection contract.
  Silencing Quinn errors hides real socket failures. (was 0002)
- Restarting the service hides the defect and interrupts unrelated work.
  Peer-timeout heuristics mistake an offline peer for a local failure.
  Reopening the vnet on each transport replacement races routes, helpers
  and descriptors. (was 0004)
- Polling `maybe_start_vnet` adds retries and lifetime ambiguity; waiting
  for the helper at startup delays RPC. (was 0008)
- A timer or generic refresh could raise the Windows elevation prompt while
  nobody is there; rejoining the network to repair an adapter touches
  membership. (was 0271)
- Larger UI timeouts hide shared-socket blocking. One connection per UI call
  leaves the cancellation race. A fixed pair of traffic-class streams keeps
  cross-operation head-of-line blocking; a QUIC connection per request
  repeats authentication; a second pool duplicates Node's lifetime rules.
  (was 0005, 0146)
- Reconnecting a healthy pairing link is unnecessary, and marking every
  roster member online has no liveness evidence. Delaying the first reader
  until approval would starve the pairing stream. (was 0012, 0401)
- Per-host firewall rules for servers depend on interface names and
  unrelated local configuration. (was 0471)
- DNS failover behind one relay name, two names on one host, or relays that
  federate datagrams were rejected in favor of independent relays with dual
  desktop registration, should a fallback relay be built (see
  Consequences). (was 0285)

## Consequences

- RTT-driven switches are rare and at least 30 s apart; failover is as fast
  as before. After a failover, traffic returns to the recovered carrier no
  sooner than 30 s after it is preferred again. A QUIC path slower only
  within the gap stays on QUIC. `carrier_rtt` excludes connection time and
  retry delay. (was 0136)
- Loss recovery uses at most three probe sends per deadline. A persistent
  outage still fails over. (was 0002)
- A persistently broken local socket stays degraded with at most one rebuild
  per minute. Relay registration, peer convergence and a retained vnet
  binding are separate diagnostic events, not interchangeable proof of
  recovery. (was 0004)
- Each operation pays one service-open acknowledgement on a warm
  connection. A relay outage still interrupts every stream on the shared
  connection. (was 0146)
- Server rules are enforced by updated peers; deploy the server update to
  enforce them toward older peers. Incoming SSH to a server still uses the
  receiver's policy and native authentication. (was 0471)
- Saving an empty port list removes the configured rules. The operating
  system's firewall is separate from Muster's rules. (was 0262)
- A newer Windows GUI attached to an older node does not offer the vnet
  retry. (was 0271)
- Open: a second, independent relay is proposed and not built. The client
  uses one relay endpoint, so losing that host or uplink cuts off
  relay-dependent peers and new rendezvous; a working direct link still
  carries traffic. The proposal: two relays on separate hosts and uplinks,
  each with its own certificate; an ordered primary and fallback endpoint in
  local settings and in invitations; desktops register on both; outbound
  relay chosen per peer and confirmed by a fresh end-to-end challenge;
  failback only after 60 s of primary health and a successful peer round
  trip; ABSENT, PRESENT and WATCH keyed by relay and generation, so one
  relay's ABSENT never marks a peer offline; mailbox items published to both
  relays, read from either and deduplicated, never rolling back known
  membership; per-relay and per-peer path state shown in CLI and Settings.
  It needs a second public endpoint and updated clients. (was 0285)
- Open: carrier switch counts under the settle rule have not been read from
  an installed daemon's log. (was 0136)
- The cloud task paging recorded together with the probe fix belongs to
  [ADR 0013](0013-agent-providers.md); the native renderer refusal guidance
  in the same record belongs to [ADR 0005](0005-desktop-writers.md).
  (was 0002)

## Verification

- `muster-net` unit tests in `secure_relay.rs`:
  `rtt_near_the_line_or_briefly_high_keeps_the_carrier` (fails with the gap
  removed), `selection_failure_hysteresis_and_rtt`,
  `cancelled_relay_endpoint_retires_socket_despite_stale_quinn_handles`.
  `secure_relay_tests.rs`:
  `lost_probe_is_retried_inside_original_deadline_without_reconnecting`
  (also asserts the resent probe leaves the RTT unchanged).
- `muster-net` recovery tests in `node.rs`:
  `send_only_socket_failure_recovers_without_receive_error`,
  `silent_receive_pump_stall_is_detected_without_peer_failure_heuristics`,
  `fatal_socket_error_rebuilds_same_node_and_rejects_retired_connections`,
  `offline_peer_and_unreachable_path_do_not_rebuild_global_transport`,
  `vnet_bidirectional_survives_repeated_transport_and_relay_replacement`
  (real QUIC DATAGRAM traffic through paired mock utun descriptors).
  In `magicsock.rs`:
  `receive_goes_on_after_a_lost_and_an_oversized_datagram`,
  `a_datagram_too_long_is_dropped_and_a_dead_socket_is_reported`.
- `muster-net/tests/link.rs`: `pair_sync_forward_and_revoke` (asserts the
  joiner sees its admin online right after pairing),
  `membership_enforcement_spares_a_join_in_progress` (one close
  notification for a promoted pairing link),
  `unavailable_relay_fails_then_recovers_without_user_action`. The vnet
  filter test `server_only_returns_authorized_inbound_traffic`.
- `musterd`: `delayed_helper_completion_is_consumed_without_another_start_request`,
  `delayed_helper_success_publishes_vnet_and_shutdown_closes_descriptor`,
  `windows_vnet_retry_disabled_for_an_isolated_node`,
  `windows_vnet_retry_requires_the_failed_current_plan`.
- `muster-rpc`: `stalled_watch_does_not_block_other_calls_and_cancels_its_target`,
  `each_forwarded_request_owns_an_independent_stream`,
  `concurrent_signed_calls_own_streams_and_preserve_proof`,
  `dropped_deadline_cancels_connection_setup`,
  `disconnect_cancels_stalled_target_setup`,
  `cancelled_forward_preserves_confirmed_mutation_receipt`.
- Linux network-namespace acceptance (`src/muster/scripts/vnet-netns-test.sh`):
  direct paths, pairing, grants, and a server that reaches nothing of the
  desktop's.
- [NETWORK_RECOVERY.md](../NETWORK_RECOVERY.md) holds the log guide and
  the installed recovery evidence.
- Open acceptance: carrier switch counts on an installed daemon; per-stream
  watch latency on a physical iPhone; real Windows elevation, Wintun
  adapter and cross-device traffic after a vnet retry; SSH and echo refusal
  toward deployed Linux servers; the fallback relay fault matrix, which waits
  for an implementation.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0002](archive/0002-provider-limits-and-bounded-relay-probes.md) | Respect provider limits and tolerate lost relay probes within the deadline | In force: §1 (probe retry). Cloud paging: [ADR 0009](0009-session-catalog.md) §3; renderer refusals: [ADR 0005](0005-desktop-writers.md) §7 |
| [0004](archive/0004-transport-recovery-and-stable-vnet-owner.md) | Recover transports under a stable Node and Vnet owner | In force: §2, §3 |
| [0005](archive/0005-isolate-desktop-rpc-requests.md) | Isolate desktop RPC requests and retain desktop authorization | In force: §4. Cancellation amended by 0006; its desktop authorization notes are replaced by [ADR 0003](0003-identity-and-access.md) §2 and [ADR 0004](0004-locked-use.md) |
| [0008](archive/0008-complete-delayed-vnet-startup.md) | Complete delayed Vnet startup independently of callers | In force: §3 |
| [0012](archive/0012-pairing-presence-promotion.md) | Promote the verified pairing link to online | In force: §5 |
| [0136](archive/0136-settle-relay-carrier-switches.md) | Settle relay carrier switches | In force: §1 |
| [0146](archive/0146-request-streams-over-the-quic-peer-pool.md) | Requests own service streams over the QUIC peer pool | In force: §4 |
| [0262](archive/0262-local-settings-port-policy.md) | Save the Settings port policy on the device that supplied it | In force: §7 |
| [0271](archive/0271-windows-vnet-retry.md) | Retry failed Windows vnet startup on the running local node | In force: §3 |
| [0303](archive/0303-apple-udp-receive-route-errors.md) | Retry an isolated Apple UDP receive route error | In force: §2 |
| [0285](archive/0285-fallback-relay.md) | Reach a peer through an independent fallback relay | Proposed, not implemented: Consequences |
| [0401](archive/0401-promote-pairing-with-one-reader.md) | Keep the existing reader when promoting a pairing connection | In force: §5 |
| [0471](archive/0471-reply-only-servers.md) | Reply-only servers on the virtual network | In force: §6 |

## Amendments

- 2026-12-29. Bind model requests to the active VNet to prevent LAN
  fallback. Verify source, destination and a missing interface separately.

Later changes to this decision rewrite the sections above and add a dated
entry here: what changed, why, and how it was verified.

- 2026-12-27. The recovery rules of §2 hold on Windows too. One UDP datagram
  longer than 1,472 bytes, from any sender, ended the QUIC endpoint there and
  forced a transport rebuild, because Winsock fails the receive where Unix
  cuts the datagram; the structural send errors and the path MTU error were
  compared with the C runtime's numbers, which Winsock never returns. The
  loopback media channels of a remote desktop session and the plain UDP test
  relay ended the same way when a port was closed. Verified on Windows with
  the `muster-net` and `muster-relay` tests, each new one seen to fail
  without its fix; not verified between two installed devices.
