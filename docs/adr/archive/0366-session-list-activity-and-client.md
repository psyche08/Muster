# ADR 0366: Show one session activity and the originating client in the catalog

- Date: 2026-12-02
- Status: Superseded by [ADR 0009](../0009-session-catalog.md) on 2026-12-18 (was: Accepted)
- Domain: session-catalog
- Related: [ADR 0212](0212-forced-mask-tiles-and-session-launch.md), [ADR 0340](0340-orca-app-provider.md), [ADR 0356](0356-bound-sdk-catalog-rows.md)

## Context

The macOS catalog could show both unknown and process alive for one session. Native CLI discovery initialized activity to unknown even when its journal contained a settled turn. The stacked launch category and provider label could also obscure which client created the session.

## Decision

Project one list activity in Shared Rust. A live pending request takes precedence. Working and verified session-bound process liveness share an active badge; the explanation distinguishes their evidence. An explicit latest CLI turn outcome survives daemon restart. A later submission supersedes that outcome. Keep liveness, action eligibility and provider routing independent of presentation.

Show the originating application or CLI once, followed by its device. Use recorded Orca agent metadata for supported Orca variants. With incomplete metadata show the known provider name.

## Alternatives

Elapsed time, directories and session titles do not establish turn completion or client identity. Treating a stored running turn as a live process after restart would misreport interrupted work.

## Consequences

Older peers still supply state and process evidence. A cached row on an offline host shows unconfirmed activity. A peer without new historical metadata cannot establish the last CLI outcome. Legacy CLI group records that do not identify a client omit the client badge. No migration of stored sessions is required.

## Verification

- Five catalog projection tests, the journal reopen regression, and ten native CLI tests passed on macOS. The reopen test includes a later submission that supersedes a completed turn.
- Built the Rust daemon, FFI and macOS Release application at `9ad7d984`. The signed bundle passed strict recursive signature verification and its embedded LaunchAgent matched the installed plist on both Macs. Each installer observed the old daemon exit, the new daemon and GUI start, and a fresh device-info reply from the opposite viewer before accepting success.
- Read the installed macOS lists through accessibility. A desktop session previously showing both unknown and process alive displayed one active indicator. Bound CLI rows showed the concrete client and retained their titles. One showed the last turn completed. Another had a newer submission after its last completion and showed unconfirmed, consistent with the journal. The viewer exposed 98 labeled rows with no generic Desktop or Muster CLI badge and no separate process-alive text.
- Observed ChatGPT.app, Claude Desktop, Claude CLI, Codex CLI, DSH and Orca claude in the installed lists. Orca codex and Orca dsh were covered by projection tests; no live instance of either was verified. No provider session input was sent.

### HarmonyOS catalog adoption

The HarmonyOS catalog also consumes the projected activity, explanation, client and device from each row. Regenerate its protobuf bindings and build the matching Rust archive together. Check the installed phone catalog for one activity per row, including the absence of the legacy process label, and compare the displayed client and device with the projection.

The matching ARM64 Rust archive and SDK 26 release HAP built. All 48 HarmonyOS host checks passed. A wire check decoded all eight projected activities plus the client, device and explanation with the regenerated HarmonyOS binding. The formally signed HAP passed SDK verification and contained the new labels in its Ark bytecode with no legacy process label. HDC accepted an in-place install. Foreground catalog inspection at this checkpoint was blocked by the phone lock screen.
