# ADR 0408. Configure the embedded Windows Remote viewer

- Date: 2026-12-08
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Accepted)
- Domain: remote-desktop
- Related: [0296](0296-embedded-remote-workspace.md), [0300](0300-apple-remote-stream-settings.md)

## Context

Windows embeds a Moonlight viewer with a fixed 1280 × 720, 30 fps, 3500 kbps stream. Other native viewers already expose a Rust-owned stream preference and hosts support negotiating H.264 with that profile.

## Decision

Expose longest edge, frame rate, bitrate ceiling, stream quality and host cursor visibility before connecting. Save through the existing Shared Rust intent. Use a separate local RPC action for a customized embedded session. Reuse the existing configured host handshake, negotiated display dimensions and bitrate calculation. Pass those values to the packaged Windows viewer before opening its window. The host's reply determines the input grant.

## Alternatives

Changing only the Windows editor would leave both ends using fixed parameters. Replacing the default handshake would break connections to older fixed-profile hosts.

## Consequences

The Windows default profile retains the fixed connection path. Saving a custom profile affects subsequent connections and requires a host supporting the configured handshake. Restoring the Windows defaults selects the fixed path again. Existing active streams keep their original parameters.

## Verification

Check preference persistence, request selection, negotiated dimensions, native viewer startup and WinForms editing. The Windows WinForms fixture exercised all five controls, save, cancel and open-session gating. The native viewer passed its loopback, bootstrap and rendering tests, portrait pointer mapping and split-pipe startup for all three record versions. Shared Rust tests cover preference restoration, default and custom embedded requests, and negotiated extent and grant validation.

The broader paired-provider access fixture stopped before its authorization assertions on this Windows machine because the installed node already held the device identity lock. Installation and live paired-host streaming were outside this change's verification.
