# ADR 0509: A send through the Claude peer or app-server IPC needs no foreground window

- Date: 2026-12-16
- Status: Superseded by [ADR 0005](../0005-desktop-writers.md) on 2026-12-18 (was: Accepted; source verified, device check pending)
- Domain: desktop-send
- Related: [0477](0477-claude-desktop-peer.md), [0505](0505-answers-to-claude-go-through-ax.md)

## Context

Before choosing how to deliver a send, musterd held the session's app and
checked its foreground window:

- If that app was in front, its focused window had to exist and be quiet.
- Otherwise the send failed with "The foreground window is unavailable",
  "The foreground window changed" or "Waiting for a quiet foreground window".

The check protects a person typing in the window from text that
Accessibility would type into it. But the route was chosen only after the
check:

- A Claude peer message is written next to the conversation.
- A Codex app-server IPC message goes through the app's own interface.

Neither touches the window, yet both were refused by it. On 2026-12-16 a
locked Mac had Claude in front with no readable focused window. Two sends
from the phone were refused with "The foreground window is unavailable".
The third was delivered by the peer only because the check happened to
pass.

## Decision

- **A send reserves the provider without the window check.** It keeps the
  provider's first-in, first-out order and its desktop lock.
- **The check moves to where the send drives the app.** It runs:
  - once the route is known to be native (Accessibility), before any
    navigation, ledger entry or attachment write;
  - in the Claude AX fallback, when the peer turns out to be unavailable
    before anything was submitted.
- **No other route waits for the window.** A peer or IPC delivery never
  reads the foreground window.
- **Other operations are unchanged.** Inspection, responses, interrupts,
  creation and chat operations still check the window as they reserve the
  provider. A plugin route was already exempt.
- **The same rules as before.** The check is unchanged: it is skipped
  under a Locked Use cover and on a platform without desktop control.

## Consequences

- A peer or IPC send succeeds while the person types in the provider's
  window, or while the app has no readable focused window, as on a locked
  Mac.
- A native send that fails the check now logs `phase=foreground_window`
  after route selection, instead of `phase=provider_queue`.
- A send that falls back from the peer to AX can still be refused by the
  window check. Nothing has been submitted at that point.

## Verification

- `cargo check -p musterd`, `cargo clippy -p musterd --tests`,
  `cargo fmt --all --check` and `cargo test -p musterd --lib` pass.
- Device check pending: a peer send to Claude in front without a readable
  focused window (a locked Mac) is delivered on the first try.
