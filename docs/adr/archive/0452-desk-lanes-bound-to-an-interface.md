# ADR 0452: Desk lanes bound to an interface

- Date: 2026-12-10
- Status: Superseded by [ADR 0017](../0017-desk-and-displays.md) on 2026-12-18 (was: Proposed. Phase A (interface classification and the lane
  transport in muster-net) and phase B (the desk's binding, status, CLI
  and wire fields) are built and tested on macOS; other platforms and
  device acceptance are pending.)
- Domain: desk
- Related: [ADR 0428](0428-desk-v1-service-over-peerlink.md) (`desk.v1`
  over PeerLink, admission); [ADR 0429](0429-macos-keyboard-and-mouse-sharing.md);
  [ADR 0450](0450-share-keyboard-and-mouse-by-default.md) and
  [ADR 0451](0451-live-display-inventory-and-adjustable-mac-placement.md)
  (field numbers taken before this one);
  [desk-and-displays](../../architecture/desk-and-displays.md) §4, §5.5, §6.3,
  §13 (A12); [network](../../architecture/network.md) §3.5;
  [PROTOCOL](../../PROTOCOL.md) §5, §8

## Context

The desk rides PeerLink. PeerLink is one QUIC connection per member over
MagicSock, which picks a direct path or the relay per datagram and moves
between them on its own. Nothing ties desk traffic to one network: on two
Macs joined by a Thunderbolt cable and also on Wi-Fi, the desk may run over
either, and when the cable is pulled the input silently continues over
Wi-Fi or, with `--relay on`, the relay.

The owner's open question U2 asked for the opposite:

- Thunderbolt is preferred when both Macs have it.
- When the network the desk is bound to goes down, the source Mac comes
  home with nothing held, and the peer shows as unavailable with a reason
  that names the interface. Nothing moves to another network by itself.
- The desk is usable again within 5 s once the link passes traffic.
- Pairs without a cable (most users, and every Linux and Windows machine)
  behave exactly as today.

Two designs were compared.

- **A: a gate on PeerLink.** Paths keyed by interface in MagicSock, ranked
  switching, standby paths, and a desk gate on the shared connection. It
  rewrites the hot path every service and every phone uses, and it still
  cannot enforce a binding: on one connection the target cannot tell which
  path an input frame arrived on, and in-flight input follows a fallback
  path until the gate notices.
- **B: a lane.** A separate QUIC connection for the desk on a socket bound
  to one interface. The socket enforces the binding in both directions, the
  target knows the carrier of every stream, and MagicSock, the vnet, RPC,
  gossip and the relay are untouched. A pair without Thunderbolt opens no
  socket and sends nothing.

B is chosen. A design review then settled the rules below (learning held in
memory, explicit choices per end, bridge members excluded, `ACK_OK`-then-EOF
as "unsupported", no new relay revoke).

## Decision

### 1. Lanes: a second, desk-only transport in muster-net

A **lane** is a QUIC connection to one member on a socket bound to one
local interface (`muster_net::lane`).

- **Socket.** On macOS one dual-stack UDP socket on `[::]:0` per lane
  interface, with `IPV6_BOUND_IF` (required) and `IP_BOUND_IF` (best
  effort) set to the interface index, handed to `quinn::Endpoint::new`.
  Quinn sends with `ipi_ifindex` 0, so the binding stays in force; a
  link-local or 169.254 peer is reached through the interface's scoped
  route. If the device check shows v4-mapped sends are not pinned, the
  fallback is two endpoints (v6-only and v4). Other systems have no lanes;
  an interface whose only addresses are loopback binds `127.0.0.1` when
  loopback is allowed (tests).
- **Endpoint lifetime.** An endpoint exists while the desk wants a lane and
  the interface is admitted by this Mac's binding and has an address. It
  survives link flaps (its port stays the same) and is rebuilt only when
  the interface index disappears or is renamed. While its link is down it
  takes no handshake (`set_server_config(None)`), so a dial cannot land on
  a down interface.
- **TLS.** ALPN `muster-lane/1`, SNI `muster`, TLS 1.3, the device
  certificate. The verifier is member-only: it ignores
  `accept_unknown_clients` (an open invite admits a joiner to pairing, never
  to a lane), and a client is pinned to the member it dials, which must
  still be a member. PeerLink's ALPN is refused on a lane port and the lane
  ALPN on PeerLink. Migration is off.
