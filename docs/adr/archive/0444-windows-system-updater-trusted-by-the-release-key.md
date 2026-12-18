# ADR 0444: Update Windows installations from a SYSTEM updater that trusts the release key

- Date: 2026-12-10
- Status: Superseded by [ADR 0021](../0021-updates-and-distribution.md) on 2026-12-18 (was: Proposed. If accepted, it supersedes the servicing channel of [0360](0360-windows-installer-signed-patches.md) and the Windows Installer patch path of [0418](0418-windows-msi-patch-updates.md).)
- Domain: updates-distribution
- Related: [0417](0417-hourly-desktop-updates-and-phone-update-reminder.md), [0310](0310-windows-elevated-release-updates.md), [0088](0088-unattended-desktop-updates.md), [0359](0359-commit-derived-desktop-version.md), [0397](0397-windows-uac-secure-desktop.md); [DESKTOP_UPDATES](../../DESKTOP_UPDATES.md)

## Context

Desktops check for an update every hour and install it once no work is in progress (ADR 0417). ADR 0360 and ADR 0418 meet this on Windows with a per-machine MSI. The baseline MSI registers the publisher's Authenticode certificate in `MsiPatchCertificate`, and Windows Installer elevates a patch for a standard user only if the patch's signer matches a registered certificate.

Research done before installed acceptance (2026-12-09) found that this ties every update to the lifetime of one code-signing certificate:

