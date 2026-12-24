# ADR 0372: Continue the desktop release sequence on main

- Date: 2026-12-03
- Status: Superseded by [ADR 0021](../0021-updates-and-distribution.md) on 2026-12-18 (was: Released)
- Domain: updates-distribution
- Related: ADR 0336, ADR 0354, ADR 0359, ADR 0368, ADR 0371

## Context

The refactor branch contains the first-parent anchor for the existing desktop release sequence. GitHub merge commits on main retain the destination branch as their first parent. Counting only from the previous anchor would prevent packaging from main.

## Decision

Continue the sequence on main from the main baseline before PR 373 at distance 24. The intervening HarmonyOS merge and the integration merge advance that to distance 26, giving product version 1.4.6 and Apple desktop build 165. Keep the previous calculation on branches descended along the original first-parent chain. Build both Apple packages from the verified main merge commit. Advance the registered-device OTA from build 140 to 141. Publish the notarized Mac ZIP and SHA256SUMS on GitHub and update the signed desktop feed and registered-device OTA on the download site.

Preserve provider-bound custom CLI titles during integration. In their absence, retain the selected CatBoss model in the generated title. The Apple creation form retains the model selector and the shared caption style.

## Alternatives

A squash merge would discard the existing integration ancestry. Continuing to package on the feature branch would give the published binaries a different source identity from the main integration. Counting every merged revision would change the existing numbering scheme.

## Consequences

The release stamp is specific to the integrated history. Confirm both the version and clean commit before packaging. A concurrent main update requires recalculating the stamp before publishing.

## Verification

Run the pull request checks, verify the project version at the main merge, validate the daemon stamp and bundle signatures, check notarization, then download the published artifacts and compare their hashes before pruning the previous versions.


### Published release

- PR #373 landed with merge commit `0b35fd9d9cef60ea60e2baac94dbbf616bc27b39`. The published `v1.4.6` tag resolves to that commit. The clean main checkout produced desktop build 165 and registered-device iOS build 141.
- The local verification run passed 1,737 Rust tests and 134 Swift tests. Thirty Rust tests were ignored. Hosted Actions was disabled. The subsequent integration update brought in HarmonyOS catalog changes and advanced the release stamp.
- The macOS build passed the source ancestry, embedded commit, fingerprint, signature and signed-feed checks. Apple accepted notarization. Stapling and Gatekeeper assessment passed. The GitHub Release ZIP and the download site's notarized portable have SHA-256 `4ad7ed81622f1dfb928e148e5559aee00362c862966a67993f0855071b2768d5`.
- The registered-device IPA is signed for four devices. The public landing page led to the build 141 manifest and its hash-named IPA. All 14 public files matched staging over HTTPS before pruning. Four superseded files were removed and a second dry run found none.
- Publication checks covered downloadable artifacts and metadata. Installation of this main build on an end-user device was not part of this release run.
