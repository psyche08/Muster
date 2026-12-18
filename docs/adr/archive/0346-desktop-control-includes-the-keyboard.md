# ADR 0346: Desktop control is one permission covering mouse and keyboard

- Date: 2026-11-30
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Accepted; physical two-Mac acceptance pending. The keyboard on a
  session opened on the locked Mac console is superseded by
  [ADR 0533](0533-remote-viewer-on-the-locked-mac.md); the rest stands.)
- Domain: remote-desktop
- Related: [0287](0287-desktop-service-authorization.md), [0314](0314-mobile-remote-keyboard.md),
  [0345](0345-name-a-mouse-only-remote-session.md)

## Context

ADR 0314 made the keyboard a second receiver opt-in on top of a
device-specific `desktop.mouse` rule. In practice the owner granted "view and
mouse" to a Mac, expected to operate the desktop, and found that typing did
nothing (ADR 0345). A viewer that may click anywhere on an unlocked desktop
can already do nearly everything a keyboard can; the separate switch added a
setting to miss without adding a meaningful boundary. The owner asked for one
permission: control.

## Decision

`desktop.mouse` means control: pointer and keyboard together. Admission
(`musterd` `desktop_session::permissions`) grants the keyboard to every lease
whose mode is mouse, for a device-specific rule and for the blanket
all-paired-desktops grant alike.

Unchanged:

- The scope identifier stays `desktop.mouse` in signed rosters, stored policy
  and the wire protocol; only its meaning and its labels change.
- `desktop.view` stays view only.
- The host still negotiates the keyboard only for a session opened on the
  unlocked physical console, only when the viewer offers it, and still stops
  on a lock.
- `DeviceGrant.keyboard` stays in the stored policy and the protocol so older
  shells and policies keep parsing. Admission no longer reads it, and the
  current shells write it as false.

The macOS and Windows settings drop the keyboard switch and label the choice
as view only or view and control. The mouse-only status from ADR 0345 remains
for the cases that are left: a locked start, or an older peer.

## Alternatives

- Keep the opt-in and default it to on for new rules. Rejected: existing
  rules would stay mouse-only and the setting would still exist to be missed.
- Rename the scope to `desktop.control`. Rejected for now: it changes signed
  roster scopes and stored policy across versions for a label-only gain.
- Migrate stored rules to `keyboard: true`. Unnecessary once admission ignores
  the flag.

## Consequences

Every existing mouse grant now includes typing on an unlocked desktop,
including the blanket grant to paired desktops. This widens what those grants
allow, by the owner's decision. An owner who wants a device to watch without
operating uses view only. A host running an older build still requires its own
keyboard switch.

## Verification

- Source and tests: the `musterd` permission test asserts that a mouse lease
  carries the keyboard with the legacy flag off or on, that view only does
  not, and that changing the scope still revokes the live lease.
- Builds: Rust workspace checks and the macOS Swift package build. The Windows
  dialog change is not compiled on this machine.
- Not yet verified: installation, and physical acceptance on two Macs (connect
  with an existing mouse rule and type into a disposable text field; confirm a
  view-only rule accepts neither pointer nor keys).
