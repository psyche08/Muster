# ADR 0474: Bind the Linux service to a local account

- Date: 2026-12-12
- Status: Superseded by [ADR 0003](../0003-identity-and-access.md) on 2026-12-18 (was: Accepted)
- Domain: identity-access
- Supersedes the root service assumptions in [0404](0404-linux-controlled-only-with-tpm.md), [0470](0470-linux-tui.md) and [0473](0473-terminal-session-menu.md).

## Context

Running the system daemon as root and dropping credentials only for a
terminal leaves local management with the wrong user. A headless server
needs one account that owns the daemon, dashboard and shell. It must keep
the enrolled TPM key, roles and remote grants.

## Decision

Start the system service at multi-user boot without a login session. Enable
the virtual interface by default on a production Linux server and retain
the explicit opt-out. Configure a named user and private state directory.
Only the daemon UID may call local RPC on Linux. Check peer credentials
before reading a request, including for local privileged callers. Continue
to authorize remote RPC independently through the signed roster.

Use systemd OpenFile to pass one named TPM resource-manager descriptor.
Validate the descriptor against the kernel device and mark it close-on-exec
before starting worker threads. Preserve the existing TPM identity check.
Limit the service capability set to network administration for TUN and
clear ambient capabilities at startup so executed programs receive none.
Run standalone tmux directly as the daemon account. Keep its socket under
the private state directory. No root terminal or per-command user switch.

## Alternatives

Making the RPC socket group-writable admits other users. Adding an account
to the TPM group grants access outside the service. Keeping a root server
and impersonating users for individual RPCs splits local ownership.

## Consequences

The packaged unit needs systemd with OpenFile and a TPM. Older hosts must
provide their own non-root device access. Select the installation account
explicitly or through the invoking sudo account. Use the dashboard as that
user. When an explicit socket, state override and existing personal
socket are all absent, the CLI also discovers the system socket. Changing accounts is an explicit state migration. System administrators
can still change the service or assume the owner UID. Authorized terminal
controllers can act as the local account.

## Verification

Build the Linux daemon and check the service definition. Test same-UID
requests, denial of other local UIDs, TPM identity continuity, service
restart, real terminal I/O, child privileges and network direction on
installed hosts. Record device observations separately from code checks.
