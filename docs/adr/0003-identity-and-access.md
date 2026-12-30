# ADR 0003: Identity, membership and access

- Date: 2026-12-18
- Status: Accepted
- Domain: identity-access
- Fact document: [architecture/identity-and-trust.md](../architecture/identity-and-trust.md)
- Related: [ADR 0002](0002-network.md) (links, forwarded calls and the
  vnet filter), [ADR 0004](0004-locked-use.md) (Locked Use authorization and
  console routing), [ADR 0015](0015-terminals.md) (terminal grants and the
  Linux shell account), [ADR 0017](0017-desk-and-displays.md) (desk lock
  following), [ADR 0019](0019-windows-app.md) (the Windows app and its
  services), [ADR 0022](0022-diagnostics.md) (send failure reports)

## Context

Every Muster device holds a non-exportable hardware P-256 Device Key. A
network is a signed, grow-only roster of devices; administrators sign its
entries, and every target folds the roster itself. One authorization function
in `muster_core::policy` decides service streams, forwarding streams, new
vnet flows and SSH logins: an active member, not controlled only, holding a
signed member grant or a receiver-owned service rule, on a target whose local
policy offers the service, with a Presence proof for network administration.

The forces: administrators need to fix names and re-admit a device they
removed, without weakening revocation; a desktop needs a user-presence key
that older peers can still learn about; device owners need to choose who
uses their services; Linux machines must join only with a TPM and must never
act on other devices; a Windows node must keep its identity across logout;
SSH logins must follow current grants; and the roster must stay small on
every forwarded call.

This record consolidates the archived records listed under "Records it
replaces". The fact document describes the current state; this record holds
the decisions in force and why.

## Decision

GatewayOptions and GatewayCliCreate use the requested native provider's
Agent control permission. A remote selection additionally requires the
owner's route opt-in. Discovery grants no access to keys or endpoints.
Check session control, membership and current provider policy on use.

### 1. Roster membership and administrators

- A removed device may rejoin through a fresh `Add` signed by an active
  admin causally after the `Remove`. Only a currently active member cannot be
  added twice. The re-add replaces the tombstone (name, kind, scopes, role,
  key), clears `removed` and resets `presence_epoch`, so no Presence binding
  from before the removal revives. A re-added desktop or server gets its
  previous `vip`. (was 0218)
- The removed-admin rule keeps one exception: an entry signed by X survives
  `Remove(X)` only when an accepted re-add of X descends from that Remove
  and precedes the entry. Entries X signed before the Remove, including
  concurrent forks, stay invalid, so a stolen key still cannot backfill. The
  pairing approval dialog stays the explicit human act for a rejoin.
  (was 0218)
- A network has one or two administrators: at most one phone and one
  desktop, with equal authority; servers never hold the role. The first
  role change issued by an updated daemon activates this rule in the same
  signed entry, after probing every active member for decoder support. Older
  histories stay verifiable; a legacy network with extra administrators
  demotes them before activation. Shared Rust enforces the rule on issuance,
  validation and replay, resolves concurrent claims in canonical topological
  order and suppresses conflicting changes as a whole. No change removes or
  demotes the last administrator, and a scope alone never grants roster
  management. (was 0467)
- An administrator renames a member with a signed roster update that carries
  only the trimmed display name, addressed by the member's stable ID. Empty,
  overlong and control-character names are refused. The signed name is the
  device's name everywhere; virtual address, role, grants and pairing
  identity do not depend on it. (was 0214)

### 2. Desktop Presence enrollment

- The desktop shell creates its hardware Presence key and registers only the
  public candidate with its same-user daemon. Registration grants nothing.
  An administrator explicitly fetches the candidate from the authenticated
  member and approves it, and may grant `locked.control` in the same
  operation. (was 0006)
