# ADR 0334: Link the in-memory LevelDB backend in application builds

- Date: 2026-12-03
- Status: Superseded by [ADR 0001](../0001-repository-process.md) on 2026-12-18 (was: Accepted, build verified)
- Domain: repo-process
- Related: [ADR 0160](0160-turn-pages-and-work-on-demand.md), [ADR 0176](0176-session-media-and-events.md)

## Context

The HarmonyOS ARM64 native bridge links Shared Rust into the HAP. Prior builds
required a local shim because the optional disk backend of rusty-leveldb
references a glibc symbol unavailable in the HarmonyOS SDK. The only production
LevelDB reader in Muster copies a bounded set of Chromium files into a MemEnv
and opens that snapshot. A regression test uses a writable temporary database
to exercise this reader against a live source.

## Decision

Build rusty-leveldb with its default features disabled for the application.
Enable its fs feature as a development dependency for the disk-backed test.

## Alternatives

A platform-specific symbol alias would tie the bridge to an unused backend's
libc assumptions. Changing the fixture to read only from memory would lose
coverage of real files.

## Consequences

The application keeps its snapshot reader. The test suite can still create
and update a real database. The development signing profile and its associated
keystore remain local prerequisites for installing the HAP on a phone.

## Verification

Inspect the ARM64 release dependency graph, run the existing snapshot test,
and build the SDK 26 HAP. Inspect the packaged native library. Record signing,
installation and device acceptance separately.

The baseline ARM64 link reproduced the missing __xpg_strerror_r symbol. With
the feature change the release dependency graph omits errno 0.2.8 and fs2.
The disk-backed snapshot test passed on macOS. All 48 HarmonyOS shell host
checks passed. SDK 26 assembled the debug HAP. Its archive integrity check
passed and the packaged AArch64 libmuster.so exports muster_core_new without
a reference to __xpg_strerror_r. Signing, installation, runtime and end-to-end
acceptance of this build remain pending.
