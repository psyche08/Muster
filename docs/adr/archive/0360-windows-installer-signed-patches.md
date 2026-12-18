# ADR 0360: Service the Windows desktop with signed Windows Installer patches

- Date: 2026-12-02
- Status: Superseded by [ADR 0021](../0021-updates-and-distribution.md) on 2026-12-18 (was: Accepted for implementation; implemented by [ADR 0418](0418-windows-msi-patch-updates.md). Production signing and installed acceptance pending.)
- Domain: updates-distribution
- Related: [0233](0233-windows-desktop-msi.md), [0240](0240-windows-portable-distribution.md), [0310](0310-windows-elevated-release-updates.md), [0359](0359-commit-derived-desktop-version.md)

## Context

The portable updater requests an administrator token for every protected machine release. An enrolled Windows desktop needs to accept subsequent publisher-approved updates from its ordinary user session.

## Decision

Offer a per-machine x64 MSI servicing channel. The administrator installs the original MSI once. It embeds the release signer's public end-entity certificate in MsiDigitalCertificate and references it from MsiPatchCertificate. Windows Installer verifies MSP signatures against the registered certificates and enforces machine policy. This supersedes ADR 0310's per-update consent decision for the MSI channel. ZIP deployments retain their existing workflow.

Keep a stable product code and component identities within the servicing line. Use the version from ADR 0359. Sign release packages with Authenticode and an RFC 3161 timestamp. Before switching certificates, sign a transition with the currently authorized signer and verify that a machine on the oldest supported baseline can reach the next release. Keep private signing operations in the issuer-supported token or HSM.

## Alternatives

A permanent privileged update service would add a new machine-wide execution boundary. Windows Installer already provides a product-scoped patch authorization mechanism. Per-user installation does not own the protected network helper or physical-console worker.

## Consequences

A machine installed from a ZIP needs explicit adoption into the MSI channel. Migration must bind the existing enrolled services, worker, shortcut and browser registration to the serviced payload and preserve the device identity. In-app discovery and activation must use the shared update state and honor active sessions. Signing-key renewal and baseline support become release responsibilities.

## Verification

An offline x64 administrative image from release 1.1.121 accepted a test patch to 1.2.7. All 99 files matched the destination release manifest by SHA-256 and the image reported product version 1.2.7. Windows Installer excluded an unrelated product and the already updated image. The fixture embedded a test public certificate. The patch was unsigned.

Production acceptance requires a signed per-machine baseline, a standard-user update on an enrolled desktop, rejection of an unauthorized signer, recovery after an interrupted update and verification of the running node, services and identity after restart. Offline image servicing does not exercise these checks.

See [Microsoft's UAC patching requirements](https://learn.microsoft.com/en-us/windows/win32/msi/user-account-control--uac--patching) and the [patch certificate table](https://learn.microsoft.com/en-us/windows/win32/msi/msipatchcertificate-table).
