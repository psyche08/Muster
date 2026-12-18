# ADR 0473: New terminal sessions across devices

- Date: 2026-12-12
- Status: Superseded by [ADR 0015](../0015-terminals.md) on 2026-12-18 (was: Accepted, installed acceptance tracked separately)
- Domain: terminals
- Related: [0033](0033-managed-terminal-compatibility.md), [0035](0035-native-terminal-dev.md), [0044](0044-ghostty-creation-under-locked-use.md), [0471](0471-reply-only-servers.md), [0472](0472-windows-terminal-workspace.md)

## Context

The default all-devices directory hides creation. A standalone shell should
work without opening an Agent conversation. A root Linux device service
must never turn that request into a root shell. Desktop users also need a
tab in a running graphical terminal.

## Decision

Project device-bound choices from each successful host inventory in shared
Rust. Use the existing source field as an opaque menu selection. Match that
selection to the current host and forward only its native source to the host.
Keep the operation ledger, terminal control check and Ghostty unlock binding.
Preserve the existing window commands. Add explicit tab sources on macOS
using iTerm2's current window ID and Ghostty's front window. Never simulate a
keystroke or substitute a new window for an unavailable tab.

Use a separate tmux socket and qualified identities for standalone shells
on macOS and Linux. Do not expose Agent terminals in the directory. For a
root Linux service require an explicit unprivileged account for tmux. Run
all tmux commands, including the PTY client, with that account's credentials,
home and a clean environment. Leave sharing decisions and signed roles alone.
An explicit terminal-off setting still disables directory creation.

## Alternatives

An unqualified creation in the combined directory is ambiguous. Reusing
the agent socket would mix access boundaries. A general-purpose command
string from a client would bypass host-side source selection.

## Consequences

An updated host advertises new capabilities. Users need tmux installed for
that choice and a live native window for a tab. Local service isolation may
limit access to files. Closing a viewer preserves the shell.

## Verification

Test all-device routing, view-only, stale choices, native window selection,
operation replay, tmux creation and isolation. Check Linux user credentials,
terminal I/O and controlled-only policy on hardware separately from builds.
