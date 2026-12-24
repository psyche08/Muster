# ADR 0402: Set the native product version to 1.5.0

- Date: 2026-12-05
- Status: Superseded by [RELEASES.md](../../RELEASES.md) on 2026-12-18 (was: Accepted)
- Domain: release
- Related: [ADR 0359](0359-commit-derived-desktop-version.md), [ADR 0372](0372-main-release-line.md), [ADR 0335](0335-harmony-device-version-47.md)

## Context

The requested product version is 1.5.0. Apple and Windows project files
still carry 1.4.6. Under ADR 0359 the next integration on this development
line would produce 1.5.7 for the Windows portable.

## Decision

Assign 1.5.0 to the first integration after `94f9cdeb` on its first-parent
line. Subsequent integrations on that line advance the patch as before.
Keep the Apple build counter based on the full integration distance. The
1.5.0 snapshot uses Apple project build 176. Set the Android and HarmonyOS
display versions to 1.5.0 and increment their package codes to 2 and 48.

## Alternatives and consequences

Editing only the project files would leave the default Windows portable
builder on a different version. Rebasing the shared build counter would
reuse earlier Apple build numbers. A first-parent milestone keeps the
product version reproducible and leaves other integration lines on their
existing calculation.

## Verification

Run the desktop stamp check at the integration commit. Check the resolved
macOS and iOS marketing versions, the Windows project version, and the two
mobile package manifests. Distribution and installed versions require a
separate release.

## Release evidence

The release used integration commit `bd01249eedb781eff73153b55e63ab41a03c5837`.
Apple accepted macOS build 176 for notarization. Stapler validated the
ticket and Gatekeeper accepted the Developer ID application. The SHA-256
of the distributed Apple silicon portable ZIP is
`9b07b51d56402405f143a363e65261bfaa53b511b6813cf2523f61c4417ba25b`.

The public iOS OTA manifest references build 176. Its registered-device IPA
has SHA-256 `a60c5d4cf969b969a0a30c1fcead9edf4b8decc32928a68edb02138665fb9467`.
App Store Connect processed version 1.5.0 build 176 as valid and reported
internal beta testing in one group. Physical iPhone installation remains untested.

The Windows x64 portable was built on Windows. The installed GUI and daemon
ran in the original user's session, and a paired client read back the release
version, source commit and existing device identity. The GUI executable has
no Authenticode signature.
