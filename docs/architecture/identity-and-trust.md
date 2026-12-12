# Identity and Trust

Part of the [Muster architecture](../ARCHITECTURE.md). Section numbers are shared across all parts, so a reference such as §3.6.2 means the same section wherever it appears.

## 3.4 Identity and Trust: One Model

**Keys** (all nonexportable hardware P-256):

| Key | Purpose | Platform implementation |
|---|---|---|
| Device Key | Mutual QUIC / TLS handshake authentication; admin roster-entry signing; directly used as the phone SSH client key (`ecdsa-sha2-nistp256`, decided) | SEP / StrongBox (fallback to TEE) / HUKS / TPM (Windows: NCrypt platform provider; Linux: a TPM 2.0 owner-hierarchy primary key, no software fallback, [ADR 0404](../adr/0404-linux-controlled-only-with-tpm.md)) |
| Presence Key (optional, one per device) | Biometric ACL; signs high-risk operation intents: locked control, adding/removing members | As above, with `.biometryCurrentSet` / `setUserAuthenticationRequired` |
| Storage Key | ECIES wrapping of the local database DEK (reusing the existing sealbox approach) | SEP key agreement / Keystore |

`DeviceId = SHA-256(SPKI)`; display uses a short base32 fingerprint (reusing `enroll.Fingerprint`).

Presence Key signatures replace `LAContext` booleans. Targets verify cryptographic proof rather than platform-supplied `authenticated=true`. This implements AGENTS.md's prohibition on substituting native authentication booleans.

**Network = signed membership roster (Roster)**

```
NetworkId = SHA-256(Genesis entry)

Entry {
  network_id, parents: [EntryHash], lamport: u64,
  body: Genesis{name, vnet_cidr, creator: DeviceRecord}
      | Add{DeviceRecord}
      | Update{device_id, name?, role?, scopes?}
      | Remove{device_id}
      | NetworkAccess{Basic | Advanced}
  signer: DeviceId, sig: ECDSA-P256(domain="MUSTER-ROSTER-V1", canonical(entry))
}
DeviceRecord { device_id, spki, presence_spki?, name, kind: desktop|phone|server,
               role: admin|member, vip: IPv4?, scopes: Set<Scope> }
```

Roster rules:

- **The entry set only grows (2P-set)**. Roster state is a deterministic fold of valid entries:
  - Remove wins permanently; rejoining requires a new key;
  - Update selects the maximum `(lamport, hash)`;
  - An entry is valid only if its signer is an admin in its causal past;
  - Entries signed by a removed admin are invalid unless they are in the Remove entry's causal past, preventing stolen admin keys from backfilling entries.
- **Virtual addresses**: Genesis defines `vnet_cidr`, default `192.168.13.0/24`. An admin can sign `Readdress` for an existing network, atomically updating the subnet and all desktop/server addresses while preserving network identity, member keys, roles, and permissions. Restart desktop daemons afterward to apply the interface. The admin signing Add assigns desktop/server `vip`; phones have no vnet and an empty `vip`. If two admins concurrently assign the same address, the lower entry hash wins, and a subsequent Update readdresses the other device.
  - This eliminates manually maintained mappings in each machine's `agent.yaml`.
- **No expiry or renewal**, so creator unavailability affects no one (R2).
- **Administrator roles** (ADR 0467). Genesis makes the creator an administrator. The paired mode permits one phone and one desktop with equal authority. Both can sign roster updates independently. Changing the first role on an older network requires every paired device to support the rule. An administrator must remain after removal or demotion. Servers stay controlled only.
- **Distribution**:
  - Exchange roster heads on every PeerLink establishment and fetch missing entries;
  - Any member can upload entries to the Relay mailbox (key = NetworkId), fetched on cold start;
  - Relay may withhold entries (DoS), but cannot forge them.
- **Revocation**: On Remove, immediately close all links, service streams, and forwarding streams for that device and clear its vnet connection-tracking entries. For inbound connections, synchronize with the Relay mailbox first if the roster was last synchronized more than N seconds ago.

Desktop Presence may also be approved after pairing using an admin-signed
binding anchored to an empty DeviceUpdate epoch. This retains the v1 roster
wire format and existing identity/address; targets verify the binding against
the accepted epoch in Shared Rust. See [ADR 0006](../adr/0006-desktop-presence-and-console-routing.md)
and [Presence enrollment](../PRESENCE_ENROLLMENT.md).

**Scopes** (roster member-level permissions: what this device may do to other devices as an accessor; since 2026-09-29 admins configure each device under Chats / Agents / Terminals):

| Module | Scope | Capability |
|---|---|---|
| Chats | `chats` | Device-level switch; when off, all providers below are ineffective, but selected providers remain stored |
| | `chats:<provider>` | Ordinary desktop-App chats (`chatgpt`, `claude`, not their coding Agents). Service not yet implemented; authorization comes first |
| Agents | `agents` | Device-level switch, as above |
| | `agents:<provider>` | Agent sessions for that provider: viewing, preview, files, git, sending, approval, interruption (`codex`, `claude`, `deepseek`, `orca-ide`) |
| | `locked.control` | Device-level switch for control while locked; requires **both** target-local policy and a Presence signature. Also covers locked Chrome operations and cover |
| Terminals | `terminals` | Device-level switch: view/input all terminal sessions, create, close, resize |
| Other | `browser.view` / `browser.control` | Read/control Chrome pages |
| | `net:<proto>/<port>` | Target ports accessible to the member, e.g. `net:tcp/22` (SSH), `net:tcp/5900` (VNC / Screen Sharing), `net:*` (all). **Desktop vnet filtering and phone forwarding streams share this permission** |
| | `network.admin` | Legacy scope. Membership management requires the signed administrator role. |

