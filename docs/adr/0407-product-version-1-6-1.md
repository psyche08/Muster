# ADR 0407: Release 1.6.1 from main

- Date: 2026-12-08
- Status: Accepted; version check verified, release pending
- Related: [ADR 0359](0359-commit-derived-desktop-version.md), [ADR 0403](0403-product-version-1-6-0-on-main.md), [ADR 0405](0405-macos-launchagent-local-install-and-autostart.md), [ADR 0406](0406-dismiss-the-setup-sheet-before-restarting.md), [ADR 0392](0392-mermaid-diagrams-and-raw-text.md)

## Context

The download site serves 1.6.0, built at integration `4fe2b0aa` with Apple
build 183. Five integrations have landed on main since then: Linux devices
with a TPM key (PR #402), the 1.6.0 release record (PR #401), automatic
musterd startup with a locally written LaunchAgent and a restart that leaves
the setup sheet first (PR #405), the live iOS raw-text switch with opaque
Mermaid edge labels (PR #397), and the same exit after a desktop update
(PR #403). The requested product version is 1.6.1. Under ADR 0403 each
integration after 1.6.0 advances the patch, so the next integration would be
numbered 1.6.6.

PR #403 first proposed ADR 0406's restart fix on a base from PR #208, with a
record number that collides with ADR 0189. It was brought up to date with
main and reduced to the part PR #405 left out, the update exit.

## Decision

Add a 1.6.1 milestone to `scripts/desktop-version.py`: the first integration
after `8e561a11` on main's first-parent line takes 1.6.1, and later
integrations advance the patch from there. Branches whose first-parent line
lacks that commit keep their numbers. The Apple build counter keeps the full
integration distance, which gives build 189. Set the Android and HarmonyOS
display versions to 1.6.1 and advance their package codes to 4 and 50.

## Alternatives

Releasing as 1.6.6 follows the existing rule but skips five product numbers
that were never published. Restamping 1.6.1 by hand without a milestone
fails the version check, because the check derives the number from history.

## Consequences

The 1.6.1 stamp holds only while `8e561a11` is the first parent of the
integration merge. If another pull request lands on main first, the stamp
check fails and the version must be recalculated before packaging.

## Verification

Source and tests: run the version check at a local merge of this branch into
`origin/main`, the Rust workspace tests and the Apple builds. Release: build
both Apple packages from the main merge commit, verify the daemon stamp,
signatures, notarization and the signed feed, then compare the published
artifacts with the staged ones. Installation on end-user devices is a
separate acceptance step.