- Approval is an admin-signed binding to network, member, key and an
  authorization epoch. The epoch is an empty, existing-format
  `DeviceUpdate`, so older clients still decode every membership and
  revocation entry and the signed `Add`/`Genesis` records stay unchanged.
  Targets verify the binding in `muster-core` against the current accepted
  epoch and store it as signed public metadata. Re-enrollment and revocation
  advance the epoch; stale, foreign, tampered and removed-member bindings
  authorize nothing. Ordinary name, role and scope updates keep the epoch.
  (was 0006)
- A forwarding daemon attaches its enrollment (the binding and the roster
  evidence) only to calls that carry a presence proof. A target compares an
  attached binding with the one it has installed before it decodes any
  roster entry, and a match ends the import. (was 0519)
- Presence proofs gate network administration only: joining, approving a
  joiner, changing roles or scopes, and enrolling or revoking a Presence
  key. Locked Use needs `locked.control`, the matching service grant and
  the target's local policy, but no Presence proof; it and console routing
  (live owner, locked console, unlocked console) belong to
  [ADR 0004](0004-locked-use.md). The enrolled key still identifies a
  desktop for that routing. (was 0006; Presence gating of Locked Use was
  removed by records now in [ADR 0004](0004-locked-use.md))
- The experimental GPUI administrator view offers enrollment only when
  AppCore supplies the member's enrollment field. Review the fingerprint
  and the exact operation before submitting it. Enrollment with a locked
  control grant is a distinct choice.
- For the standalone GPUI viewer, opening This device reads only
  the local daemon's candidate and enrollment. Registration is explicit.
  Check for a missing candidate before asking the OS to create a key
  and again before publishing its public point. Stop on a different
  registered candidate. Use only the local DevicePresence
  `register_if_absent` field. A configured key counts as present. The
  store inserts the initial row atomically and returns the current
  candidate. Compare that point before reporting success. Require
  advertised support and leave the legacy replacement field empty
  so older daemons see only a read. Reject mixed requests. Existing
  clients can still explicitly replace a candidate through the old field.
  Derive the returned public point and approval from a single candidate read.
- A provisioned GPUI Mac app may use the installed client's Presence item
  in the same team's exact Muster access group. Require the separate
  viewer identifier, Developer ID application signature and absence of
  debugging and library-validation exceptions. Never create or load the
  daemon device key. Ad-hoc builds can only inspect enrollment. Windows
  uses the existing protected TPM key and the prompt rules in §5.
- Show the reason before any signing request and require explicit
  confirmation. Limit the review and hardware operation together to
  30 seconds. Shared Rust accepts only canonical administration and
  browser RPCs, verifies the signature against the approved point and
  checks enrollment again after the prompt. Hiding or disconnecting
  cancels the pending review. Never reuse the local Locked Use check
  or retry a failed signature. The target still checks the proof and
  its current roster for every call.

### 3. Network and device service access

- Network Basic is the default mode: the member grant is the signed `net:*`
  scope, and the receiving device chooses whether it offers the Network
  service. Advanced grants protocol and port scopes, and the receiving
  device can narrow access by the same selectors. A mode change keeps stored
  detailed rules and every unrelated grant. (was 0284)
- An explicit mode is an admin-signed roster entry. Before authoring one,
  the daemon asks every current member, phones included, for support through
  the authenticated compatibility service, writes the entry durably before
  broadcast and checks the roster again before publication. A pairing stream
  advertises support before an explicit-mode network can approve it. A
  legacy roster without a mode projects Advanced when a member has effective
  port-specific grants and Basic otherwise. (was 0284)
- A new membership approval in the app preselects all registered desktop
  and native CLI Agents. The administrator can narrow the selection before
  signing. Existing signed scopes and receiver rules keep their meaning.
  Desktop control also requires the app's bundle in the local policy,
  even on an unlocked host. This defaults to all registered desktop apps.
  Disabling control leaves separately authorized history reads available.
- In GPUI, separate the network mode review from the local application
  list. Submit the unchanged local policy for AppCore to merge with its
  application draft. A changed policy, application draft or loss of the
  relevant capability invalidates the corresponding review.
