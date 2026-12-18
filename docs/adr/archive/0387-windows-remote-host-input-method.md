# ADR 0387: Compose with the remote host's input method from Windows

- Date: 2026-12-05
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Accepted)
- Domain: remote-desktop
- Related: [0320](0320-focused-windows-remote-keyboard.md), [0349](0349-remote-key-forwarding-and-input-capture.md), [0350](0350-host-engine-key-transitions.md)

## Context

English text reached the Remote target from Windows. The operator wanted to
type pinyin and select Chinese candidates on the host. The viewer sent
committed local text and synthesized presses for Backspace and Return. The
host input method therefore never received the pinyin or candidate selection
keystrokes.

## Decision

Supersede ADR 0320's local text conversion for the Windows hardware keyboard.
Send key-down and key-up on the existing Moonlight keyboard channel while
the painted, connected, keyboard-authorized video surface has foreground
focus. Keep the local IME off that surface. The host's current input source
handles composition, conversion, cancellation and candidate selection. Track
forwarded keys to distinguish modifier sides, suppress duplicate repeats and
release held keys on focus loss and teardown. Host repeat and authorization
follow ADR 0350.

The reference is the vendored [Moonlight Qt v6.2.0 keyboard handler](../../../addons/remote-desktop/vendor/moonlight-pc/app/streaming/input/keyboard.cpp).
Match its physical US typing positions, wire key marker, extended key bit,
repeat suppression and outstanding-key releases in the focused Win32 viewer.
The viewer uses ordinary window messages and leaves Windows-reserved
shortcuts to the local system.

## Alternatives

Reading a local IME result string would put candidate selection on the viewer.
A system-wide keyboard hook would intercept keys outside the video control.

## Consequences

Typing follows the host keyboard layout. The operator can select its input
source with the remote pointer even when Windows reserves a shortcut locally.
This requires a host with the key transition support from ADR 0350. Earlier
keyboard-capable hosts that only implement ADR 0314 accept a limited key set.
Legacy view-only and mouse-only sessions retain their existing behavior.

## Verification

Exercise pinyin letters, candidate navigation and selection, modifier
transitions, auto-repeat, loss of focus and denied keyboard access in the
native Windows viewer fixture. Build x64, run the native media and exit
checks, and verify the installed binary separately. Physical Chinese
candidate selection requires an unlocked host with a Chinese input source.

Windows x64 Release built and passed all three CTest cases and the viewer
process-exit fixture. The keyboard fixture checked the emitted transitions
for pinyin, candidate navigation, number and space selection, Control+Space,
modifiers and independent releases of both Enter keys. The installed viewer
matched the tested binary and passed its loopback exit check. A person still
needs to confirm the candidate window and final text on a paired host.
