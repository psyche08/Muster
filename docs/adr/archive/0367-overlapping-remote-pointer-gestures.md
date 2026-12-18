# ADR 0367: Keep Apple Remote video running across overlapping pointer gestures

- Date: 2026-12-03
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Accepted)
- Domain: remote-desktop
- Related: [0349](0349-remote-key-forwarding-and-input-capture.md), [0363](0363-mac-remote-activation-click.md)

## Context

An installed macOS viewer returned to Connect during input to a paired Windows desktop. The original trace ends shortly after the host received a left-button release. It does not identify the first failing component. A subsequent controlled run reproduced the symptom by scrolling with the primary button down. The viewer reported that its local Moonlight video stream had closed. Its input adapter treated any pointer event other than drag movement or release as fatal while the button was down.

## Decision

The Apple Moonlight adapter tracks the left button it has injected. Position, wheel and secondary clicks can arrive while it is held. Apply each left-button transition once and ignore unpaired drag events. Keep the input grant, opcode checks and final releases. Record unexpected session failures in the viewer application log so that evidence outlives the transient alert.

## Alternatives

Retrying the connection would interrupt video and could replay input. Filtering only the SwiftUI scroll handler would discard a valid gesture and leave the adapter vulnerable to other overlapping input.

## Consequences

A local pointer gesture no longer ends the video stream. This changes the Apple adapter behind the existing protocol. The Windows host requires no update.

## Verification

Repeat the held-button scroll on the same paired Windows input window. Verify subsequent clicks and keys, pointer return, first-click activation, and advancing host frame markers in one connection. Check the installed daemon commit, application signature, process and a paired-device response separately.

On 2026-12-03, the original 1.3.1 (150, `b3391daf`) incident had a host button-up receipt at 02:02:03.176 UTC and the viewer renderer became unavailable at 02:02:03.782 UTC. Both daemons stayed up. The old viewer did not retain its termination reason. Replaying the original click and key sequence alone succeeded. In a separate run on that same build and Windows 1.3.0 host (`4157a4f`), holding the left button and scrolling in the dedicated text box caused the Apple viewer to report `Moonlight closed the video stream` immediately. The Apple input loop exited on the wheel event and interrupted its own connection. The exact event that ended the original incident remains unknown.

An adapter fixture passed for interleaved movement, wheel, secondary click, repeated and unmatched drag transitions, subsequent keyboard input, and release on input closure. All four macOS remote keyboard tests passed. The Release build passed recursive signature verification. The supervised install on the viewer verified the daemon stamp, GUI startup and a fresh paired-device RPC for `296943d4` (1.3.5, build 154).

With the installed update and the same Windows test window, OS-generated input traversed the normal Remote surface. The host recorded three left-down, wheel (+120), left-up sequences on the same connection. Pointer exit and return preserved input. Switching to a separate local window released capture. A single click back restored capture and delivered exactly one left-button down/up pair, and the host text progressed from `1` to `12` to `123`.

Across 95.7 seconds, all 79 viewer samples retained the same Moonlight process and active session. The host frame marker advanced from 461 to 841, and all 16 consecutive six-second CoreMedia reports recorded 48–59 frames enqueued. The operator disconnected after measurement and closed the test windows.
