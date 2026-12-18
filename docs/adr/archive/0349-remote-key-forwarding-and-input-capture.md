# ADR 0349: Forward every key and capture input on the macOS Remote viewer

- Date: 2026-11-30
- Status: Superseded by [ADR 0016](../0016-remote-desktop.md) on 2026-12-18 (was: Accepted; corrected by [0350](0350-host-engine-key-transitions.md); physical two-Mac acceptance pending)
- Domain: remote-desktop
- Related: [0314](0314-mobile-remote-keyboard.md), [0319](0319-macos-remote-hardware-keyboard.md),
  [0330](0330-focused-remote-escape.md), [0346](0346-desktop-control-includes-the-keyboard.md),
  [0350](0350-host-engine-key-transitions.md)

## Context

The macOS viewer forwarded committed text, Backspace, Return and Escape (ADR
0319, 0330). Shortcuts, arrows, function and navigation keys never reached the
host, and anything macOS or the Muster window handled itself (Command+Q,
Command+Tab, Command+Space) acted on the viewer's Mac. The owner asked for
every key to be forwarded and for a Moonlight-style capture mode whose only
release is Control+Alt(Option)+Shift+X.

The host engine gates every key on the negotiated keyboard mode, the desktop
surface and an unlocked console. This record first stated that the engine
already injected any GameStream key event and therefore needed no change.
That was wrong: the conclusion came from reading those gates and the upstream
keyboard path, without reading the Muster filter in front of them. Since ADR
0314 the engine delivered a key-down only for Backspace, Return and Escape, as
one complete press, and dropped every other key and every key-up. Installed
on two Macs, this change alone forwarded no key but those three. ADR 0350
changes the host engine; the two records ship together.

## Decision

**Raw key transitions.** `DesktopKeyboard` gains `Stroke { code, down,
modifiers }`: a Windows virtual-key code, the transition, and the GameStream
modifier mask. The daemon validates it (code 1..=0xFE, mask <= 0x0F) and binds
it to the current session and keyboard grant exactly like text; the embedded
Moonlight viewer sends it with `LiSendKeyboardEvent` and releases every key
still down when its input stream ends. The host engine must deliver each
transition to its ordinary keyboard path; that change is
[ADR 0350](0350-host-engine-key-transitions.md).

**Input methods compose on the host.** The macOS viewer sends physical keys,
not composed text. The host's own layout and input method turn them into
characters, as with a keyboard plugged into the host. Composing on the viewer
was rejected for this viewer: it needs the local text system to own the keys
that capture must take away, shows candidates in the wrong place, and cannot
express shortcuts. Consequence: what a key types follows the host's layout and
input source, and switching input source is done with the host's shortcut.
`Text` stays for the iOS editor, which has no physical keys to forward.

**Capture.** While the macOS video surface holds capture:

- every key down, key up and modifier change is forwarded and consumed,
  including Escape and the shortcuts the Muster window would handle;
- with the Accessibility permission, a session event tap also takes the keys
  before macOS acts on them. Without it, a local event monitor captures what
  reaches the application, and the shortcuts macOS reserves stay local;
- the pointer is kept on the surface;
- Control+Option+Shift+X releases, and is the only key that does. The modifiers
  typed for the chord are released on the host; X is not sent.

A controlling session starts captured. Capture ends by itself when the session
ends, the grant is withdrawn, or the window or application stops being active.
After a release, clicking the surface captures again. The Remote status line
shows the release chord for as long as input is captured.

Command+Option+Escape is never captured, so Force Quit on the viewer's Mac
keeps working.

**Authorization is unchanged** (ADR 0346). A stroke needs the session's
keyboard grant in the daemon, mode 2 in the viewer engine, and the host's own
keyboard, desktop-surface and unlocked-console checks. View-only and
locked-start sessions inject nothing.

## Alternatives

- Disable global hot keys through the private `CGSSetGlobalHotKeyOperatingMode`.
  Captures system shortcuts without a permission, but depends on a private API.
- Keep text forwarding and add a list of special keys. Cannot express
  shortcuts or held modifiers.
- A release key that is easier to type, or Escape. Rejected by the owner:
  Escape must reach the host.

## Consequences

Shortcuts, arrows, function and navigation keys work in a macOS-to-macOS
session once the host also runs the engine of ADR 0350. Against a host
without it, the new macOS viewer types only Backspace, Return and Escape,
where the previous viewer also typed text. A mapped Command key is the host's Command (GameStream Meta), Option
is Alt.

Not captured, by platform or by choice: Command+Option+Escape (by choice);
Touch ID, the power button and other hardware actions; Fn and media keys (no
virtual-key counterpart; they are swallowed while captured). Without
Accessibility for Muster on the viewer's Mac, Command+Tab, Command+Space,
Mission Control and screenshot shortcuts stay local, and switching away
releases capture. With the event tap these are expected to be captured; which
of them macOS still handles first is not yet measured.

Not done: the Windows viewer and Windows host paths are untouched and
untested here (the Windows viewer still forwards its own keys through
Moonlight); the iOS viewer keeps the text editor with Backspace, Return and
Escape; hardware keyboards on iOS are not forwarded as strokes.

This supersedes the key set of ADR 0319 and the Escape handling of ADR 0330.

## Verification

- Source and tests: `musterd` input test covers stroke encoding, order,
  bounds, and refusal for a mouse-only target. Swift tests cover the key table,
  the modifier mask, the release chord, forwarding of Command+Tab, Escape and
  arrows, held-key release on the chord, Force Quit passthrough, and no
  capture or output without a keyboard grant.
- Builds: `cargo check --workspace --tests`, `swift build --target MusterUI`,
  Swift bindings regenerated from the schema, `clang -fsyntax-only` on the
  embedded viewer.
- Missed by this verification: nothing above exercises the host engine. No
  test or review step sent a stroke through a real host, so the host filter
  went unnoticed until the installed build was typed into. ADR 0350 records
  the end-to-end reproduction and the stroke-by-stroke check that followed.
- On 2026-12-02 at 01:48:29 UTC, an installed macOS viewer connected to
  an unlocked macOS host through Remote. The viewer showed keyboard and
  mouse capture and the release chord. The host logged
  `mouse=true keyboard=true (control grant=true, viewer offers keyboard=true, opened locked=false)`.
  This records the session grant. The host log at session open carries no
  per-key transitions or repeat counts.
- Not yet verified: physical acceptance of the viewer capture path on two
  Macs with real key events — shortcuts, arrows and an
  input method on the host; the release chord; automatic release on session
  end and on switching away; pointer confinement, including with a second
  display; which system shortcuts the tap captures; that a view-only and a
  locked-start session inject nothing.