- Providers are stored as text (`[a-z0-9-]{1,32}`). Unknown providers still parse and sort consistently, but match no sessions; adding providers does not require upgrading the whole network first.
- Agent requests are evaluated against their session's provider; lists and full push updates are provider-filtered, and narrowed authorization ends existing push streams on the next event. Locked Use continuously checks the provider during challenge and execution.
- Legacy scopes `agent.view`, `agent.control`, `terminal.view`, and `terminal.control` remain parseable and retain their original all-provider meaning, but are no longer offered. Management lists them as "Earlier grants" and can remove them when saving new settings.
- `muster-app-core` projects groups, labels, summaries, and enrollment defaults (all three modules and providers on; locked control and other items off) into `AccessView`; platforms only render it.

**Target-local policy** (local configuration, not part of the network):

- Services offered locally;
- An explicit Network service offer and, in Advanced, the open-port list. Earlier port-only configurations remain in force until the device adopts this setting.
- Receiver-owned service grants for Agents, Terminals and Network. A receiver can allow all paired devices or assign devices to a whole service or supported selectors. The agent selectors are providers, and terminal selectors are view and control. Network selectors are protocol and port in Advanced. A member's active membership is required everywhere. Agents and Terminals fall back to the older roster grants until configured locally. Network also requires the signed member grant.
- Whether locked control is permitted;
- AX-controllable App allowlist: Codex and Claude by default; any other app only after its independent profile and identity verification are complete.

**Operator terminology.** Admin is a desktop or phone with the signed admin
role. Standard is a desktop or phone with the member role. Server is a
controlled-only server with the member role. Standard is a display term.
The wire format retains separate device kind and role. Administration
covers membership and grants. Device services also require their own
permissions and the target's local policy.

**Controlled-only devices.** A `server` record is a Linux machine, which is
controlled only ([ADR 0404](../adr/0404-linux-controlled-only-with-tpm.md)):
it offers its services to members that hold a grant for it and never acts on
another device. Every target refuses it as a subject in `authorize` below and
in every member-level request; it joins with no scopes; it never counts as an
admin in the fold, so nothing it signs enters the roster; it cannot create a
network. The kind is fixed by the admin-signed `Add`, and no `Update` changes
it. A server may reply to inbound service flows and echo requests but cannot
initiate virtual network traffic ([ADR 0471](../adr/0471-reply-only-servers.md)).

One authorization function is used by service streams, forwarding streams, and vnet packet filtering:

```
allowed = roster.active(subject)
        && !subject.kind.controlled_only()           // Linux serves, never acts
        && effective_grant(subject, permission)     // signed member grant or receiver-owned service rule
        && local_policy.offers(permission, target_state)
        && (!permission.high_risk || presence_proof.verify(subject, op))
```

Network Basic is the default and grants `net:*` as a single switch. Advanced
can grant protocol and port selectors. An explicit mode is admin-signed and
requires every active member to support the entry encoding. A legacy roster
with only coarse effective grants projects Basic without a new-format entry.
See [ADR 0284](../adr/0284-basic-network-and-device-service-access.md).

`net:` authorization establishes only which device is connecting and whether it can reach that port. Application authentication, such as SSH keys and VNC passwords, still applies normally.

**Pairing**:

- **QR (primary)**: An admin displays `{network_id, admin_device_id, admin_spki, relay_url, invite_secret(128bit), expiry}`.
  1. The new device generates hardware keys, connects to the admin through Relay, and pins the peer using `admin_spki` from the QR.
  2. It proves possession of the invitation with `HMAC(invite_secret, TLS exporter)`.
  3. The admin UI shows Add 'xxx's iPhone' (phone), permissions: … (also assigned virtual IP for desktops); the user confirms with the Presence Key, then signs Add.
  4. The new device receives the complete roster; pairing finishes.
  
  The camera is itself a trusted out-of-band channel; **no SAS comparison is needed**.
- **No camera (desktop-to-desktop)**: Six-digit short code + PAKE (CPace / SPAKE2), also without SAS.

**Concepts entirely replaced by this model**:

- owner authority / owner registration / owner directory；
- GrantV2 / grant revocation；
- federation / authority orchestrator / authority pairing issuance；
- activation / freshness / sealed head / runtime readiness / protected state；
- first pair bootstrap / consumer enrollment / member enrollment / member listener bootstrap；
- device network distribution / enrollment / management / mobile join；
- network certificate / remote certificate (checkpoint, consumer, exchange, owner driver) / short certificate / TLS identity lifecycle / TLS broker;
- interaction binding ledger (replaced by operation ledger + Presence signatures);
- Go SPKI ledger and vnet mappings in `agent.yaml`;
- Single-network guard (one roster per device; simultaneous owner and consumer does not exist conceptually).
