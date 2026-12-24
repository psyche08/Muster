# ADR 0488: Resolve the Windows Codex title menu before 1.8.0

- Date: 2026-12-13
- Status: Superseded by [ADR 0019](../0019-windows-app.md) on 2026-12-18 (was: Accepted)
- Domain: windows-app
- Related: [0281](0281-windows-codex-desktop-send.md), [0398](0398-windows-codex-desktop-send-calibration.md), [0487](0487-release-1-8-0.md)

## Context

On Windows package 26.1209.2770.0 the app page has no thread ID.
A complete snapshot exposes the composer but zero Chat actions controls.
The Chat toolbar has one expandable title button alongside Share and
Summary. Its menu has the same name as the button and still exposes
Copy followed by Copy deeplink.

## Decision

Keep the legacy selector. In its absence, accept only a unique named,
enabled expandable button in the chat toolbar. Use the observed button
name as the menu scope without logging it. Use the same selector for
settling, reading and diagnostics. Continue to verify the exact provider
thread link before drafting and again before submission. Move the pending
1.8.0 milestone to the integration containing this fix and rebuild all
packages. The previous integration produced a draft only.

## Alternatives

A title or window match cannot prove thread identity. A generic More
actions menu may belong to a message. Neither is a safe send target.

## Consequences

Missing, stale or ambiguous controls must stop the send. No new IPC,
ownership changes or automatic retries of submitted operations are added.

## Verification

Cover both toolbar variants, duplicate title menus and unrelated controls.
Exercise wrong-thread and draft protections and cross-build Windows.
Check two isolated threads on a paired device for one receipt and no
cross-delivery. Track package signing and device results separately.

## Follow-up evidence

A complete installed snapshot identified one title menu and no fixed-name
button. Expanding the title and Copy menus confirmed the parent names and
the Copy deeplink action. A paired attempt then stopped before input
because a listed clipboard format supplied no backup handle. A type-only
diagnostic must not promise restoration. Report a specific backup refusal
and retain the all-formats safeguard. No clipboard contents or conversation
titles are recorded. Twelve shared sender tests passed on the build Mac.

## Publication

[1.8.0](https://github.com/psyche08/Muster/releases/tag/v1.8.0) shipped
from `0b8b8187ae09383b8f37340e570c8cdba96ef45b`. The six GitHub asset
digests and 24 public download site files matched staging. Mac notarization,
stapling, Gatekeeper, the signed update feed, the Windows portable payload,
the Linux ARM64 TUI under a PTY, Android signing continuity, HarmonyOS
internal testing and registered-device iOS build 239 were checked.
The Windows ZIP has no Authenticode signature. The Apple build emitted
deployment target and concurrency warnings. Publication is separate from
installation and paired send acceptance. No TestFlight submission.
