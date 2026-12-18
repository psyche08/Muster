# ADR 0335: Package HarmonyOS device build 47

- Date: 2026-12-03
- Status: Superseded by [RELEASES.md](../../RELEASES.md) on 2026-12-18 (was: Accepted for packaging)
- Domain: release
- Related: [ADR 0334](0334-harmony-leveldb-link.md)

## Context

The enrolled phone runs HarmonyOS package version 1.0.46, code 46. The
tracked manifest still identifies new builds as 0.1.0, code 1. Device
acceptance requires an in-place upgrade that preserves the installation.

## Decision

Set the application manifest to version 1.0.47, code 47. Keep the existing
bundle name. Sign the device build with a compatible identity and a valid
provisioning profile for the device. Local signing configuration stays
outside version control.

## Alternatives

Overriding metadata only during packaging would leave ordinary developer
builds behind the installed version. Uninstalling would discard the existing
application data.

## Consequences

SDK 26 builds share the new package metadata. Device acceptance depends on
the signing materials that authorize an upgrade of the installed package.

## Verification

Check the built HAP manifest and archive integrity. For device acceptance,
verify the signed HAP, install with replacement, compare the installed UID
and version, start EntryAbility and verify its process.

The SDK 26 release build produced an unsigned HAP. Its archive passed the
integrity check and its packaged manifest reports 1.0.47, code 47, with
debug disabled. The ARM64 Rust archive came from the verified ADR 0334
build with identical Rust source. The device reported version 46 with a
debug provision. Moving to the release identity requires a Huawei-issued
profile. Huawei documents a provision-type mismatch as install error
9568286. In-place installation and launch of 47 remain unverified.
