# ADR 0373: Put the build, updates and open-source acknowledgements in General settings

- Date: 2026-12-03
- Status: Superseded by [ADR 0018](../0018-mac-app.md) on 2026-12-18 (was: Accepted)
- Domain: apple-app
- Related: [ADR 0372](0372-main-release-line.md), [DESKTOP_UPDATES.md](../../DESKTOP_UPDATES.md)

## Context

The Apple settings screen listed six categories as plain rows with chevrons.
The installed version and commit sat at the bottom of "This device", and the
signed-update controls were below them, so a person checking which build runs,
or whether an update is waiting, had to look in the device's identity and
permission section. Muster also ships several hundred third-party open-source
packages (Rust crates, Swift packages) and did not credit them anywhere in
the app.

## Decision

- **General first.** General starts with an app card: the Muster mark, the
  version and the short source commit, both from the device's own build report
  (`DeviceInfo.version` / `commit`, Rust-owned, display only), with a button
  that copies them. When the Rust `DesktopUpdateView` says updates are
  supported, General shows the update section (automatic updates, status with
  an icon, check / download / install). The same controls leave "This device",
  as do the version and commit rows.
- **About.** General ends with the Apache-2.0 license line and an
  "开源致谢" (open-source acknowledgements) page listing every third-party
  package with its version, license and repository, searchable.
- **Generated list.** `src/native/apple/MusterApp/scripts/generate-acknowledgements.py`
  writes `Sources/MusterUI/Acknowledgements.generated.swift`: the Rust crates
  reachable through normal dependencies from the crates the Apple builds link
  or bundle (`muster-ffi`, `muster-fileguard-ffi`, `musterd`, `muster-cli`,
  `muster-browser`, `muster-platform`, and `l4forwarder` from its own
  workspace in `addons/l4forwarder`) for the macOS and iOS targets, from
  `cargo metadata --locked`, plus the Swift packages pinned in
  `Package.resolved`. A root crate missing from its workspace stops the
  generator. Re-run it after a dependency change. A row opens its http(s)
  repository link and nothing else.
- **Look.** Categories show a coloured icon tile, like System Settings; macOS
  uses a sidebar list with selection, iOS a grouped list headed by the app card.

The update state machine, its policy and the build report are unchanged and
remain in Shared Rust; the shell only renders them.

## Alternatives

- A separate "About" category: one more stop for the two things people look
  for first. Rejected in favour of the top of General, as requested.
- Reading licenses at runtime from bundled crate sources: larger bundle and
  no benefit over a generated list.
- Listing only direct dependencies: incomplete as a notice of what ships.

## Consequences

The acknowledgements list can go stale when dependencies change and nobody
re-runs the generator; there is no CI check yet. Build-only and dev-only crates
are excluded on purpose. Windows, Android and HarmonyOS settings are unchanged.

## Verification

- Source: `swift build --product MusterDev` against a debug `libmuster_ffi.a`
  succeeds; the generator produced 4 Swift packages and 380 Rust crates.
- Not verified: the installed macOS and iOS apps, screenshots on device, and
  VoiceOver reading of the new rows.

### Signed local macOS builds

A signed Xcode installation without a Velopack manifest reported the daemon
crate version in Device Info and the General app card. Read the enclosing
application bundle's marketing version when its package manifest is absent.
Keep the package version first for distributed builds and retain the crate
fallback for a standalone development daemon. Verify an ordinary app bundle,
a standalone path and the installed response from a paired device.
