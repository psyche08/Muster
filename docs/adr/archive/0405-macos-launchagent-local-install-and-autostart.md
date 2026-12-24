# ADR 0405: Create the macOS LaunchAgent locally and start services automatically

- Date: 2026-12-08
- Status: Superseded by [ADR 0018](../0018-mac-app.md) on 2026-12-18 (was: Accepted; installed-device acceptance pending)
- Domain: apple-app
- Related: [runtime architecture](../../architecture/runtime.md), [ADR 0227](0227-system-launchagent-startup-gate-and-full-restart.md) (superseded for installation, startup prompts, and missing-job registration)

## Context

An installed LaunchAgent can inherit a download quarantine attribute from the bundled template. launchd rejects that plist before spawning `musterd`. A separate failure occurs when the absent-job branch unregisters the bundle's obsolete service: its label is the same as the system job, so Service Management can update the system job's Background Task Management record and reject the subsequent launch. Approval of the separately registered root helper does not establish that `musterd` can start.

## Decision

- Create a new plist from the signed bundle template's bytes, without copying filesystem metadata. The administrator-authorized writer validates and atomically installs the new root-owned file. A quarantined installed plist is stale, even when its contents match.
- Opening the installed macOS app automatically begins preparation of a missing or nonresponsive `musterd`, including requesting macOS's administrator prompt when installation is needed. Shared Rust decides the startup disposition. Attach-only builds still require a separately started daemon; migration of a healthy older job remains opt-in to avoid interrupting live sessions.
- When no `musterd` job is loaded, try the system LaunchAgent without unregistering the bundled legacy definition. Reserve legacy removal for a loaded job verified to have a different origin. Report approval for `musterd` using its own service status, not the helper's status.
- Register `dev.linsheng.muster.helper` independently through `SMAppService.daemon` on app launch. The approved helper is started by launchd at load and retains its Mach service. `musterd` runs in the user's GUI domain, and its socket alone gates the main window. Do not register the GUI app as a login item or require a running root helper to show the main window.

## Alternatives

- Copy the plist then remove quarantine: this momentarily installs an unusable job and unnecessarily copies other metadata.
- Unregister the old service on every start or reset all background items: a shared label can also disable the current service; a global reset affects other applications.
- Force-enable jobs or treat helper approval as daemon approval: this would override macOS consent or misreport readiness. Leave explicit macOS and managed-device approval intact.

## Consequences

On an ordinary allowed installation, opening Muster requires no separate action in the app to start the services. macOS may still require an administrator or the owner to approve a service. Permission denial remains retryable. Neither service's authorization is inferred from the other, even when macOS lists them under the same app. A dormant obsolete registration is not removed based only on the absence of a job.

## Verification

- Passed: 11 Shared Rust desktop-startup tests, 4 Rust ABI tests, and 13 macOS Swift tests. Coverage includes automatic preparation, cancellation, attach-only mode, live migration, and not unregistering an absent job's shared label.
- The plist writer test uses a temporary destination; it verifies that invalid input preserves the existing file, and valid input replaces it with identical supplied bytes without quarantine metadata. Both service plists passed `plutil -lint`.
- Strict Clippy is blocked by an unchanged `nonminimal_bool` finding in `muster-core/src/locked_use.rs` with the local toolchain.
- Pending: build, sign, and install the Developer ID app on a clean user and on an upgrade from the old service. Check both launchd domains, `musterd` socket RPC, automatic helper activation after approval, and rejection when the owner or device policy denies approval.
