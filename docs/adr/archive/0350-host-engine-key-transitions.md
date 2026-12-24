# ADR 0350: Deliver real key transitions in the Remote host engine

- Date: 2026-11-30
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Accepted; hands-on acceptance of the macOS viewer pending)
- Domain: remote-desktop
- Related: [0314](0314-mobile-remote-keyboard.md), [0346](0346-desktop-control-includes-the-keyboard.md),
  [0349](0349-remote-key-forwarding-and-input-capture.md)

## Context

ADR 0349 made the macOS viewer send raw key transitions and stated that the
host engine needed no change. That was wrong. Since the fixed-key design of
ADR 0314 the Muster host engine delivered a GameStream key-down only for
Backspace, Return and Escape, as one complete press, and dropped every other
key and every key-up. After ADR 0349 was installed on two Macs, no key typed in
the viewer reached the host except those three.

Reproduced with a real session from one Mac's daemon to another: ten strokes
(A, Return, Left, Shift+A) were accepted by the viewer daemon and engine; the
host received Return only.

## Decision

The host engine passes key-down and key-up events to its ordinary keyboard
path: one event per transition, with the engine's own held-key tracking and
key repeat.

The complete-press rule existed so that no key could stay down after a lock or
a disconnect. Real transitions need another guarantee:

- the existing checks stay in front of every key event: the negotiated
  keyboard mode, the desktop surface, and an unlocked console session;
- when a key event is refused, or the repeat timer of a held key fires while
  the keyboard is no longer allowed, the engine releases every key it holds
  and stops repeating;
- session end releases held keys as before, and the viewer engine releases the
  keys it sent when its input ends (ADR 0349).

The engine's own Control+Alt+Shift shortcuts (switch display, toggle cursor)
are removed from this path. A Muster session has no engine shortcuts, and the
viewer's release chord uses the same three modifiers.

## Consequences

Letters, modifiers, shortcuts, arrows, function keys and held-key repeat reach
a macOS host. The three fixed keys sent by the iOS editor and by older viewers
arrive as a down and an up and behave as before.

A held key repeats from the host engine's timer (500 ms delay, about 25 per
second), not from the host's own keyboard settings; the repeated events are
not marked as auto-repeat.

A modifier held alone has no repeat timer after another key was pressed and
released. If the console locks at that moment, the modifier is released by the
next key event or by session end, not at once.

A macOS viewer with ADR 0349 connected to a host without this change types
nothing except Backspace, Return and Escape, and is not told so. Both sides
must be updated together. A capability that lets the viewer detect such a
host is not part of this change.

The same engine source builds the Windows host. It was not built or run for
this change.

## Verification

- Before the change, with a recorder window frontmost on the host: 10 strokes
  sent, only Return received.
- After the change, same session path (viewer daemon RPC, embedded viewer
  engine, host engine, CoreGraphics events): 42 strokes sent, all received in
  order with the expected key codes and modifier flags — A, Return, Left,
  Shift+A, Command+A, Control+E, F5, a held J with repeat, Option+Left,
  Control+Option+Shift+F1, Escape, Backspace, Tab, Period.
- Not verified: release on lock while a key is held; the Windows host; the
  macOS viewer's capture of real key presses, which needs a person at the
  viewer.