- For incoming services, AppCore owns a single-service draft on the local
  Access page. Bind its confirmation to a revision, receiver, network,
  paired identities, access mode and writable policy. A shell supplies
  individual edits and a confirmation. It cannot name a destination for
  this operation. Retain detailed selectors in Basic. Clearing stored
  host ports is a separate, reviewed choice. Only a Desktop edit sets
  `manages_desktop` (see [ADR 0016](0016-remote-desktop.md)).
- Re-read the local policy before sending a reviewed change. The optional
  `PolicySetRequest.expected` carries the same writable projection. Compare
  under the daemon's policy write lock before applying the change. Desk is
  independently managed and excluded from the comparison. Older callers
  omit the guard. Older daemons ignore it, leaving a race between the
  preflight read and the write. Admission stays local-owner only.
- A controller can request gateway availability, checked draft translation,
  Chinese display translation, speech recognition or speech synthesis on
  the host with Agent control for the named Codex or Claude provider
  (desktop or CLI). Each call checks the current grant. These operations
  do not write the console or admit a send. Reading, replacing and
  clearing gateway settings stay local. See [ADR 0010](0010-conversation-view.md#5a-gateway-routes-and-bilingual-translation).
- Each receiving device stores its own incoming rules locally, by stable
  member ID: Agents by provider, Terminals by view or control, Network as a
  whole or, in Advanced, by protocol and port. Each service can be off, open
  to all paired members or open to assigned members. Configured rules decide
  Agents and Terminals; Network also needs the signed grant. Unconfigured
  policies keep the older roster grants and open-port behavior. Only a local
  owner endpoint changes the policy; remote admins cannot. The vnet filter
  and the forwarding service use the same Rust decision, and existing
  inbound flows are rechecked after a policy change. (was 0284)
- SSH logins with a device key go through OpenSSH `AuthorizedKeysCommand`.
  At each authentication the CLI asks the target daemon over its owner-only
  socket about the offered key; the daemon applies `authorize_port` for TCP
  22, the same decision as forwarding and vnet. A stopped daemon or a
  refusal yields no key. Network permission holds while the console is
  locked. The old generated key file is retired. (was 0388)

### 4. Controlled-only Linux servers

- `DeviceKind::Server` is the Linux kind, and
  `DeviceKind::controlled_only()` names the rule. `authorize` denies every
  permission to a controlled-only subject before scopes or receiver rules
  are read, and `musterd` refuses every remote request from one, including
  member-level requests that need no scope. (was 0404)
- The roster fold never counts a server as an administrator, so nothing it
  signs is valid. `Author` refuses a genesis by a server, adds it with role
  member and no scopes, and refuses an update that would make it an admin or
  give it scopes. The kind comes from the admin-signed `Add` and no update
  changes it. Approving a Linux join drops any offered scopes, and the apps
  offer no access editor for a server. (was 0404)
- A release `musterd` on Linux fixes its kind to `server`, refuses another
  kind, a join as another kind, and creating a network. (was 0404)
- The Linux Device Key is a TPM primary ECC P-256 signing key in the owner
  hierarchy, derived from a fixed template on every start, so no key blob is
  stored (`muster-linux-tpm`, three hand-encoded commands, no TSS library).
  The store records the key's device ID; a different key, a software-key
  store or a missing `/dev/tpmrm0` stops the daemon. The owner hierarchy
  must have an empty authorization value. (was 0404)
- The Linux service starts at boot without a login session, with the vnet
  on by default. It runs as a named local account with a private state
  directory, receives the TPM resource manager as one systemd `OpenFile`
  descriptor (validated and close-on-exec), keeps only `CAP_NET_ADMIN` and
  clears ambient capabilities at startup. Only the daemon UID may call its
  local RPC; peer credentials are checked before a request is read. Remote
  RPC is still authorized by the signed roster. (was 0474)
- Test builds restore a software key and any kind only through the
  `linux-soft-key` and `linux-test-device` features; no release build
  enables them. (was 0404)

### 5. Windows device identity and owner

- `muster-vnet --verify-existing-device <full-device-id>` opens the existing
  TPM key silently, compares the whole public-key ID, and signs and verifies
  a fresh domain-specific challenge before it opens any store or lock. A
  provider that needs interaction is a failure. (was 0316)
- `--resume-existing-device <full-device-id>` (in `muster-vnet` and in
  `musterd`) takes the exclusive ownership lock, opens the existing key and
  matches its full ID, opens the existing database without the create flag,
  and requires an active roster record with a virtual address before it
  contacts the relay. It never provisions a key or a store. (was 0317, 0318)
- The target design is one full daemon per enrolled account, started in an
  independent background logon with an ordinary token, owning the TPM key,
  roster, grants, QUIC and the local RPC listener. The GUI attaches over the
  per-account IPC; the network helper (Wintun) and the Remote host run as
  separate SCM services with narrow operations, and each checks the pipe
  peer. The installer still starts the daemon interactively until the
  background path passes device acceptance. (was 0318)
- Test builds sign with a software key in each test's own store
  (`windows-soft-key`, enabled only by dev-dependencies) instead of the
  signed-in user's TPM key. They neither take nor wait for the ownership
  lock, except when resuming, and refuse to open the installed account
  profile.
- A Windows Presence request first shows an owned, top-right prompt with
  the operation's reason and needs an explicit Continue; unanswered
  requests expire. The provider interaction runs in a dedicated,
  time-limited process. Keys stay in the Microsoft Platform Crypto Provider,
  and only a candidate or signature for the matching, unexpired request
  comes back. (was 0364)

### 6. Device controls in the apps

- The apps keep the full device list and the signed administrator rename in
  device details; the Mac menu bar no longer repeats the roster. A host with
  no agent installed shows a quiet empty state. (was 0498, 0214)

## Alternatives

- Keeping removal permanent with an in-app identity reset, or a dedicated
  `Rejoin` body, adds secure-deletion work or a wire type for no behavioral
  difference; editing roster rows forks the network. (was 0218)
- Limiting administrators only in the picker leaves direct RPC open;
  resetting the roster breaks identities. (was 0467)
- A client-local alias gives peers different names; re-enrollment disrupts
  membership. (was 0214, 0498)
- A new roster body kind for Presence would stop older phones from learning
  removals; trusting a native boolean or a device signature removes the
  user-presence proof. Caching the export, a pull-on-miss message, or once
  per link do not remove the per-call roster cost. (was 0006, 0519)
- Applying a wildcard to every port policy at upgrade exposes closed
  listeners; deciding entry support by build version is unsafe on mixed
  rosters; a UI-only setting disagrees with packet and RPC checks.
  (was 0284)
- A regenerated key file leaves a window after revocation; binding a key to
  a source address does not express device policy. (was 0388)
- A new `linux` kind is malformed to older peers; refusing outbound use only
  inside the Linux daemon is bypassed by a modified binary; a TSS library, a
  persisted key blob, TPM attestation to the admin and a software fallback
  were not taken. Attestation remains a possible follow-up. (was 0404)
- A group-writable socket admits other users; adding the account to the TPM
  group grants access outside the service; a root daemon that impersonates
  users splits local ownership. (was 0474)
- A second network-only node cannot serve desktop RPC; per-service keys
  compete; an administrative token would give remote operations its
  privileges. A timer around a background signing call leaves the native
  prompt outstanding. (was 0317, 0318, 0364)

## Consequences

- Removal is reversible by an explicit admin act. A device removed because
  it was lost or compromised should not be re-added casually: the approval
  dialog re-grants access to whoever holds its hardware key, and it shows the
  returning device's name and fingerprint. (was 0218)
- Every member needs the new decoder before the first administrator
  transition. Afterward either administrator can act while the other is
  offline. A solo administrator promotes a device of the other class before
  handing off its own seat. (was 0467)
- An explicit network mode needs a compatible, connected roster: an offline
  member blocks it. Basic covers TCP and UDP; application authentication
  (SSH keys, VNC passwords) still applies. Phones still use TCP forwarding.
  (was 0284)
- OpenSSH needs a trusted CLI and an `sshd` configuration for the intended
  account; duplicate Muster keys in other trust sources must be removed. A
  target enforces revocation from the moment its own roster or policy
  reflects it. See [OPENSSH.md](../OPENSSH.md). (was 0388)
- A Linux machine is managed from Mac, Windows or phone members, and a
  network must be created on one of those. Update every admin device before
  pairing a Linux device: older peers fold a server with scopes differently.
  Clearing the TPM owner hierarchy makes the machine a new device. The
  packaged unit needs systemd with `OpenFile` and a TPM; changing the
  service account is an explicit state migration. (was 0404, 0474)
- The macOS app must carry a Developer ID provisioning profile with the
  exact application identifier and keychain access group, or the Presence
  key cannot be created (`keychain error -34018`); a packaging guard checks
  this. See [PRESENCE_ENROLLMENT.md](../PRESENCE_ENROLLMENT.md). (was 0006)
- An idle forwarded call no longer carries the roster. A target that never
  installed the sender's binding learns it on the first call with a presence
  proof. (was 0519)
- Parts of the device controls record belong to other domains: following a
  shared Mac's lock to [ADR 0017](0017-desk-and-displays.md), and bounded
  automatic send failure reports to [ADR 0022](0022-diagnostics.md).
  (was 0498)

## Verification

- `muster-core` roster tests: `genesis_add_update_remove`,
  `readd_does_not_revive_pre_remove_entries`,
  `concurrent_admins_and_stolen_key_backfill`,
  `paired_roles_are_equal_bounded_and_replayable`,
  `controlled_only_device_never_holds_authority`; policy test
  `controlled_only_subject_is_always_refused`; property test
  `removal_is_permanent_and_non_admins_cannot_author`
  (`muster-core/tests/properties.rs`; a non-admin cannot re-add, an active
  admin can).
- `musterd/src/presence/tests.rs`:
  `conditional_registration_preserves_the_first_or_configured_candidate`,
  `registration_approval_signed_proxy_persistence_and_revocation`.
  `musterd/tests/pair.rs`:
  `readdress_and_rename_preserve_pairing_and_persist_on_both_peers`,
  `create_invite_join_approve_call_and_remove`. `musterd/tests/access.rs`
  covers receiver-owned grants by provider and their withdrawal from open
  watches. `musterd/tests/windows_resume.rs` covers resume argument and
  state refusals.
- `muster-rpc`: `only_a_call_with_a_presence_proof_carries_the_enrollment`.
- `musterd/src/authorized_keys.rs`:
  `locked_target_checks_current_policy_for_each_login`,
  `retires_only_a_managed_export_and_can_restart`.
- `muster-linux-tpm` unit tests (command encoding, public points, signature
  padding and low-S, response codes); the TPM simulator run with
  `MUSTER_TPM_DEVICE=1`; `src/muster/scripts/vnet-netns-test.sh` runs a
  Linux server beside an admin desktop.
- The Windows `WindowsAgentCatalog` fixture covers the Presence prompt
  (unattended dialog, default cancel, reason, explicit choices).
- Open acceptance: Linux device acceptance on hardware with its firmware TPM
  enabled; Windows background activation after true sign-out, real TPM
  Presence prompts and late approval; a fresh OpenSSH login against a
  locked Mac with Remote Login; re-pairing a previously removed iPhone;
  paired-administrator transitions on real devices.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0006](archive/0006-desktop-presence-and-console-routing.md) | Desktop Presence enrollment and console routing | In force: §2. Console routing and Presence gating of Locked Use moved to [ADR 0004](0004-locked-use.md); cancellation grace in [ADR 0002](0002-network.md) §4 |
