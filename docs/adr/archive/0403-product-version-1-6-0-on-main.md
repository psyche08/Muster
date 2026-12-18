# ADR 0403: Release 1.6.0 from main with the 1.5.0 line merged in

- Date: 2026-12-08
- Status: Superseded by [RELEASES.md](../../RELEASES.md) on 2026-12-18 (was: Accepted; released)
- Domain: release
- Related: [ADR 0359](0359-commit-derived-desktop-version.md), [ADR 0372](0372-main-release-line.md), [ADR 0402](0402-product-version-1-5-0.md)

## Context

The requested product version is 1.6.0. The download site serves 1.5.0:
the signed macOS feed lists only 1.5.0 and the iOS OTA manifest references
build 176. 1.5.0 was built from `develop/1.4.0`, which branched from main
at PR #383. Main never received that line's changes (PRs #384–#388), and
the line never received main's PRs #389–#399. Both lines numbered
different decisions ADR 0386–0391.

A release built from main alone would carry a higher version than 1.5.0
while dropping what 1.5.0 shipped: the Claude settings integration, the
Windows UAC secure-desktop helper, the Windows Codex desktop send
calibration, Apple Events checks off the daemon runtime, paired host path
validation and pairing promotion with one reader. Under ADR 0359 the next
main integration would also be numbered 1.6.4, not 1.6.0.

## Decision

Merge `develop/1.4.0` into main before releasing. Renumber that line's six
records to ADR 0397–0402, after main's latest record, and update every
reference, including the 1.5.0 entry in `released-commits.txt`. The 1.5.0
integration commit `bd01249e` is then an ancestor of the release.

Generalize the product-version milestone of ADR 0402 into a list. The first
integration after `1e42c76f` on main's first-parent line takes 1.6.0, and
later integrations advance the patch. Branches whose first-parent line holds
only the 1.5.0 milestone keep their numbers. The Apple build counter keeps
the full integration distance, which gives build 183 at that integration.
Set the Android and HarmonyOS display versions to 1.6.0 and advance their
package codes to 3 and 49.

## Alternatives

Releasing from main without the merge regresses 1.5.0 installations, and
`verify-release.sh` would not catch it because main's `released-commits.txt`
never listed 1.5.0. Reusing 1.5.0 is not possible: the feed already offers
1.5.0, and the updater refuses an equal or lower version. Renumbering
main's records instead would rewrite references on the default branch.

## Consequences

The 1.6.0 stamp holds only while `1e42c76f` is the first parent of the
integration merge. If another pull request lands on main first, the stamp
check fails and the version must be recalculated before packaging.

## Verification

Source and tests: run the version check at a local merge of this branch
into `origin/main`, the Rust workspace tests and the Apple builds. Release:
build both Apple packages from the main merge commit, verify the daemon
stamp, signatures, notarization and the signed feed, then compare the
published artifacts with the staged ones. Installation on end-user devices
is a separate acceptance step.

## Release evidence

The release used integration commit
`4fe2b0aa3e3a66b45a618cecb986d3dd5648f4d8`, tagged `v1.6.0`. The version
check passed there, and the daemon stamp of the packaged app named that
commit. Apple accepted macOS build 183 for notarization. Stapler validated
the ticket and Gatekeeper accepted the Developer ID application. The SHA-256
of the distributed Apple silicon portable ZIP is
`9e7b698a109de59ad09e133987aa669720c4fa3c5d41444fa3943c73e521df29`. The full
update package has SHA-256
`474eb8c21bbabda721f0a0cddf222d44ed75cd6477ed4142292ca7ff2378cd72`, and its
application has the same code directory hash as the notarized portable. The
signed feed lists only 1.6.0, and its signature verified against the
published public key.

The public iOS OTA manifest references build 183. Its registered-device IPA
has SHA-256 `c3a24d830a3f0e1ee097323c208f4b4043192d42c3845296645151438bb9a055`
and covers four registered devices. App Store Connect processed version 1.6.0
build 183 as valid and reported internal beta testing. The build was not
submitted for external testing. Physical iPhone installation remains untested.

The download site served every published file with the staged SHA-256. The
superseded 1.5.0 packages were pruned, and the 1.5.0 update package and IPA
now return 410. No Windows portable was built for this release.
