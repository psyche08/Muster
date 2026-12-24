# ADR 0472: Share Windows Terminal consoles and WSL in the terminal workspace

- Date: 2026-12-12
- Status: Superseded by [ADR 0015](../0015-terminals.md) on 2026-12-18 (was: Accepted for implementation, installed acceptance pending)
- Domain: terminals
- Related: [§3.6.3](../../architecture/services.md), [0035](0035-native-terminal-dev.md), [0244](0244-windows-terminal-catalog.md), [0245](0245-windows-interactive-terminal-grid.md), [0249](0249-windows-desktop-chat-sidebar.md), [0275](0275-windows-workspace-layout.md), [0376](0376-terminal-source-appearance.md)

## Context

In the 1.8.0 development line, Windows offers a daemon-owned PowerShell.
Paired clients also need to work in ordinary tabs already open in Windows
Terminal and start WSL distributions. The Windows directory mixes titles
and metadata in short single-line rows and offers one button per source.

## Decision

Keep the existing Terminal RPC, receiver sharing switch, grants, ordered input
and operation ledger. Recheck grants before publishing watched lists or
frames and while idle so withdrawing access also ends an existing stream.
Use disposable software identities for Windows Locked Use fixtures to keep
the installed node's identity lock untouched.

Register a separate Windows Terminal adapter in auto mode. Enumerate console
roots of the current user's packaged Windows Terminal
in the same logon session. Bind every observation and write to a verified
process lifetime and console. Isolate process-wide console attachment in a
private worker. Use console buffers and input records without switching focus.
Observe changes while attached. An explicit new window starts a fixed shell
and proves its exact identity through a one-use local connection.

Offer registered WSL distributions as creation choices on the Windows PTY
adapter. Resolve a registration again on the host and launch the system WSL
executable with separate arguments. Preserve built-in PowerShell and support
already open WSL tabs through the Windows Terminal adapter.

Follow the Apple directory's device selection, two-line rows, empty state
and single source menu. Draw the projected terminal palette, foreground,
background, selection and cursor, honoring cursor visibility (ADR 0376).
Temporarily omit the Windows Chats navigation entry.
Keep Agent conversations and the shared desktop chat service intact.

## Alternatives

ConPTY alone cannot display existing tabs. Title matching and keyboard
injection at the focused window can send text to an unrelated shell. Attaching
the daemon itself would change its process-wide console and control handlers.

## Consequences

Sharing Terminals includes eligible existing tabs. Elevated consoles and
unverified hosts are excluded. A native console supplies its visible buffer
and owns its size and lifetime. Disconnecting leaves it open. WSL requires an
installed distribution. No distribution is installed by discovery.

## Verification

Check source routing, stale identities, same-title isolation, screen deltas,
Unicode, keys, WSL selection, missing components, paired authorization and
WinForms controls. Use disposable native windows and software-identity peers
for runtime checks. Track installed peers, WSL runtime, release builds,
signing, publication and installation independently.

Local Windows evidence on the 1.8.0 development line:

- Terminal unit tests covered console cells, Unicode, key mapping, deltas,
  PowerShell in ConPTY, distribution selection and separate WSL arguments.
- Two disposable Windows Terminal windows accepted independent input.
  The tests rejected stale identities and observed the end of a closed tab.
- A loopback pair of disposable nodes attached to a separately opened
  ordinary cmd tab. The test checked sharing off, view-only and control
  permissions, input and creation replay, screen updates, history, and
  revocation of idle directory and screen streams.
- The WindowsTerminal and WindowsAgentCatalog UI suites passed, including
  high-DPI workspace renders. No WSL distribution was installed on this
  machine. WSL execution and installed cross-device acceptance remain open.

### WSL follow-up, 2026-12-13

The original checks covered registration and launch arguments. A successful
launch receipt alone cannot establish which shell received input or whether
the remote viewer can see its output. Extend this decision's verification
with two opt-in, paired RPC tests against a named, initialized distribution.
Use an isolated host PTY for creation, replay, resize, reconnect and close.
Use an independently launched, uniquely marked Windows Terminal tab to
verify that existing WSL consoles work with read-only and control grants.
Check actual shell output and the session end in both paths. Keep a
host-selection regression runnable without WSL or an interactive desktop.

The tests must leave other tabs, installed node identities and distribution
registrations alone. A loopback pair exercises the terminal protocol, with
physical cross-device and installed-app validation still separate.

Local Windows results with Ubuntu 24.04 on WSL 2:

- The paired host rejected creation without control and a stale registration.
  Replaying creation returned the same shell. The shell reported the selected
  distribution and started in its home directory. After reattaching, it
  reported one execution of the replayed input and a 24-row, 96-column TTY.
  The original output remained in history. Closing ended the stream and
  removed the session from the directory.
- During an initial run, history showed the same line twice after shrinking
  the terminal. History combines scrollback and the visible grid. The test
  checks for retained output and uses a shell variable to count executions
  independently of screen redraws. Display behavior is unchanged.
- The pair read the marker in a separately opened WSL tab. View-only input
  was refused. With control, the remote read the distribution name and
  observed the shell exit. The ordinary cmd tab check also passed.
- The combined menu, registration validation and launcher argument tests
  passed. No installed peers or release builds were exercised. See the
  [Windows test guide](../../WINDOWS_AGENT_DEVELOPMENT.md) for reproduction.
