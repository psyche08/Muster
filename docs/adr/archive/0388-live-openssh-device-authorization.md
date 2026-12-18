# ADR 0388: Check device authorization at OpenSSH login

- Date: 2026-12-06
- Status: Superseded by [ADR 0003](../0003-identity-and-access.md) on 2026-12-18 (was: Accepted; source tests passed, physical Mac login pending)
- Domain: identity-access
- Related: [ADR 0284](0284-basic-network-and-device-service-access.md), [phone SSH](../../architecture/services.md)

## Context

The roster export fed OpenSSH a persistent public key whenever a member's signed scopes covered TCP 22. The target also has a local network service policy. A published key could outlive either grant and could be used over another route to sshd.

## Decision

Use OpenSSH AuthorizedKeysCommand for the selected login account. At authentication time the CLI asks the target daemon over its owner-only local socket about the offered device key. The daemon uses the same authorize_port decision as forwarding and vnet for TCP 22. OpenSSH verifies possession of the private key. A missing daemon or a rejected request yields no authorized key. Network permission remains effective while the console is locked.

## Alternatives

Regenerating a key file on policy changes leaves a window after revocation and persistent keys after a crash. Binding a key to a source address does not express device policy.

## Consequences

Operators must install a trusted CLI and configure sshd for the intended account. Retire the generated key file and remove duplicate Muster keys in other OpenSSH trust sources during migration. Other SSH credentials and existing sessions have their own lifecycle. A target enforces revocation from the moment its own roster or policy reflects it.

## Verification

Check admission and denial at the local RPC, including policy withdrawal and member removal, and rejection of a remote lookup. Verify that a locked target with an allowed network grant can authorize a fresh login. Check legacy file retirement. Signed deployment and a fresh locked-screen login against macOS Remote Login require device acceptance.

On Windows the SSH client and key parsing tests, both daemon regressions and eight shared policy tests passed. The locked-console fixture used the local RPC, verified an allowed peer, withdrew and restored TCP 22 and removed the peer. The CLI built and emitted no key for an unavailable daemon or a remote target. These runs used synthetic keys. Physical macOS Remote Login, signing, installation and rollout remain pending.
