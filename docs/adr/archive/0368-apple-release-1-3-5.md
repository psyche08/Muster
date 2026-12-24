# ADR 0368: Publish the paired Apple 1.3.5 release

- Date: 2026-12-03
- Status: Superseded by [RELEASES.md](../../RELEASES.md) on 2026-12-18 (was: Accepted)
- Domain: release
- Related: [supervised installation](0355-peer-confirmed-staged-install.md), [desktop versioning](0359-commit-derived-desktop-version.md), [Remote pointer gestures](0367-overlapping-remote-pointer-gestures.md)

## Context

The macOS Remote fix passed the Windows input and video checks in ADR 0367. The public Apple downloads still served version 1.2.0.

## Decision

Publish the tested source commit `296943d4589bfc5d095f2f69036ffa5af09629a1` as macOS 1.3.5 (154) and registered-device iOS 1.3.5 (140). Upload the immutable packages and manifest before switching the signed feed, stable aliases and landing pages. Verify the public files before pruning superseded packages.

## Alternatives

Building from the later verification commit would give the tested binaries a different source stamp. Publishing only the desktop update would leave the paired OTA channel on the previous release.

## Consequences

The desktop feed's update version is 1.2.158. The app reports its product version as 1.3.5. The iOS provisioning profile covers the same four registered devices as build 139.

## Verification

- The desktop package passed the release ancestry, fingerprint, embedded stamp and signature checks. Apple accepted notarization. Stapling and Gatekeeper checks passed. The full update's signed application components matched the notarized portable. The feed signature verified against the embedded public key.
- Fourteen files downloaded through public HTTPS matched the staged digests. The iOS page resolved through its manifest to the build 140 IPA. After pruning, the superseded desktop package and IPA returned HTTP 410 and the previous manifest resolved to build 140.
- Each of the three target Macs exchanged its bundle under an update lease and started a new daemon and GUI. Another paired Mac confirmed each installation's identity and source stamp over Muster.
- ADR 0367 records video and input acceptance on this source commit. Publication verification covered distribution and installed runtime connectivity. Installation of build 140 on a physical iPhone remains unverified.