| [0214](archive/0214-member-display-name.md) | Rename an enrolled device | In force: §1, §6 |
| [0218](archive/0218-removed-device-readd.md) | A removed device may rejoin through a fresh admin-approved Add | In force: §1 |
| [0284](archive/0284-basic-network-and-device-service-access.md) | Basic network grants and device-owned service access | In force: §3 |
| [0316](archive/0316-post-login-device-identity.md) | Verify the enrolled device identity outside the login session | In force: §5 |
| [0317](archive/0317-resume-an-enrolled-windows-network-node.md) | Resume an enrolled Windows network node by full device ID | In force: §5 |
| [0318](archive/0318-windows-background-device-owner.md) | Separate the Windows device owner from the interactive console | In force: §5 (direction; the installer keeps interactive startup) |
| [0364](archive/0364-windows-presence-request-deadline.md) | Bound interactive Windows presence requests | In force: §5 |
| [0388](archive/0388-live-openssh-device-authorization.md) | Check device authorization at OpenSSH login | In force: §3 |
| [0404](archive/0404-linux-controlled-only-with-tpm.md) | Linux devices are controlled only, with a TPM device key | In force: §4. ICMP exception replaced by 0471 ([ADR 0002](0002-network.md) §6); root service replaced by 0474 |
| [0467](archive/0467-paired-administrators.md) | One mobile and one desktop administrator | In force: §1 |
| [0474](archive/0474-linux-service-owner.md) | Bind the Linux service to a local account | In force: §4 |
| [0498](archive/0498-device-controls.md) | Device controls and bounded send failure reporting | In force: §6. Lock following belongs to [ADR 0017](0017-desk-and-displays.md), failure reports to [ADR 0022](0022-diagnostics.md) |
| [0519](archive/0519-attach-presence-enrollment-only-with-a-proof.md) | Attach the Presence enrollment only to calls with a presence proof | In force: §2 |

