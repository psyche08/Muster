# ADR 0484: Preserve terminal history when shrinking a viewport

- Date: 2026-12-13
- Status: Superseded by [ADR 0015](../0015-terminals.md) on 2026-12-18 (was: Accepted)
- Domain: terminals
- Related: [§3.6.3](../../architecture/services.md), [0245](0245-windows-interactive-terminal-grid.md), [0472](0472-windows-terminal-workspace.md)

## Context

The paired WSL check in ADR 0472 observed one shell result twice in history
after shrinking a ConPTY session. History joins scrollback to the live grid.
On shrink the grid moved rows above the cursor into scrollback even when
unused space below the cursor could absorb the entire height change.
ConPTY then painted the same rows back onto the live screen.

## Decision

In the shared Rust VT grid, consume trailing default blank rows below the
cursor before moving rows off the top. Preserve the order and original cells
of displaced main-screen rows. Keep alternate-screen content out of normal
scrollback. Keep cursor positions valid across the change.

## Alternatives

Matching strings in history would remove legitimate repeated output. Clearing
scrollback on resize loses earlier commands. Client-side filtering leaves
other consumers of the same terminal history inconsistent.

## Consequences

The resize rule applies to clients of the shared grid, including SSH and PTY
sessions. The RPC and UI remain unchanged. Existing history is left intact.
Width changes still use the grid's existing cell clipping rules.

## Verification

Reproduce the duplicate with a paired Ubuntu shell and a deterministic VT
repaint. Test repeated lines, genuine overflow, alternate-screen isolation
and cursor placement. Run terminal tests and repeat the WSL check after the
fix. Track installed clients, release builds and physical peers separately.

On Windows, before the fix, all three new grid tests failed. The paired
Ubuntu 24.04 WSL 2 test reported one execution and two history rows for the
same result. After the fix, 38 terminal library tests passed, including
the new cases and the PowerShell ConPTY check. Four opt-in MSYS2 tmux cases
were skipped. The paired test observed exactly one result after resizing
from 120 × 40 to 96 × 24 and reattaching. After shrinking to 96 × 12 it
recovered all 16 numbered lines exactly once in order. This used temporary
loopback peers. No installed clients, physical devices, release builds,
signing or distribution were exercised.
