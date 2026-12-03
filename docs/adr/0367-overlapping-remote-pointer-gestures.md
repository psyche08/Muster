# ADR 0367: Keep Apple Remote video running across overlapping pointer gestures

- Date: 2026-12-03
- Status: Accepted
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