## Amendments

- 2026-12-31. Make first registration conditional in the daemon to
  prevent a delayed GPUI operation from replacing a concurrent writer.
  Verify competing socket clients, configured keys, remote denial,
  interrupted registration across versions and legacy reads. Start
  isolated test sockets without running owner credential cleanup.

- 2026-12-31. Connect GPUI to the existing platform Presence keys so
  approval of a member and this viewer's ability to sign stay distinct.
  Verify registration, candidate mismatch, revocation, exact forwarded
  signatures, stale replies and prompt cancellation using isolated keys.
  Check the installed daemon read-only. Provisioned macOS and physical
  Windows TPM enrollment and signing require separate acceptance.

- 2026-12-30. Add revision-bound incoming service edits and a conditional
  local policy write (§3) so a stale editor cannot silently overwrite a
  newer policy on an updated daemon. Verify with AppCore receiver tests,
  the daemon's stale-write test and the GPUI local socket fixture. Installed
  device checks read the service overview without changing grants.

- 2026-12-30. Bind GPUI administration to the projected member, mode and
  local policy (§2 and §3). This keeps a stale confirmation from targeting
  another grant and distinguishes a member approval from a local policy
  edit. Verify with the GPUI Presence and access review tests and the
  AppCore application draft and local policy tests. The tests use synthetic
  members and do not exercise hardware enrollment.

- 2026-12-29. Bound managed CLI selection to the caller to prevent cross-device reuse. Verify scope, stale handles and denied peers in gateway tests.

- 2026-12-27. Give Windows tests a software key (§5). Every test daemon
  opened the signed-in user's own TPM identity and waited for the lock the
  installed daemon holds, so about 250 daemon tests had never run on
  Windows. A release build has no such feature. Verify with the `musterd`,
  `muster-app-core` and `muster-ffi` tests on a PC whose installed daemon
  is running.

- 2026-12-25. Require provider control for fixed host gateway operations.
  Keep configuration local so a controller cannot select or inspect the
  upstream service. Verify the action allowlist and provider binding in
  the daemon access tests.

- 2026-12-24. Expose the registered Agents by name to make the full default
  selection and individual restrictions visible. Verify with the join
  defaults, settings draft and local permission tests.