- **Transport.** Keepalive 1 s, idle timeout 3 s, initial RTT 100 ms, no
  DATAGRAM frames, no relay MTU cap (the relay never carries a lane).
- **Registry.** Lanes live in their own registry keyed by (member, local
  interface), never in `Node::connections`; `register_link`, presence and
  PeerLink's dedupe are unchanged. A second connection for a lane within a
  2 s window settles the same way at both ends:
  - a simultaneous dial (each end dialed one) as on PeerLink: the
    connection the lower device id initiated survives (close code 0
    `replaced`);
  - two connections one end dialed (two targets of one attempt, or two
    attempts in flight) by that end's choice: it keeps the first that
    completes and closes the others with code 0, and the end that accepted
    them keeps its registered one until the dialer closes one of the two,
    then uses the other. Keeping whichever handshake finished first there
    could keep a different one at each end, and each would close the
    other's.
- **Streams.** A lane uses the usual service Hello and one-byte ACK. It
  never carries PeerLink's own services (`pair`, `roster`,
  `roster-scopes`, `heartbeat`, `forward`, `remote-desktop`, `lane`).
  Anything else is taken only when the application's
  `ServiceHandler::accepts_lane` says so; musterd will take `desk.v1` only.
- **Membership.** A removed member's lanes close with code 1 `not a
  member`: at the lane driver's next tick, and at once in
  `enforce_membership`, which also forgets the member's offer. Shutdown
  closes all lanes and endpoints.
- **Events.** `Node::subscribe_lanes` reports `Up` and `Down` (cause:
  this Mac's interface, the peer, unwanted by the peer, lost, closed here,
  replaced) with the interface, kind and remote address, plus offer and
  interface changes.
- Close codes: 0 replaced, 1 not a member, 2 lane down (this end's
  interface, or its shutdown), 3 unwanted (not a wanted member or not an
  allowed interface). A lane the peer closed with code 3 is not dialed
  again until the peer offers anew or dials this Mac itself; meanwhile
  status reads peer down.

### 2. Interfaces

`muster-platform` classifies interfaces by type, never by their localised
or renameable names. The rules are OS-free (`muster_platform::netif`) and
tested on every host; only macOS reads the facts (`macos::netif`).

- Enumeration with `getifaddrs`: index, `ifi_type`, flags, IPv4 and
  link-local IPv6 addresses (the scope macOS embeds in bytes 2-3 is
  cleared).
- **Thunderbolt:** an `IOEthernetInterface` with `AppleThunderboltIPPort`
  among its IOKit providers, or an `IFT_BRIDGE` interface with such a port
  among its members. Members come from `SIOCGDRVSPEC`/`BRDGGIFS`, the call
  `ifconfig` makes; the structures are declared from XNU's open
  `if_bridgevar.h`. A bridge whose members cannot be read is `other` and
  can be bound by name.
- **Wi-Fi:** `SIOCGIFFUNCTIONALTYPE` reports `IFRTYPE_FUNCTIONAL_WIFI_INFRA`.
  **Ethernet:** `IFRTYPE_FUNCTIONAL_WIRED`, not a bridge, not a Thunderbolt
  port. Anything else is `other`.
- **Excluded:** loopback, `utun`, `ipsec`, `awdl`, `llw`, `anpi`, `ap`,
  `vmenet`, `gif`, `stf`, `pktap`, the functional types loopback, AWDL,
  cellular, coprocessor, companion link and management, and system bridges
  (`bridge100` and up) without a Thunderbolt member.
- **Members of a bridge that is a lane interface are never lane
  interfaces themselves**: their link is their bridge's. A Thunderbolt
  port in the Thunderbolt Bridge holds no address; one that does is still
  the bridge's. A member of a bridge that is left out (an excluded or
  system bridge, such as the `bridge100` that bridged virtual machine
  networking builds over en0, which keeps its own addresses) is an
  interface of its own. A lane interface is one that is not such a member
  (`netif::lane_candidates`); it carries a lane only while it has an
  address.
- **Link up:** `IFF_UP`, `IFF_RUNNING`, and `SIOCGIFMEDIA` `IFM_ACTIVE` on
  the interface when it reports media (`bridge0` does), otherwise on any
  Thunderbolt member (else any member).
- **Watcher:** a `PF_SYSTEM`/`SYSPROTO_EVENT` socket filtered to Apple's
  network class, on a thread of its own. It decodes link on/off, attach,
  detach, flags and address events, debounces a burst for 100 ms (signalled
  by 300 ms at the latest), and only signals which interfaces were touched.
  A member port's event counts as its bridge's and forces a redial burst
  there. Lost events (`ENOBUFS`) signal a full re-read. Without the watcher
  the table is read once a second, and it is read once a second anyway while
  a lane is wanted or up. Nothing is read while no lane is wanted.
- No SystemConfiguration, no private framework, no `build.rs` change.

### 3. Offers

Members learn each other's lane endpoints from **offers** on a new
members-only service `lane` v1 over their PeerLink connection, so the relay
never sees interface kinds or addresses.

- An offer is `[version u8 = 1][run_token u64][learned u8][binding str]`
  then up to 8 endpoints, each `[kind u8][interface str][port u16][up u8]`
  with up to 4 link-local IPv6 and 4 IPv4 addresses. An unknown version is
  answered, not read; fields a later version appends are ignored. Interface
  names are bounded BSD names.
- An offer is per recipient: `learned` says whether the sender holds a
  learned Thunderbolt binding for the recipient, and an unwanted member is
  told binding `peerlink` and no endpoints. A member this Mac stops
  wanting (the desk stops, or its entry is removed) and that it has sent
  an offer to is told so once, while PeerLink is up: it stops dialing and
  forgets what it learned with this Mac.
- The sender opens a stream, writes its offer and reads the reply offer on
  the same stream. A Mac sends one when it has a lane endpoint, an explicit
  binding or a learned binding, after its run token changed, or to a member
  that sent it one, and again whenever what it would send changes. A pair
  without lane interfaces exchanges nothing.
- `run_token` is random, drawn at every musterd start and on every
  `--interface` write. On an `--interface` write (`renew_lane_token`) the
  new token is pushed to every desk candidate, whatever the rule above
  says. After a restart nothing is pushed: a peer that holds a learned mark
  for this Mac sends an offer because it holds one, and this Mac's reply
  carries the new token and `learned = false`; a peer without a mark has
  nothing to forget.
- **Unsupported.** An older Muster answers `ACK_OK` for a service it does
  not know and drops the stream. An `ACK_OK` followed by end of stream or a
  reset with no reply, while PeerLink is up, reads as unsupported for 10
  minutes on that PeerLink connection. `ACK_REFUSED` (a vnet-only node, or a
  peer that has not yet seen this Mac join) reads as unsupported for 30 s.

### 4. Dialing

- Both ends dial a member they want, that has offered an endpoint that is
  up, and that has no lane yet, on each of this Mac's lane interfaces whose
  link is up and that both bindings allow.
- A burst after a kick (this Mac's interface came up or was touched, a new
  offer, a lost lane): an attempt every 250 ms for 10 s, then 1, 2 and 4 s
  apart, capped at 4 s, while the interface stays up. The higher device id
  starts each burst 1 s later. Each attempt tries the peer's link-local
  addresses at once, scoped to this Mac's interface, and its IPv4 addresses
  100 ms later; a handshake has 1 s.
- **Blocked.** Quinn drops send errors, so each attempt first sends one
  probe datagram on the lane socket. `EHOSTUNREACH` from an interface that
  is up with an address of the target's family means this system refused
  the send (Local Network privacy): status reads BLOCKED, not unreachable.

### 5. Binding (phase B)

`DeskPolicy.interface` (`muster desk options --interface`) is per Mac:
`auto` (default, not serialised), `thunderbolt`, `wifi`, `ethernet`,
`peerlink` (alias `vnet`), or a BSD name such as `bridge0` or `en7`.

- **Explicit choices are per end.** `thunderbolt`, `wifi`, `ethernet` and a
  BSD name bind only this Mac's lane endpoint and are strict from the first
  moment. The peer accepts the lane on any endpoint its own binding allows.
  There is no mismatch state: when no lane can form, status reads
  unreachable and shows both bindings. No per-peer override in this ADR.
- **`peerlink`** is the PeerLink carrier exactly as today, never strict.
- **`auto` prefers Thunderbolt.** An auto Mac opens endpoints on its
  Thunderbolt interfaces, and on its other lane interfaces only while some
  desk candidate's offer carries an explicit binding.
  - While the pair has not learned and a Thunderbolt-kind lane with that
    peer is up, the desk moves its links onto the lane at the next Home
    (at once if this Mac is Home and has no visitor from that peer). The
    pair learns Thunderbolt when a desk control link completes its Hello
    over that lane. A bare lane handshake never learns.
  - Learned marks live in memory for the musterd run: no store key, no
    counter. They are forgotten on any `--interface` write on either Mac
    and on a musterd restart on either Mac: a Mac drops its mark for P when
    P's offer says `learned = false` with a run token other than the one
    recorded when it learned, or says `peerlink` (P's owner chose PeerLink,
    or P no longer wants this Mac on its desk).
  - Once learned, the pair is strict: without the lane the peer is
    unavailable with `INTERFACE_DOWN` naming the interface, and nothing
    moves to another path.
  - Not learned and no Thunderbolt lane up (no cable, or after a restart
    with the cable out): PeerLink as today; status says, for example,
    "thunderbolt not connected; using direct". When a Thunderbolt lane
    comes up, the move at the next Home above follows.
- The `INTERFACE_DOWN` hint names the owner who can loosen the binding:
  this Mac's (`--interface auto` forgets, `--interface peerlink`) when
  this Mac's binding is explicit, the pair learned, or nothing shown is
  strict; the peer's, with its binding, when the peer's binding is
  explicit, which nothing on this Mac changes.

### 6. Relay

`--relay` keeps its exact meaning on the PeerLink carrier only. The relay
never carries a lane, and a lane counts as direct. The proposed 250 ms
mid-admission `RELAY_PATH` revoke on PeerLink is not adopted. Acceptance A12
splits: A12a pulls the Thunderbolt cable on a learned pair (negative); A12b
is the old relay check under `--interface peerlink` (positive).

### 7. Timings when the bound link goes down (OPEN-U2)

- With a kernel event: debounce 100 ms, the lane closes (`LANE_DOWN`), the
  source goes Home with `INTERRUPTION`/`INTERFACE_DOWN` and the target
  releases everything it injected, about 0.15 s after the pull.
- Without an event: the desk's existing 1 s silence timers end it within
  1.05 s; the 1 s poll and the lane's 3 s idle timeout close the lane.
- Back: the surviving endpoint is dialed at once on the link-up event
  (burst); usable about 0.5 s after the link passes traffic again, within
  5 s in all while the link trains within about 3.5 s. A Thunderbolt Bridge
  with only self-assigned 169.254 addresses and IPv6 off may miss this;
  that is a documented limit.

### 8. Wire and status (phase B)

Field numbers are the next free ones, append only:

- `DeskPolicy.interface = 8` (0450 took 7), `DeskOptions.interface = 4`.
- `DeskPeerStatus.lane = 13`: a `DeskLane` with binding, learned, state,
  interface, kind, remote, peer interface, peer binding, lane RTT and
  `required = 10` (the desk runs only over the lane: an explicit binding at
  either end, or a learned mark; it is the pair's, so a `peerlink` Mac
  whose peer is explicit reads it too), so a client need not derive
  strictness from the two bindings. `DeskLaneState`: unknown 0, up, connecting, down,
  peer down, unreachable, blocked, unsupported, 8 reserved (the mismatch
  state the review dropped), not used 9. `DeskInterfaceKind`: unknown,
  thunderbolt, wifi, ethernet, other.
- `DeskLinkDiagnostics.carrier = 13`, `DeskStatus.interfaces = 10`.
- `INTERFACE_DOWN = 31` in `desk.proto` `Reason` and `muster.proto`
  `DeskReason`; older peers read it as no reason and still see unavailable.

### 9. Phasing

- **Phase A (first commit):** `muster_platform::netif` and
  `macos::netif`; `muster_net::lane` (endpoints, registry, offers, dial
  schedule, probe, events), the lane TLS configs, the `lane` service
  admission and dispatch, `ServiceHandler::accepts_lane`/`handle_lane`
  (default: take nothing), and the Node API (`set_interface_source`,
  `set_lane_wants`, `subscribe_lanes`, `lane`, `lanes_up`, `lane_status`,
  `lane_interfaces`, `open_lane`, `lane_run_token`, `renew_lane_token`).
  musterd installs the macOS interface source with the desk adapter but sets
  no lane wants, so no interface is read and no lane socket opens yet.
- **Phase B (second commit):** the binding rules above (`desk/binding.rs`),
  learned marks, the desk engine's carrier per link and its use of lanes
  (§10), admission's `INTERFACE_DOWN`, the wire fields, CLI text, and the
  desk-and-displays updates (§4.9, §5.5, §6.3, §13).

### 10. Carriers in the desk engine (phase B)

- **Wants.** The engine tells muster-net which Macs it wants lanes to (the
  desk candidates it holds an entry for), this Mac's binding and, per
  peer, whether it learned the pair. It wants nothing once it stops.
- **Every link has a carrier**: PeerLink, or one lane. A link's input and
  clip streams open on its carrier, and the target resets one that comes
  on another carrier (`UNBOUND`), parked or not.
- **Dialing.** A pair that needs nothing but PeerLink dials as before. One
  that prefers or needs a lane dials over it while it is up. A pair that
  needs a lane that is down is not dialed and uses no attempt; a lane
  coming up resets the pair's backoff and dials at once.
- **Refusal.** A control link over PeerLink from a peer this Mac holds an
  entry for, while the pair needs a lane, gets `Refuse{INTERFACE_DOWN}`;
  the dialer keeps the latest attempt's reason for status, until a link
  or a failure of another kind.
- **Lane down.** Every link the lane carried closes. A crossing on it comes
  home with `INTERFACE_DOWN` in its history and its capture recalled
  (`PeerLost`); an admission on it ends and the target releases what it
  injected. Neither counts toward the interruption limit (R87). A link
  whose stream ends with its lane reads the same, whichever this Mac hears
  first: muster-net lists no lane whose connection closed.
- **Moving onto the lane.** This Mac's own link over PeerLink moves onto
  the pair's Thunderbolt lane while neither this Mac's crossing nor a visit
  from that peer is on it; a link to this Mac is the peer's to move.
- **Learning** happens when this Mac's link completes its `Hello` over a
  Thunderbolt lane, or a peer's control link over one is taken, while this
  Mac is `auto`. An `--interface` write is counted; at its next tick the
  engine forgets every mark, tells muster-net it learned nothing, and only
  then renews the run token, so no offer under the new token still says
  `learned`. A peer's offer under another token without `learned` drops
  this Mac's mark for it, and so does one that says `peerlink`.
- **Admission check 2** takes the link's carrier: a pair that needs a lane
  admits an `Enter` only over it (`INTERFACE_DOWN`), and `RELAY_PATH`
  applies to PeerLink only; a lane counts as direct in this Mac's capture
  view too.
- **Status.** A peer this Mac holds an entry for, with no link from this
  Mac, reads unavailable with `INTERFACE_DOWN` first while the pair needs a
  lane that is not up, or while its gate refused this Mac's link for that
  reason. Its `DeskLane` is always filled; a pair that requires a lane
  (`required`, §8) its bindings cannot form reads unreachable, never not
  used. `DeskLinkDiagnostics.carrier` names each link's carrier, and
  `DeskStatus.interfaces` this Mac's lane interfaces as the lane driver
  last read them, none while no lane is wanted: status never reads the
  system.

## Consequences

- A second, small transport lives in muster-net beside PeerLink. It is
  contained (its own sockets, registry and service) and touches no PeerLink
  path, MagicSock, the vnet or the relay.
- A pair without Thunderbolt and without an explicit binding opens no lane
  socket and sends no offer. While the desk wants a lane to a peer (under
  `auto` every desk candidate, since Thunderbolt must be discovered), the
  Mac reads its interfaces once a second and watches kernel network
  events; with no wanted peer it reads nothing. A wanted peer without lane
  interfaces is answered once if it asks.
- New UDP listeners exist only while the desk wants a lane on an admitted
  interface with an address. They admit members only, speak their own ALPN
  and carry only what the desk accepts.
- Learning is sticky only for one run of musterd on both Macs; a restart
  or an `--interface` write forgets it.
- An older peer has no lane service: under `auto` the pair uses PeerLink;
  under an explicit binding the peer is unavailable until it is upgraded.
- A Thunderbolt-only pair with no internet still cannot exchange offers
  after a musterd restart (lane ports change); a sticky lane port is a
  follow-up.
- Local Network privacy applies to lane sends: musterd needs the bundle's
  grant, otherwise status reads BLOCKED.
- Bridge membership uses locally declared XNU structures. If the call ever
  fails, the bridge is bindable by name (`--interface bridge0`).
- `muster desk status` adds the interface choice, this Mac's lane
  interfaces and, under each entry whose pair uses a lane, a lane line; an
  unavailable pair with `INTERFACE_DOWN` gets the `--interface auto` or
  `--interface peerlink` hint. A pair without Thunderbolt prints as before.
- Marks live in the desk engine. A desk service that stops wants no lane,
  so a peer it sent an offer to is told `peerlink` and forgets its mark
  too; removing a Mac from the desk does the same for that pair. Without
  PeerLink at that moment the peer keeps its mark, which keeps the pair
  strict from its side until the lane is back (this Mac then learns
  again) or either owner writes `--interface`.
- The desk still learns a peer's `desk.v1` advert over PeerLink, so a pair
  whose only path is the lane does not link; this is the same limit as the
  offers' above.
- Two fixes to ADR 0428's gate and links come with this change (see
  Verification): an advert without `desk.v1` is trusted for 2 s, not a
  minute, and a control `Hello` from a peer marked incompatible clears the
  mark.

## Verification

### Built and tested (2026-12-10, one Mac, after main was merged in)

ADRs 0449 to 0452 were built and tested together on macOS at the branch
head, with main merged in. The tests listed below as written, not run, ran
in this round, after the two fixes that follow.

- `cargo check --workspace --all-targets`: no warnings.
- `cargo clippy --no-deps --all-targets` on muster-core, muster-proto,
  muster-desk, muster-net, muster-platform, musterd and muster-cli: only
  the lints main already has.
- `cargo fmt --all -- --check`: only the three files main already has.
- Tests passed: muster-core 132, muster-proto 33, muster-desk 202,
  muster-platform 145, muster-net 118, muster-cli 17, the musterd library
  333, musterd's `desk_service` 96 in each of five runs, and musterd's
  other integration tests 39. The ignored tests are the existing device
  and manual ones; none is new.
- The Swift `MusterCore` target builds with the regenerated copy, and
  regenerating the Swift and HarmonyOS copies again changes nothing.
- Not covered here: Linux, Windows, Android and HarmonyOS builds, signed
  builds and device acceptance.

### Fixed in the build round

Two failures in `desk_service` came from the desk gate and links of ADR
0428; the lane tests were the first to start a desk service after its
peer's, or to restart a daemon mid-link.

- `learned_only_after_a_desk_hello_over_the_lane` failed in every run. The
  gate trusted a peer's advert for a minute even when it lacked `desk.v1`,
  so a peer whose desk service started after this Mac first asked was
  refused until the advert expired. An advert without a compatible
  `desk.v1` is now trusted for 2 s (`UNADVERTISED_TTL`); a compatible one
  still for 60 s. Unit test: `unadvertised_desk_is_asked_again_soon`.
- `restart_forgets_the_binding` failed in one run of three. Mac-A dialed
  Mac-B while Mac-B's daemon was stopping, after its desk service stopped
  and before its node closed, and marked Mac-B incompatible for 60 s. When
  Mac-B came back and linked to Mac-A, Mac-A still did not link back. A
  control `Hello` from a peer marked incompatible now clears the mark, and
  this Mac dials it on the next tick. New test:
  `incompatible_peer_that_links_again_is_linked_back`, which times out
  without the change.

### Checked by reading (before the build round)

Phase A and phase B were first checked by reading only, without a
compiler.

### Phase A

- Read against the code: every `Verifier` literal sets `lane`; no
  `ServiceHandler` implementor needs a change (the new methods have
  defaults); the `lane` service is admitted after the
  `vnet_only`/service-host arm, so a vnet-only node or a phone refuses it;
  `enforce_membership` and `shutdown` close lanes after their own locks
  drop, and the lane driver reads the roster before it takes the
  registry's lock; the platform crate does not depend on muster-net (the
  adapter is in musterd).
- Ioctl request numbers were derived from the SDK headers; const
  assertions tie each to the size of the structure it encodes, so a wrong
  layout fails the build.
- Review round (read again, not compiled): `macos::netif`'s Thunderbolt
  class test no longer starts a statement with an `unsafe` block (it
  parsed as a statement followed by a double borrow); a member of a
  bridge that classification leaves out is no longer a member; the member
  filter musterd applies is `netif::lane_candidates`; a second connection
  one end dialed is that end's choice at both ends; lanes to a removed
  member close with code 1 from the driver too; `rustfmt --edition 2024
  --check` passes on every touched file.
- Tests written, not run:
  - `muster_platform::netif`: the classification table on fixtures
    (Thunderbolt ports, bridges with and without Thunderbolt members,
    Wi-Fi, wired, exclusions, `bridge100`); `lane_candidates` drops bridge
    members, even one with an address, and keeps an interface without
    one; en0 stays a Wi-Fi lane interface while a virtual machine's
    `bridge100` holds it as a member; bridge link from media or members,
    embedded scope, the kernel-event decoder (link, address, several
    messages, truncated and foreign messages) and the debounce (a burst, a
    storm at the cap).
  - `macos::netif` (macOS): `BRDGGIFS` record parsing, this Mac's table,
    the watcher starting and stopping.
  - `lane::offer`, `lane::schedule` and the registry (`lane/tests.rs`):
    offer round trip, versions and bounds; the 250 ms burst then 1/2/4 s,
    the higher id's delay, fe80 first with the local scope then IPv4;
    bindings, endpoints per binding, offers per recipient, interface
    changes kicking dials (a member's flap is its bridge's), status reasons,
    the unsupported verdict on `ACK_OK` then EOF or reset; `settle` for a
    second connection (a simultaneous dial keeps the lower id's at both
    ends in either arrival order, this end's two keep the first, the
    peer's two await its choice, past the window a newcomer replaces); a
    new run token owed to every wanted member and carried by their
    offers; `retain_members` forgetting a removed member's offer.
  - `tls.rs`: the lane verifier with an invite open refuses a non-member
    client and a dial pinned to a non-member, where PeerLink's admits both.
  - `lane::socket` (macOS): a socket bound to `lo0` reaches `::1` and
    v4-mapped `127.0.0.1`; a v4-mapped send from it to an address another
    interface routes fails and is reported (this one decides one endpoint
    or two; it is skipped on a host with no route to the address).
  - `tests/lanes.rs` (loopback, fake source): a lane forms beside PeerLink
    and neither replaces the other; it refuses PeerLink's services and what
    the handler does not take; one lane is left each way past the settle
    window; a forced Down closes the lane within 100 ms and the peer hears
    of it; a member's dial to the down interface's port gets no handshake;
    the lane is back within 500 ms of Up on the same port; a removed
    member's lane closes and the peer reads code 1; non-members (also with
    an invite open) and PeerLink's ALPN are refused in the TLS handshake,
    not closed after it; of two connections one member dialed, the
    accepting end keeps the first until the dialer closes it, then takes
    the second; a vnet-only peer reads unsupported.
  - Not covered by a test: two real nodes dialing each other at the same
    moment (the higher id's 1 s delay makes it rare on loopback); `settle`
    covers the rule, not the timing.
- Pending a device (A12a and the macOS-only tests): the ioctl and IOKit
  facts on real hardware, whether `IPV6_BOUND_IF` pins v4-mapped sends,
  whether the binding filters inbound traffic on a wildcard bind, the errno
  while `bridge0` is down, which kernel events a cable pull raises, whether
  `bridge0` keeps its addresses, the link training time, and Local Network
  privacy for lane sends.

### Phase B

- Read against the code: every admission `Facts` literal sets
  `lane_required` and `on_lane`; every `DeskOptions` literal sets
  `interface` or takes the default; every `Event::Inbound` and
  `Event::LinkUp` carries its carrier and every `Failure::Refused` its
  reason; `Reason::ALL` holds 32 and the wire test's name check reads
  `INTERFACE_DOWN` from `desk.proto`; no match on `Reason` lists every
  variant (none names `INCOMPATIBLE` outside `ALL`), so the new one needs
  no other arm; no Swift or ArkTS code outside the generated files reads
  the changed messages; the engine takes the roster lock before the
  policy lock, as elsewhere, and holds neither while it reads the binding.
- Generated code: Swift with protoc-gen-swift 1.38.1 and the HarmonyOS
  `muster.js`/`muster.d.ts` were regenerated from the changed
  `muster.proto`.
- `rustfmt --edition 2024 --check` passes on every touched Rust file.
- Tests written, not run:
  - `muster-desk` admission: the check order with `INTERFACE_DOWN` second;
    a pair bound to a lane admits only over it, and `RELAY_PATH` does not
    apply on a lane.
  - `musterd::desk::binding`: the binding table (`need`), learning only
    under `auto` over Thunderbolt, unreachable instead of not used for a
    strict pair, marks following the peer's run token, forgetting.
  - `musterd::desk` unit tests: `set_options.interface` checked before any
    write, stored canonically (`vnet` as `peerlink`, `auto` as nothing),
    shown in `DeskPolicy.interface`, and every write counted.
  - `muster-core` policy: `interface` absent by default, stored and read
    back, and an `auto` stored by hand read as the default.
  - `tests/desk_service.rs` (loopback, a fake interface table per Mac):
    links move onto the lane and both Macs learn; the lane going down under
    a crossing sends the source home with `INTERFACE_DOWN` and its capture
    recalled, the target releases everything, both record it, sharing stays
    on, both read `INTERFACE_DOWN` and nothing moves to PeerLink, and the
    pair is back on the lane and crossing after the link returns; a lane
    without a desk `Hello` teaches nothing; an `--interface` write on one
    Mac forgets on both, so a later lane loss falls back to PeerLink; a
    restart of one Mac forgets on both; an explicit binding is strict at
    both ends and shows both bindings until `--interface peerlink`; a pair
    with Wi-Fi only opens no lane port, forms no lane and stays on
    PeerLink.
  - `muster-cli`: `--interface` parsing; the lane line up, down,
    unreachable, connecting, peer down, blocked and unsupported, and
    `auto` without a Thunderbolt lane naming its PeerLink path; the
    `INTERFACE_DOWN` hint for each owner; the interfaces line.
  - Not covered by a desk test: an older peer reading unsupported (the
    binding table covers `auto` against it; `tests/lanes.rs` covers the
    verdict).
- Review round (read again, not compiled):
  - Status no longer reads the interface table: `Lanes::interfaces`
    lists what the driver last read and nothing while no lane is wanted,
    so a status watch on a Mac whose desk wants no lane reads nothing.
  - A member this Mac stops wanting is told `peerlink` with no endpoints
    once; a lane closed with code 3 reads `DownCause::Unwanted`, is not
    redialed until the peer offers anew or dials, and reads peer down; a
    peer's offer saying `peerlink` drops this Mac's mark. Before, the side
    still wanting the lane redialed it in bursts that the other side
    closed at once, and a learned mark kept reading `INTERFACE_DOWN`.
  - The dialer's kept refusal is the latest attempt's: a failure of
    another kind clears it, so `INTERFACE_DOWN` from an old refusal no
    longer outlives it.
  - `DeskLane.required` is the pair's (`binding::required`): a `peerlink`
    Mac whose peer is explicit reads required and unreachable, and the
    `INTERFACE_DOWN` hint names the owner who can loosen the binding.
  - `desk-and-displays` §4 lists `INTERFACE_DOWN = 31`; `menu-bar-ui`
    §4.4 says whose binding to change.
  - `rustfmt --edition 2024 --check` passes on every touched Rust file.
  - Tests written, not run: `lane/tests.rs` (the offer to an unwanted
    member says `peerlink`; a turned-away peer reads peer down until it
    offers; interfaces come only from the driver's reads, never the
    source); `tests/lanes.rs` (`an_unwanted_lane_is_not_dialed_again`:
    no Up within 2 s of the close, the lane back once wanted again);
    `binding` (`required` is the pair's; a `peerlink` offer forgets);
    `service` (`first_refusal` reads `INTERFACE_DOWN`, an unknown code
    and a non-`Refuse` frame); `tests/desk_service.rs`
    (`streams_follow_their_links_carrier`: a copy crosses over the lane,
    input and clip streams over PeerLink that name the lane link are
    reset as unbound, live and parked, and a control link over PeerLink
    gets `Refuse{INTERFACE_DOWN}`;
    `a_refusal_for_the_interface_shows_until_another_failure`: the
    dialer reads the refusal as `INTERFACE_DOWN`, not incompatible, and
    an unanswered attempt ends it;
    `taken_off_the_peers_desk_the_pair_forgets_its_lane`; the lane-down
    test now waits for the link's diagnostics before reading its carrier
    and asserts Home within 1 s of the pull and a usable desk within 2 s
    of the link's return); `muster-cli` (the lane line states and hints
    above).
- Deviations from the design above, by review: `DeskLane.required` is
  added; `DeskLaneState` 8 is reserved for the dropped mismatch state; a
  refusal's reason shows in status only for `INTERFACE_DOWN`, so
  `NOT_MEMBER` status is unchanged; the run token is renewed by the engine
  after it forgot its marks rather than at the write itself.
- Pending a device: A12a and A12b (desk-and-displays §13); the time from a
  cable pull to Home, and from the link's return to a usable desk; that a
  learned pair stays off Wi-Fi after the pull; the move onto the lane at
  the next Home on a pair that was linked before the cable went in.
