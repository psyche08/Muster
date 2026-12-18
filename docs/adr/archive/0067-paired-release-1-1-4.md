# ADR 0067: Integrate runtime recovery and publish Apple 1.1.4

- Date: 2026-10-30
- Status: Superseded by [RELEASES.md](../../RELEASES.md) on 2026-12-18 (was: Accepted; published and installed; Apple external review and native acceptance limitations recorded below)
- Domain: release
- Related: ADR 0059, ADR 0060, ADR 0061–0066; PR 60–63

## Context

The owner requests a new paired Apple release and installation on all three
Macs. One desktop already runs the unpublished 1.1.3 (93) runtime-recovery
candidate. Publishing main alone would remove those runtime repairs. On
2026-10-30 the owner explicitly chose to retain them and merge before release,
after being told Codex creation and repeated-directory receipts remain unverified.
This supersedes only ADR 0060's physical-acceptance-before-landing gate and its
targeted-installation-only scope. The unresolved acceptance is not a pass.

The candidate allocated request field 72 to native session creation. Unpublished
main allocated the same field to manual send confirmation. Reusing the installed
field for a different operation would be incompatible. Candidate ADR numbers
0061–0063 also collide with accepted mainline records.

## Decision

Integrate PR 60 with the receipt, composer and queued-message fixes in PR 61–63.
Keep deployed native creation at field 72; allocate field 73 to the unpublished
manual confirmation request. Regenerate all checked-in bindings and add a wire
compatibility regression. Renumber the candidate records to 0064–0066 without
changing their decisions, and update their links. Record the existing daemon-to-ACP
composition edge in the layer map: the daemon bridge uses the pure scheduler
protocol adapter; ACP still does not depend on the daemon or OS adapters.

Merge the integration and version changes before building 1.1.4 (94). Build both
Apple platforms from a clean stamped commit containing the candidate and main
histories. Publish signed/notarized macOS artifacts and the paired iOS OTA and
App Store Connect build through the existing private publisher and GitHub.
Explicitly select this build for public TestFlight review; default Cloud external
distribution remains off. State Apple's actual processing/review status.

Install the identical verified Mac package on all three Macs with the Rust
update lease and preserved device identity. Use management paths independent of
Muster's virtual network. A temporary loopback-only reverse SSH route may bridge
the desktop whose SSH server is loopback-only; remove that temporary route after
acceptance. No existing provider message is replayed or used as a release test.

## Alternatives

Publishing main alone loses the installed transport repair. Reusing 1.1.3 makes
an unpublished candidate and public release indistinguishable. Relabeling field
72 breaks installed native clients. Claiming Codex acceptance from compilation,
Claude success or protocol initialization is not justified.

## Consequences

The known native Codex creation limitation remains visible. Signing, notarization,
publication, device startup and provider execution are separate acceptance steps.
If no feed signing key is available, the notarized portable download is published
without claiming an in-app update feed. Existing access policy, credentials,
Keychain state, application sessions and Windows publication remain unchanged.

## Verification

Run protocol, ACP, agent, app-core, platform and daemon regressions; generated
binding checks, public-content and ADR gates; both Apple builds, strict signing,
release ancestry/fingerprints, notarization, public download hashes, and per-device
version/source/hash/identity/Accessibility/relay/Vnet checks. Record results below,
including failed or unavailable steps. Do not infer physical iOS installation or
successful native Codex tasks from upload or startup.

### Integration verification

The integrated library suites pass 520 distinct tests with seven pre-existing
ignored cases (excluding a nested subprocess test duplicate). Strict Clippy
passes for the six affected crates and all targets. The 18-crate layer map,
seven release-ancestry tests and two runtime transport cleanup tests pass.
Swift and HarmonyOS bindings and the Apple project were regenerated. Device
execution, builds and publication remain separate stages below.

### Publication and device acceptance — 2026-10-30

**Code and tests.** PR 64 merged the complete PR 60 history and the integration
above. GitHub reports both PRs merged. Tag `v1.1.4` targets clean build source
`6a7ea5fd1d8dbcb6726b5ffe19782e142cad52bc`. The integration checks above passed
locally; hosted Actions was disabled, so there is no hosted CI pass to claim.

**Build and signing.** Release daemon/CLI, all three Apple FFI targets, the Mac
application, the iOS archive and App Store export succeeded. Strict code signing,
release ancestry and compiled fingerprints passed. Apple notarization
`9c5f47a3-0bf8-4d33-904c-c8ba41f1b89e` was accepted; stapling, ticket validation
and Gatekeeper assessment passed. The App Store IPA uses production APNs with
debugging disabled. No Keychain unlock command was used.

**Distribution.** GitHub Release `v1.1.4` is public. The private publisher updated
the documented desktop and iOS directories and all three download entry pages.
Independent public HTTPS downloads matched the Mac and OTA hashes; fixed aliases,
hash-bound IPA manifests, historical-manifest redirection and no-store headers
passed. The registered-device OTA profile covers three devices and expires on
2027-09-30. App Store Connect build 94 is `VALID`, in internal testing, and was
explicitly attached to the existing Public Beta group. Its external state is
`WAITING_FOR_BETA_REVIEW`; the public invitation may still offer the preceding
approved build. Default Cloud external distribution remains off. No new signed
desktop update feed was published.

**Installation and runtime.** Mac-A, Mac-B and Mac-C installed the identical
notarized portable bundle through a Rust desktop-update lease. Each reports
1.1.4 (94), source `6a7ea5fd`, and daemon SHA-256
`aa1928729494eebee67e3fa64afebfffa219f2a264bb241fbb2b2526d8d96d62`.
Device IDs, fingerprints and Secure Enclave backends were unchanged. Strict
bundle signatures, Accessibility, Locked Use setup, registered relay and Vnet
passed on all three. The scheduler-bearing Mac was idle before replacement;
its keep-alive setting was restored and the scheduler independently reported
running with zero active tasks afterward. All six directed device-info RPCs
returned the expected peer identity/source/version, and all 24 virtual-IP ping
packets arrived without loss. The original management route remains usable;
the temporary loopback-only SSH channel was removed after acceptance.

**Remaining acceptance.** This release does not establish native Codex
new-session creation, repeated-directory routing, a new real provider send,
physical iPhone installation or in-app update acceptance. Existing provider
messages were not replayed or manually marked delivered during release testing.
Apple external Beta App Review remains pending. Build, upload and mesh startup
do not substitute for these end-to-end results. Private evidence is retained
under `build/releases/Apple-1.1.4-94/` and is not committed.
