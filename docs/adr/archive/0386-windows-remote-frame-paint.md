# ADR 0386: Preserve the Windows remote picture between frames

- Date: 2026-12-05
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Accepted)
- Domain: remote-desktop
- Related: [ADR 0280](0280-native-paired-desktop.md), [ADR 0288](0288-desktop-viewer-media-status.md)

## Context

The Windows viewer invalidates its child window as decoded video arrives.
Each paint filled the dirty region black before stretching the decoded image
onto the same visible surface. At the stream frame rate this could repeatedly
expose a black picture, even with a healthy connection.

## Decision

Paint the decoded image directly into its aspect-fitted viewport. Fill the
client black while waiting for the first image. Once a frame is on screen,
restrict background painting to the margins. Invalidate the client on resize
so the cached frame and its margins follow the new dimensions even between
decoded frames. Report the first frame only after the video draw succeeds.

## Alternatives

Composing a full second bitmap would also hide the intermediate clear but
requires another client-sized allocation and copy for every paint.

## Consequences

The Windows media child owns this painting change. The existing viewport
calculation continues to align the displayed picture with pointer input.

## Verification

Use the Windows viewer fixture to check startup, repeated paints, and both
orientations of margins with a synthetic blue H.264 frame. Check that painting
the margins preserves an existing picture. Build the native viewer and run
its loopback, paint and process-exit tests. Paired-device visual acceptance
requires observing a live Windows session.

Windows x64 Release built with MSVC. All three CTest cases passed, including
repeat paints at 640×480, 640×241 and 640×360, and the separate viewer
process-exit test passed. Signing, distribution, installation and a live
paired-device session were outside this verification run.
