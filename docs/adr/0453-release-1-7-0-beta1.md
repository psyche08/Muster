# ADR 0453: Release 1.7.0-beta1 from main

- Date: 2026-12-10
- Status: Accepted; release pending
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
