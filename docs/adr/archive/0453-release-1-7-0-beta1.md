# ADR 0453: Release 1.7.0-beta1 from main

- Date: 2026-12-10
- Status: Superseded by [RELEASES.md](../../RELEASES.md) on 2026-12-18 (was: Accepted; released)
- Domain: release
- Related: [ADR 0359](0359-commit-derived-desktop-version.md), [ADR 0407](0407-product-version-1-6-1.md), [ADR 0417](0417-hourly-desktop-updates-and-phone-update-reminder.md), [ADR 0419](0419-android-and-harmonyos-packages-on-github-releases.md)

## Context

The download site serves 1.6.1, built at integration `ac21d963` with Apple
build 189. Sixteen integrations have landed on main since then, up to
integration round 20 (PR #423, `8d2b4d84`). Under ADR 0407 the next
integration would be numbered 1.7.8. The owner asked for the next release to
be 1.7.0-beta1, published to GitHub and to the download site.

An Apple bundle cannot carry a prerelease label: `CFBundleShortVersionString`
is three integers. The desktop update feed can. Velopack orders package
versions by SemVer 2, so 1.6.1 < 1.7.0-beta1 < 1.7.0. The release tooling
accepted only plain `x.y.z` versions, and the pruner compared the feed's
version with the portable's bundle version, so a labelled feed would have
been removed as stale.

## Decision

- Add a 1.7.0 milestone to `scripts/desktop-version.py`: the first
  integration after `8d2b4d84` on main's first-parent line takes 1.7.0, with
  Apple build 206. Set the Windows, Android and HarmonyOS versions to 1.7.0
  and advance the Android and HarmonyOS package codes to 5 and 51.
- The release label belongs to the published package, not to the bundle.
  The desktop package version, the Git tag `v1.7.0-beta1`, the GitHub release
  and the download page say 1.7.0-beta1. The Mac and iOS bundles say 1.7.0
  (206).
- `package-macos.sh` accepts a package version that is the bundle's version
  or the bundle's version followed by a `-label`, and refuses anything else.
  `package-ota.py --mac-version` accepts the same form for the page.
- `prune-releases.py` takes the portable's package version from Velopack's
  `sq.version` inside it, falling back to the bundle version for a portable
  without one. A labelled feed that matches the portable is kept; a labelled
  feed left behind by a later final portable is removed with its package.
- The GitHub release is marked as a prerelease. Phone reminders read only
  releases that are not prereleases (ADR 0419), so phones are not prompted
  and no phone packages are attached.
- The site keeps one latest-only feed. Installations of 1.6.1 with automatic
  updates on take the beta, and a later 1.7.0 supersedes it.

## Alternatives

Releasing as 1.7.8 follows the existing rule but is not the requested
version. A separate beta feed channel would keep 1.6.1 installations on the
stable line, but the app has no way to choose a channel, and the owner asked
for the beta on the one download site.

## Consequences

Later integrations advance the patch from 1.7.0, so the next one is 1.7.1.
Publishing a final 1.7.0 or a 1.7.0-beta2 needs another milestone, because
the version check derives the bundle version from history.

## Verification

Source: the release script tests, including labelled feeds and labelled
page arguments, and the version check at a local merge of this branch into
`origin/main`. Release: build both Apple packages from the main merge commit,
verify the daemon stamp, signatures, notarization and the signed feed, then
compare the published artifacts with the staged ones. Installation on
end-user devices is a separate acceptance step.

## Release evidence

The release used integration commit
`64bbc8aecd96d32266c7b5ee052c4c2369e2c53c`, tagged `v1.7.0-beta1` and
published on GitHub as a prerelease. The version check passed there, and
the daemon stamp of the packaged app named that commit; the release
verifier accepted its ancestry and fingerprints. The bundles report 1.7.0,
build 206, and Velopack's `sq.version` in the portable reports 1.7.0-beta1.

Apple accepted the portable for notarization. Stapler validated the ticket
and Gatekeeper accepted the Developer ID application. The SHA-256 of the
distributed Apple silicon portable ZIP, also attached to the GitHub
prerelease, is
`068861b37ca0a2f72dd9b7037a559d098b2f4143f20754bb22cd58acab7c60c2`. The full
update package `Muster-1.7.0-beta1-osx-arm64-full.nupkg` has SHA-256
`465459f6b9bda127c1473e80cfc75ef232ff77bb5442448b3546c89d4a4626eb`, and its
application, main executable, daemon and CLI have the same code directory
hashes as the notarized portable. The packages were built on one Mac and
the feed was signed on the Mac that holds the release key, from a copy of
the package that `sign-feed.py` checked; the signature verified against the
compiled public key there, locally, and again after publishing. The feed
lists only 1.7.0-beta1.

The public iOS OTA manifest and `version.json` reference build 206. Its
registered-device IPA has SHA-256
`abd6e36de393ced783cd2edfc25a999a3856f46dd58a791cffa427f212dce77f` and covers
four registered devices.

The download site served all fifteen published files with the staged
SHA-256 and the no-store cache policy. The pruner kept the labelled feed
and its package, and removed the 1.6.1 update package and the previous IPA
and manifests, which now return 410; the old manifest link redirects to the
latest manifest. No TestFlight build, Windows package or phone package was
published for this release, and no installed build has taken the update
yet.
