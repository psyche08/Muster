# ADR 0529. Allocate Windows viewer UDP ports per session

- Date: 2026-12-17
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Proposed)
- Domain: remote-desktop
- Related: [0296](0296-embedded-remote-workspace.md), [0408](0408-windows-remote-stream-settings.md). Supersedes the fixed Windows viewer UDP destinations in [0320](0320-focused-windows-remote-keyboard.md).

## Context

Windows can exclude all three loopback UDP ports used by Remote. Binding fails
with WSAEACCES before the desktop handshake even when the paired device is online.

## Decision

Shared Rust binds and holds three independent OS-assigned loopback UDP sockets
alongside the existing dynamic TCP listener. The private MVW4 pipe record carries
the stream profile and the video, control and audio ports in channel order.
The Windows Moonlight child uses these ports only for local datagram destinations.
Keep the host's RTSP and SDP values, peer protocol and socket owner checks intact.

## Alternatives

Changing Windows exclusions affects other applications. Choosing a different
fixed range can fail again. Rewriting encrypted RTSP would couple the broker
to engine protocol details.

## Consequences

Deploy the daemon and viewer together. The host and other platforms need no
update. This does not address exclusions on a Windows machine serving a stream.

## Verification

Test simultaneous allocations, channel order, malformed records and split pipe
reads. Build the Windows package. Check installation, peer reachability and a
first frame on a paired desktop separately. Signing and publication are outside
this local validation.
