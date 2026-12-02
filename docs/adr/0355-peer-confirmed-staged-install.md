# ADR 0355: Confirm a staged macOS installation from its paired viewer

- Date: 2026-12-02
- Status: Accepted
- Related: [ADR 0353](0353-supervised-macos-install.md)

## Context

A launchd job being removed can still appear in a status query. The installer reported success for the outgoing PID, and the app opened before the replacement was ready.

## Decision

Wait for both the old process and job to disappear. Verify the full build stamp on the signed replacement, its new launchd PID, the running daemon's commit and identity, and the installed GUI process. Require a fresh device-info RPC from the designated paired viewer before reporting success. Bind its receipt to the installation attempt. Retain the previous bundle until confirmation.

## Alternatives

A successful bootstrap, an open command, or a probe originating on the target cannot establish that a paired viewer can reach the replacement.

## Consequences

A staged installation needs a second member to confirm the result. A timeout or failed validation restores the previous bundle after replacement.

## Operation

On the target run `python3 scripts/install-staged-macos.py install APP FULL_COMMIT VIEWER_ID RECEIPT_DIR`. Use a fresh absolute receipt directory and the configured viewer's full device ID. An optional `--before-stop PROGRAM` can check for active jobs immediately before the outage. On the viewer run `python3 scripts/install-staged-macos.py confirm TARGET_ID FULL_COMMIT RECEIPT_DIR TARGET_SSH_ALIAS` during the installation. SSH transports the attempt-specific readiness and acknowledgement files. The viewer sends the device-info request using its own installed Muster CLI.

## Verification

Exercise the exit barrier, commit comparison and peer confirmation, then install a signed build and verify from a paired Mac.
