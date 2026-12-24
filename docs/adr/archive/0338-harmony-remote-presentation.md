# ADR 0338: Divide the HarmonyOS Remote workspace into device selection and a compact viewer

- Date: 2026-12-03
- Status: Superseded by [ADR 0020](../0020-mobile-apps.md) on 2026-12-18 (was: Accepted for implementation)
- Domain: mobile-apps
- Related: [HarmonyOS remote viewer](0337-harmony-agent-and-remote.md)

## Context

The phone viewer stacked a disabled device picker, session buttons, status and text controls above a padded video surface. The launch screen gave the device and its connection action little visual hierarchy.

## Decision

Use a bounded, left-aligned list of paired desktops and one primary connection action. During a session, put its identity, status and actions in a compact toolbar and attach the keyboard controls to the bottom. Keep the native surface keyed by session identity and use the Rust workspace projection for availability, status and takeover.

## Alternatives

Retaining the device picker saves vertical space with many paired hosts but hides their availability until opened. Overlaying buttons on the video competes with pointer input near its edges.

## Consequences

Device selection uses more space per host. A scrollable list accommodates smaller screens. The keyed video surface retains its gesture coordinates and decoder lifecycle when editing text.

## Verification

Build the release HAP, run the HarmonyOS host checks and inspect the device picker, connected surface and keyboard dock on a physical phone. Record installation and runtime evidence separately.

The four HarmonyOS host suites passed their 48 checks. The release build produced an unsigned arm64 HAP with SDK 26; it reused the release Rust archive from the identical Rust source tree in the preceding device build. Physical acceptance requires signing this HAP and installing it over the current build.