- Publicly trusted code-signing certificates issued from 2026-03-01 are valid for at most 460 days ([CA/Browser Forum ballot CSC-31](https://cabforum.org/2025/11/17/ballot-csc-31-maximum-validity-reduction)). The certificate open to an individual maintainer in mainland China, Certum's Open Source Code Signing, is valid for one year.
- `MsiDigitalCertificate` stores the signer certificate's encoded bytes, and the patch's signer must match a row ([MsiPatchCertificate](https://learn.microsoft.com/en-us/windows/win32/msi/msipatchcertificate-table), [MsiDigitalCertificate](https://learn.microsoft.com/en-us/windows/win32/msi/msidigitalcertificate-table)). Microsoft does not describe the comparison further. Installer tool vendors report that a renewal with the same subject and public key does not match. Every renewal therefore needs a transition: patches signed with the old certificate that add the new one, shipped while the old certificate is still valid ([UAC patching](https://learn.microsoft.com/en-us/windows/win32/msi/user-account-control--uac--patching)). A machine that misses it needs an administrator to install a new baseline. `build-msi.py` does not author such a transition yet.
- Cloud signing services that issue short-lived certificates cannot be registered at all. Azure Artifact Signing renews its certificates daily, each valid for 72 hours, and is open to individuals only in the United States and Canada. A shared open source certificate, such as SignPath Foundation's, would authorize other projects' patches for Muster's product code.
- Released Windows binaries carry no Authenticode signature (1.6.4 reports NotSigned). The MSI channel cannot be accepted until a certificate exists, and no machine has been adopted into it.

The MSI path also carries its own release work: a cumulative patch per supported baseline, the retained `Muster.wixpdb` and payload of every baseline, `MinorUpdateTargetRTM`, no file removal without a new baseline, and an uninstall (node offline) for each new baseline.

Muster already has the pieces of a release-key-based machine updater. Signed feeds are verified with the P-256 key compiled into the app (`desktop_update/release-public.pem`). `MusterStream` already runs as LocalSystem. ADR 0310's elevated installer (`Install-MachineRelease` in `Apply-Update.ps1`) checks every file against the release manifest, stages into a protected directory, refuses reparse points and foreign ACLs, publishes `Program Files\Muster\versions\<version>` by rename and re-registers `MusterNetwork`, `MusterStream` and the console worker task with rollback. Firefox updates Program Files without UAC in a similar way, through its on-demand Mozilla Maintenance Service ([Windows Service Silent Update](https://wiki.mozilla.org/Windows_Service_Silent_Update)).

## Decision

**Trust.** The release key authorizes Windows updates. Authenticode remains for SmartScreen, for the administrator's first install and for the publisher name people see. It is not an update authorization, so a certificate renewal needs no release step.

**Feed.** Each release publishes `machine.win-x64.json` and its `.sig` beside the existing feeds, in the existing signed-feed format: P-256/SHA-256 over the file name, LF and the JSON. The feed names the version, the portable ZIP, its size and SHA-256, and the SHA-256 of its `release.json`.

**Updater service.** A new demand-start service, `MusterUpdate`, runs as LocalSystem from the active versioned directory. Its SDDL lets the enrolled account start and query it, as `MusterNetwork`'s does; configuration stays with administrators. It takes no arguments, path, URL, version or bytes from the caller. When started it:

1. fetches the feed and signature over the shared DoH-only client and verifies them with the key compiled into the running updater;
2. accepts only a version newer than both the active version and the highest version this machine has accepted, both recorded under `HKLM\SOFTWARE\Muster\Installer`;
3. downloads the ZIP into a SYSTEM-only directory under `%ProgramData%\Muster\updates` and checks its size and SHA-256;
4. installs it with ADR 0310's steps: manifest digest from the feed, size and SHA-256 of every payload file, protected staging directory, rename to `versions\<version>`, re-verification. It then runs the new directory's updater in a self-test mode; a release whose updater fails it is not activated;
5. re-registers `MusterNetwork`, `MusterStream`, `MusterUpdate`, the console worker task, the all-users Start menu shortcut and the machine-wide Chrome native-host registration to the new directory under the existing registration lock, restarts `MusterStream` and records the new active and highest versions.

A failure before step 5 leaves the installation unchanged. A failure inside step 5 restores the previous registrations, as `Install-MachineRelease` does. The previous version directory stays for rollback; older ones are removed after a successful switch. The exit code says which step failed.

**Shared Rust.** `desktop_update::check` uses a Windows machine path when the process runs from `Program Files\Muster\versions\<version>` and `MusterUpdate` is registered. It reads the same feed to decide whether an update exists. ADR 0417's policy is unchanged: hourly check, install when nothing is in progress, daemon lease, `PrepareDesktopUpdate` and `FinishDesktopUpdate`. To apply, the app stops its daemon, starts `MusterUpdate`, waits for it to stop and reads its exit code. Then it reopens Muster from the new directory, or keeps the current one and reports the failure. The app's own check is only a hint: the service verifies everything again itself. Verification code is shared between the app and the service.

**Administrator step.** An administrator installs once, with the UAC ZIP update or `Apply-Update.ps1 -MachineArchive`, which also registers `MusterUpdate`. Disabling the `MusterUpdate` service turns automatic machine updates off; the app then reports that the service cannot start.

**Key rotation.** The maintainer decides when to change the release key; no certificate expiry forces it. A rotation ships a release, signed with the current key, whose updater trusts the current and the next key. The feed is signed with both keys until every supported installation runs that release.

**Retirement.** The implementation that follows this decision removes the MSI servicing path: `desktop_update::msi`, the patch authoring in `build-msi.py`, `msi-feed.py`, `package-windows-msi.ps1` and `Install-MsiChannel.ps1`. ADR 0360 and ADR 0418 then become "Superseded by ADR 0444". No installed machine needs migration, because none was adopted into the MSI channel.

## Alternatives

- **Keep Windows Installer patches (ADR 0418).** Windows Installer, not Muster code, enforces the elevation boundary, and machine policy can disable it. In exchange, every certificate renewal needs a transition release before the old certificate expires, missed transitions and payload removals need an administrator, and acceptance waits for a certificate.
- **Register a private, long-lived patch-signing certificate whose root `Install-MsiChannel.ps1` trusts.** This keeps one signer for a baseline's lifetime. It adds a machine-wide root of trust that is not limited to Muster, has no revocation, and keeps all of the MSI patch machinery.
- **Short-lived cloud signing certificates or a shared open source certificate.** These cannot be pinned in `MsiPatchCertificate`, or authorize other publishers.
- **MSIX with App Installer updates.** An MSIX update only needs the same publisher subject, but a package with a service needs an administrator to install, a LocalSystem service needs a restricted capability, and the Wintun driver and console worker task do not fit the package model.
- **Per-user Velopack.** It updates without elevation, but LocalSystem services must not run code from a directory the user can write.
- **A SYSTEM scheduled task.** It could run hourly, but the app has to start it when no work is in progress, which needs run rights on the task. A demand-start service with an SDDL is the pattern `MusterNetwork` already uses.
- **Add updating to `MusterStream`.** It would mix the console stream boundary with installation and restart the service that performs the update.
- **Let the app pass the ZIP's bytes over a pipe, as ADR 0310 does.** Everything is verified either way, but a service that fetches for itself takes no input from a standard user.

## Consequences

- Windows desktops follow ADR 0417's schedule without UAC and without a code-signing certificate. Authenticode signing, renewal and SmartScreen reputation become independent release concerns.
- Installed acceptance can start before a certificate exists. Without Authenticode, the first download and administrator install meet SmartScreen and an unknown-publisher prompt.
- Muster owns new privileged code. A verification bug in `MusterUpdate` is a privilege escalation for any local user, or remote code execution for whoever controls the feed host. It needs a security review before acceptance: no caller input, verify before writing anything executable, protected directories only, no reparse points, anti-rollback.
- Whoever holds the release private key can install code on every machine until a rotation release lands. No certificate authority can revoke it. The key stays offline, as it does for the existing feeds.
- Windows Installer's inventory, repair, uninstall and `DisableLUAPatching` policy are gone. Muster provides an uninstall script that removes the services, the task, the registrations and the version directories, and an Add or Remove Programs entry that runs it.
- Each machine keeps the active and the previous release.
- Release work shrinks to one ZIP and one signed Windows feed per release: no baselines, per-baseline patches or retained WiX outputs.
- The updater replaces itself with each release. A release whose `MusterUpdate` cannot run leaves machines on that release until an administrator reinstalls, so the switch is not committed until the new updater has passed a self-test (see Verification).
- ADR 0418's MSI code, tests and WiX build evidence are retired. ADR 0417's policy, the feed signing, the shared verification and the Windows shell's update UI are reused.

## Verification

Nothing is implemented yet. Acceptance requires:

- **Source and tests:** feed signature with the file name bound in; anti-rollback against the active and the highest accepted version; refusal of any caller input; package and file digests; staging and registration rollback; the app's machine-path selection and exit-code handling; the self-test of a new updater before the switch.
- **Security review** of `MusterUpdate` and its directories, ACLs and service SDDL.
- **Windows test PC, installed:**
  - an hourly update started by the enrolled standard user with no UAC prompt;
  - rejection of a tampered feed, ZIP or file and of an older version;
  - an interrupted download, staging and switch, with recovery;
  - the node, services, console worker and device identity after the update;
  - the service disabled by an administrator;
  - a key rotation release.
- **Release:** publishing `machine.win-x64.json` and its signature after the ZIP.

Open question for acceptance: retire the MSI path entirely, or keep it frozen as an alternative for managed environments that prefer Windows Installer.
