# ADR 0457: Mac packages on the download site and GitHub are Velopack portables

- Date: 2026-12-11
- Status: Superseded by [ADR 0021](../0021-updates-and-distribution.md) on 2026-12-18 (was: Accepted; repository instruction only)
- Domain: updates-distribution
- Related: [ADR 0088](0088-unattended-desktop-updates.md), [ADR 0407](0407-product-version-1-6-1.md), [ADR 0417](0417-hourly-desktop-updates-and-phone-update-reminder.md), [ADR 0453](0453-release-1-7-0-beta1.md), [docs/DESKTOP_UPDATES.md](../../DESKTOP_UPDATES.md)

## Context

After 1.7.0-beta1 was published, two Macs did not update. Both ran a plain
Developer ID bundle built with Xcode and copied into `/Applications` with
`ditto` for device acceptance. Its `Info.plist` said 1.6.1 (189), but the
bundle had no `Contents/MacOS/UpdateMac` and no `sq.version`. Velopack 1.2.158
locates an installation through those two files, so `UpdateManager::new`
returned `NotInstalled("UpdateMac does not exist in the expected path")`. Each
hourly check failed with `desktop_update.not_updatable` before reaching the
network. The error is kept in the Settings state only, so the app log showed
nothing.

A third Mac had been installed from the Velopack portable of 1.6.1. It found
1.6.1 -> 1.7.0-beta1, downloaded and verified the package, and applied it
unattended. The signed feed, its signature and the package were correct.

The published 1.7.0-beta1 zips were already right: the download site's
`Muster-osx-arm64-Portable.zip` and the GitHub release's
`Muster-1.7.0-beta1-macos-arm64.zip` have the same bytes and contain
`UpdateMac` and `sq.version`. No rule says they must be, though. A plain
bundle published in their place would leave every Mac installed from it
unable to update.

## Decision

- The repository instructions (`CLAUDE.md`) require every Mac package
  published to the download site or attached to a GitHub release to be the
  Velopack portable built by `src/muster/deploy/desktop/package-macos.sh` with
  `vpk pack`. It must come from the same run as the published `-full.nupkg`
  and the signed feed.
- A plain Xcode build, an `install-mac.sh` bundle or a `ditto` copy of one is
  never published.
- Before publishing, the publisher checks that the zip contains `UpdateMac`
  and `Contents/Resources/sq.version` with the package version.

## Alternatives

Making the updater work without Velopack's metadata would mean replacing the
locator Velopack uses, and Velopack's apply step needs `UpdateMac` anyway.
Checking the zip in a script was not done here. The publishing steps for the
download site and GitHub are run by hand from the release checklist, and the
rule belongs where every release session reads it first.

## Consequences

Released Mac packages can always update themselves. A Mac that receives a
plain bundle for development or device acceptance still stops updating until
a Velopack portable or a Velopack update is installed on it. This ADR does
not change that path.

## Verification

- Source: instruction text only; no code changed.
- Evidence for the cause, read only:
  - the installed bundles' file lists and build stamps;
  - the Velopack and app logs on all three Macs;
  - the public feed: it lists 1.7.0-beta1 with size 754966736, and its
    signature verifies against `release-public.pem`;
  - the 1.7.0-beta1 zips' contents.
- After the owner approved, the notarized 1.7.0-beta1 portable was installed
  on both affected Macs. Each then logged a Velopack update check that found
  no newer release. That is installation evidence, not a test of this rule.
