# ADR 0404: Linux devices are controlled only, with a TPM device key

- Date: 2026-12-08
- Status: Superseded by [ADR 0003](../0003-identity-and-access.md) on 2026-12-18 (was: Accepted; source and Linux CI verified, device acceptance pending (firmware TPM disabled on the test units))
- Domain: identity-access
- Related: [identity and trust §3.4](../../architecture/identity-and-trust.md), [runtime §3.3](../../architecture/runtime.md#33-process-model), [MODULES.md](../../MODULES.md), ADR 0284 (Basic network and device service access), ADR 0318 (Windows device owner)

## Context

The owner wants Linux machines in a Muster network under two conditions:

1. Only machines with a TPM may join. Requirement R1 already asks for a
   non-exportable hardware key on every device, but `musterd` on Linux kept a
   software P-256 key in its SQLite store.
2. A Linux machine is only ever controlled. Other members may use its
   services (SSH and other ports over the vnet, terminals, any offered agent
   sessions), but it must not reach any other device.

Before this change Linux `musterd` built and ran (CI, the network-namespace
vnet test), and the roster already had a `server` kind that `--kind linux`
mapped to. A `server` member had the same authority as a desktop: it could
hold scopes, be promoted to admin, sign roster entries, create a network,
and call every member-level request on other devices (device info, network
status, Presence, Locked Use, diagnostics upload, Multica service).

The first Linux devices are two NVIDIA DGX Spark units (Linux-A, Linux-B;
Ubuntu 24.04, aarch64, AMI firmware). Neither shows a TPM to Linux: there is
no `/dev/tpm*`, the ACPI tables carry no `TPM2` table or `MSFT0101` device,
and the kernel logs "No TPM chip found". The firmware does have one: an Arm
FF-A secure partition (ID `0x8001`) advertises the TPM service UUID
`17b862a4-1806-4faf-86b3-089a58353861`, the EFI configuration tables include
`TPMFinalLog`, and the firmware keeps its TCG variables. Reports from DGX
Spark owners say the TPM is off by default and is enabled in the UEFI setup.
The kernel already has `CONFIG_TCG_CRB` and `CONFIG_TCG_ARM_CRB_FFA`.

## Decision

### Controlled only, enforced by every target

- `DeviceKind::Server` is the Linux kind, and `DeviceKind::controlled_only()`
  names the rule. No new kind is added: kind is a byte in the canonical
  `DeviceRecord`, and older peers reject an unknown value as malformed.
- `muster_core::policy::authorize` denies every permission to a subject whose
  roster record is controlled-only, before scopes or receiver-owned service
  rules are consulted. This one function decides service streams, forwarding
  streams, new inbound vnet flows, remote desktop, SSH logins with a device
  key, browser and Multica access.
- `musterd`'s `authorize_request` refuses every remote request from a
  controlled-only member, including the member-level ones that need no scope.
- The roster fold never counts a controlled-only member as an admin
  (`Member::is_admin`), so nothing it signs is valid, even if an older admin
  promoted it. `Author` refuses a genesis by such a device, adds it with role
  member and no scopes, and refuses an `Update` that would make it an admin
  or give it scopes (clearing or renaming is allowed).
- The kind comes from the admin-signed `Add` and no `Update` changes it, so a
  Linux device cannot lift the rule itself; a target reads it from its own
  roster, not from the caller.
- What still flows: link plumbing (pairing as a joiner, roster gossip,
  heartbeat, scope compatibility) and replies to connections a target opened
  to the Linux device (the vnet filter's reply tracking). The vnet admits ICMP
  from members as before.
- `muster-app-core` offers no access editor for a `server` member: it holds
  nothing to grant. Approving a Linux join drops any offered scopes.

### The Linux daemon

- A release `musterd` on Linux (not OpenHarmony) pins its kind to `server`
  (`DaemonConfig::fixed_kind`). `--kind` other than `server` is refused at
  start, a join as another kind is refused, and creating a network is refused.
- Its identity is TPM-only (`muster-platform::signer`, new crate
  `muster-linux-tpm`). The key is a primary ECC P-256 signing key in the
  owner hierarchy, created from a fixed template (fixedTPM, fixedParent,
  sensitiveDataOrigin, userWithAuth, noDA, sign; ECDSA-SHA256;
  `unique.x = SHA-256("MUSTER-LINUX-DEVICE-KEY-V1")`). The TPM derives the
  same key from its owner seed on every start, so no key blob is stored. The
  daemon opens `/dev/tpmrm0`, creates the primary key, signs and verifies a
  fresh challenge, and keeps the transient object for its lifetime.
- The store records the key's device ID (`identity.tpm`). A different key (the
  owner hierarchy was cleared, or the state came from another machine) stops
  the daemon. A store with a software key is refused. Without `/dev/tpmrm0`
  the daemon exits and names the firmware setting to change.
- The owner hierarchy must have an empty authorization value, as Linux
  distributions leave it. The daemon runs as root (TUN and `/dev/tpmrm0`,
  which is `root:tss`), as `deploy/linux/musterd.service` already does.
- The three commands (CreatePrimary, Sign, FlushContext, plus GetCapability
  for the log) are encoded by hand; no TSS library is linked.

### Tests

- `muster-platform`'s `linux-soft-key` and `musterd`'s `linux-test-device`
  features restore a software key (and, for `musterd`, any kind) on Linux.
  `musterd` and `muster-app-core` enable the first in their dev-dependencies,
  so tests start daemons without a TPM. No release build enables either.
- `scripts/vnet-netns-test.sh` builds with `linux-test-device` and now runs
  alpha as an admin desktop and bravo as a Linux server: alpha reaches
  bravo's granted port and not the ungranted one; bravo reaches no port of
  alpha's, cannot be given a grant, and cannot call alpha's services through
  `--target`; removal cuts alpha's access.

## Alternatives

- **A new `linux` kind.** Old peers would reject such records and with them
  the roster entry. `server` already meant Linux.
- **Refuse outbound use only inside the Linux daemon.** A modified binary
  ignores it. The rule must live in every target and depend only on the
  admin-signed roster.
- **Grant a Linux device nothing.** Member-level requests need no scope,
  receiver-owned rules can admit all devices, and an admin can still grant
  by mistake.
- **tpm2-tss / `tss-esapi`.** A C library dependency for every Linux build
  and cross build, for three commands.
- **A persisted key** (`TPM2_Create` under a storage key with the blob in the
  store, or `EvictControl` to a persistent handle). Either needs more state or
  owner authorization for NV; the derived primary key needs neither.
- **TPM attestation to the admin** (EK certificate and credential activation
  during pairing). It would prove to the approving admin that the joiner's key
  lives in a TPM. Not done here: as on Windows, the joining daemon enforces its
  own key source, and the admin approves the device. A follow-up can add it.
- **A software fallback when no TPM is present.** Excluded by the
  requirement.

## Consequences

- A Linux machine is managed from Mac, Windows or phone members. A network
  must be created on one of those.
- To reach a Linux device, the accessor needs its own grant (Basic `net:*`
  or Advanced port grants, or receiver-owned rules on the Linux device), and
  the Linux device's local policy must open the port.
- Mixed versions: a device older than this change still serves a Linux
  caller whose record holds scopes, and an older admin can still approve a
  Linux join with scopes or promote it. Its entries then fold differently on
  old and new peers. Update every admin device before pairing a Linux device.
- Clearing a TPM's owner hierarchy makes that machine a new device: remove the
  old member and pair again.
- Linux states made with a software key no longer start without the test
  feature. None existed in the fleet; CI and tests use the feature.
- The test units need their firmware TPM enabled before device acceptance.

## Verification

- Source and unit tests: roster (`controlled_only_device_never_holds_authority`),
  policy (`controlled_only_subject_is_always_refused`), TPM command encoding,
  public-point checks, signature padding and low-S, response-code messages.
- TPM simulator (swtpm 0.7.1 in a Debian bookworm arm64 container):
  CreatePrimary, GetCapability, Sign and verify, and the same device ID on
  reopen pass; 8 signatures took 38 ms.
- Linux CI suite in the same container: `check-layers.py` passes;
  `cargo clippy --workspace --tests` and the TPM-only
  `cargo clippy -p musterd -p muster-platform` are clean, also with
  `RUSTFLAGS="-D warnings"`; `cargo test --workspace` passes 1947 of 1948
  tests, and the remaining `l4forwarder` test passes once `procps` (for
  `kill`, absent from the slim image) is installed.
- Network-namespace acceptance (`vnet-netns-test.sh`, run as root): the admin
  desktop reaches the granted port on the Linux member; an ungranted port is
  blocked; the admin cannot grant the Linux member `net:*` (the entry is
  rejected); the Linux member cannot reach the desktop's open port; an RPC
  the Linux member sends with `--target` is refused as controlled-only; after
  removal the desktop reaches nothing on it.
- The root-only ignored test `muster-net --test vnet packets_flow_and_filter_applies`,
  which CI does not run, fails at its unauthorized-port assertion in this
  container: both TUN devices share one namespace, so the kernel delivers the
  connection locally instead of through the vnet filter. `origin/main` fails the
  same assertion in the same container, so this change does not cause it.
- Device acceptance on Linux-A and Linux-B: pending. Their firmware TPM is not
  exposed to Linux (see Context); it must be enabled in the UEFI setup first.
  Acceptance is then: `/dev/tpmrm0` present, `musterd` starts with
  `device key in the TPM`, the TPM simulator test passes with
  `MUSTER_TPM_DEVICE=1`, the device pairs as `server`, a Mac reaches its SSH
  port over the vnet, and the device reaches nothing of the Mac's.
