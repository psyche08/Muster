# ADR 0345: Name a mouse-only Remote session instead of discarding keys silently

- Date: 2026-11-30
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Accepted; physical two-Mac acceptance pending. The separate keyboard opt-in it describes was removed by [0346](0346-desktop-control-includes-the-keyboard.md))
- Domain: remote-desktop
- Related: [0314](0314-mobile-remote-keyboard.md), [0319](0319-macos-remote-hardware-keyboard.md),
  [0287](0287-desktop-service-authorization.md)

## Context

A Mac viewer controlling another Mac could move and click the pointer, but
typing had no effect. The owner read this as a broken keyboard path.

The path was intact. Keyboard input is a separate receiver opt-in on a
device-specific `desktop.mouse` rule (ADR 0314). The host's local policy held
three such rules; the rule for the viewing Mac predated the keyboard grant and
had `keyboard: false`, while the two rules edited later had `keyboard: true`.
With that rule the host negotiates input mode 1 (mouse), the viewer reports
`keyboard = false`, the macOS surface refuses first responder, and every key
press is dropped without a word. Neither side said so: the viewer showed the
same "Viewing desktop" status as a full session, and the host logged nothing
about the input mode it granted, so the logs of both Macs could not answer
which of the three conditions (grant, viewer capability, locked start) had
withheld the keyboard.

## Decision

Keep the authorization unchanged: the keyboard stays an explicit per-device
opt-in by the receiver's owner, and only for a session opened on an unlocked
console.

Make the outcome visible in two places:

- Shared Rust (`muster-app-core`) sets a distinct Remote status when a visible
  session has the mouse but not the keyboard, telling the viewer that the host
  must allow the keyboard for this device and be unlocked when the session
  starts. Every shell renders that status already.
- The host (`musterd`) logs one line per session start with the granted mouse
  and keyboard modes and the three inputs to the keyboard decision. It logs no
  key content.

## Alternatives

- Grant the keyboard with every mouse rule. Rejected: it widens existing
  grants without the owner's consent, against ADR 0314.
- Migrate existing mouse rules to keyboard. Rejected for the same reason.
- Add a reason code to the launch reply so the viewer can tell a missing grant
  from a locked start. Deferred: it changes the wire format for both engines,
  and the host log now separates the cases.

## Consequences

A mouse-only session explains itself, and a host log settles why. The owner
still has to turn on "Allow keyboard on unlocked desktop" for the viewing
device in the host's desktop access settings, then reconnect. The viewer text
cannot tell a missing grant from a locked start or an older host.

## Verification

- Source and tests: a `muster-app-core` unit test covers the status for
  mouse-only, mouse-and-keyboard and view-only sessions; the Remote workspace
  integration test expects the mouse-only status from its mouse-only fake host.
- Runtime evidence for the diagnosis: the installed host's `muster policy`
  output showed `keyboard: false` on the viewing Mac's rule; both Macs ran
  builds that include the keyboard commits.
- Not yet verified: installation of this build, and physical acceptance on two
  Macs (enable the keyboard for the viewer on the host, reconnect, type into a
  disposable text field; with the toggle off, confirm the new status and the
  host log line).
