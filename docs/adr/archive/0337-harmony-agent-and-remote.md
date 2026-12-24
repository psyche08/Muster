# ADR 0337: Present the Agent catalog and paired Remote workspace on HarmonyOS

- Date: 2026-12-03
- Status: Superseded by [ADR 0020](../0020-mobile-apps.md) on 2026-12-18 (was: Accepted for implementation)
- Domain: mobile-apps
- Related: ADRs 0104, 0150, 0299, 0301, 0313, 0314 and 0336

## Context

The Harmony shell lists sessions but offers no creation or organization controls. The paired desktop viewer and its input capabilities already exist in the shared core.

## Decision

Render catalog sections and creation choices from the Rust projection and submit the same intents as the iOS shell. Use the embedded GameStream viewer on HarmonyOS and render its ordered H.264 frames through the OS decoder. Preserve the Rust lease, takeover confirmation, host grants and input checks. Keep media presentation scoped to its session and use the mobile logical-point viewport.

## Alternatives

A second native catalog or a platform-specific desktop transport would duplicate the shared state machines. The older JPEG profile lacks the negotiated keyboard channel.

## Consequences

HarmonyOS ships the mobile Moonlight adapter and its cryptography dependency. Desktop sharing requires a paired, available host with the relevant grants. A phone only offers the viewer role.

## Verification

Exercise the projected catalog and typed intents, run the shared Remote checks, build the ARM64 HAP and check linkage. Track signing, installation, startup, provider actions, video and host input independently.

The SDK 26 release build produced an ARM64 HAP with build code 47. The packaged native library links the system video decoder and window libraries. On the build host, 210 app-core unit tests passed, one was ignored, three Remote workspace integration tests passed, and the Harmony host suites passed 48 checks. A connected phone declined execution of a standalone unsigned native probe. Signed application startup, a real provider receipt, decoded frames and host input require device acceptance.

The final release package passed SDK signature verification and an in-place HDC install. On a physical HarmonyOS phone EntryAbility started, the process remained live, and the foreground control tree showed the Welcome pairing screen. No peer was enrolled in that installation at this checkpoint. The daemon CLI archive test and eleven Remote daemon tests passed on the build host, with one interactive capture test ignored.
