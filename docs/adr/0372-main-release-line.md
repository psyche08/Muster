# ADR 0372: Continue the desktop release sequence on main

- Date: 2026-12-03
- Status: Accepted for release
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
