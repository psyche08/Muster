# ADR 0418: Update a Windows MSI installation with signed patches from the shared updater

- Date: 2026-12-09
- Status: Accepted; source, packaging and unit tests verified on the build Mac, Windows builds, signing and installed acceptance pending
- Related: implements [0360](0360-windows-installer-signed-patches.md); builds on [0417](0417-hourly-desktop-updates-and-phone-update-reminder.md), [0088](0088-unattended-desktop-updates.md), [0310](0310-windows-elevated-release-updates.md), [0233](0233-windows-desktop-msi.md), [0359](0359-commit-derived-desktop-version.md); [DESKTOP_UPDATES](../DESKTOP_UPDATES.md)

## Context

Desktops check for an update every hour and install it as soon as no work is in progress (ADR 0417). A Windows desktop cannot do this. The portable ZIP installs each release under Program Files with a UAC prompt (ADR 0310), so an unattended install has nobody to approve it. ADR 0360 accepted a per-machine MSI that registers the publisher's certificate in MsiPatchCertificate. Windows Installer then elevates a patch signed with that certificate for a standard user. The MSI builder existed, but nothing found, verified or applied a patch, the shell had no update wiring, and the MSI did not own the services that run from its files.

## Decision

**Packaging.** `build-msi.py` keeps the fixed product code, the per-path component GUIDs (uuid5 of the upgrade code and the casefolded path) and the `versions\managed` directory. The baseline MSI now also:

- owns `MusterNetwork` (demand start, LocalSystem, `--service [MUSTERNODESID]`, SDDL letting the enrolled account query and start it) and `MusterStream` (auto start, LocalSystem). These are the registrations `Apply-Update.ps1` makes; `Install-MsiChannel.ps1` gives `MusterStream` its unrestricted service SID with `sc.exe sidtype`, as `Apply-Update.ps1` does. WiX warns that the MSI's own service configuration (MsiServiceConfig) may not work, and the WiX utility extension's ServiceConfig sets only failure actions. A patch reconfigures the existing service and keeps its SID type. `ServiceControl` stops both before a patch replaces files, starts `MusterStream` after it, and removes both on uninstall. The paths never change, so a patch registers nothing.
- requires `MUSTERNODESID` (the enrolled account's SID) at first install and remembers it under `HKLM\SOFTWARE\Muster\Installer`, beside `Baseline`: the MSI version every patch of that installation targets (`MUSTERBASELINE`, constant across patches).
- sets `MSIRMSHUTDOWN=1`, so Restart Manager closes a browser host, console worker or CLI that still holds a file instead of deferring the replacement to a reboot.
- adds a machine-wide Chrome native-host registration, in the browser manifest's own component, and a Start menu shortcut. With `ALLUSERS=1` the shortcut is in the all-users Start menu. Validation (ICE43, ICE57) still counts a non-advertised shortcut as per-user data, so the shortcut has a component of its own keyed by an HKCU value, the usual WiX pattern. Its target names the `versions\managed` directory, not another component's file (ICE69). The HKCU value is written for each account that installs or patches the product. An uninstall by one account leaves the value in the other accounts' hives.

Each release builds a cumulative patch from every supported baseline, named `Muster-<version>-from-<baseline>-x64.msp` (WiX `PatchFamily` with `Supersede`). `package-windows-msi.ps1` builds them. The release signing provider signs the MSI and patches through `MUSTER_SIGN_TEMPLATE` with an RFC 3161 timestamp, and SignTool verifies each signature. `msi-feed.py` writes `msi.win-x64.json` from the signed patches (product code, version, and per baseline: file, size, SHA-256). It refuses a patch without an Authenticode signature stream. `sign-feed.py` signs the feed with the desktop feed key, in the existing format: P-256/SHA-256 over the file name, LF and the JSON. Private keys stay in the token or the operator's key file.

`Install-MsiChannel.ps1` is the one administrator step. It checks the MSI's Authenticode signature. It removes service registrations that a ZIP installation pointed into a versioned directory, after checking they belong to the same account. Then it installs the MSI quietly, sets the stream service's SID type, registers the console worker task (which has no Windows Installer table) at the fixed path, and restarts the stream service so it starts with both. The device identity and user data stay in place.

**Shared Rust.** `desktop_update::check` asks Windows Installer whether the product is installed and whether this process is that product's `Muster.exe` (the key path of the `Muster.exe` component). If both hold, it uses `desktop_update::msi`. That path uses the same DoH-only HTTPS client, fetches the feed and its signature, verifies them, and selects the entry for the registered baseline. It downloads the patch to `%LOCALAPPDATA%\Muster\updates` and verifies its size and SHA-256 after the download and again right before it is applied. A newer release without a patch for this baseline is reported as an error and is not downloaded: an administrator installs a newer MSI once. `Candidate` and `Prepared` became enums over the Velopack and MSI paths, so the policy (ADR 0417's hourly check, immediate download, install when nothing is in progress, daemon lease, `PrepareDesktopUpdate`/`FinishDesktopUpdate`) is unchanged and shared.

Applying starts one detached waiter (Windows PowerShell with an encoded command, no script file). It waits for this process, identified by both its process ID and executable. Then it runs `msiexec /p <patch> /qn /norestart` with a verbose log, and reopens Muster in any case. A Windows Installer refusal is recorded next to the patch. Later checks report it with the log path instead of closing the app every hour for the same failure. A newer release, or removing the marker, retries. The platform layer (`msi::os`, `cfg(windows)`) is only these Windows Installer and registry queries and the waiter's start. Windows Installer, not Muster, decides whether the patch's signer may elevate.

**Windows shell.** `Program` calls `muster_desktop_update_startup()` before any window and accepts Velopack's `--muster-updated` relaunch marker. Settings gains an Updates group that renders `DesktopUpdateView` and sends `DesktopUpdateAction`, with an Automatic updates check box. Its choice is stored in `HKCU\Software\Muster\Desktop\AutomaticUpdates` (on by default) and sent as `AUTO_ON`/`AUTO_OFF` once the core connects. `PrepareDesktopUpdate` stops this user's daemon started from this installation, with its child processes. `FinishDesktopUpdate` closes the window (`exit`) or restarts the daemon. When the shell runs from the MSI's directory, it removes the per-user shortcut and Chrome host registration that `Apply-Update.cmd` left pointing into a versioned directory.

## Alternatives

- **Velopack on Windows.** Velopack installs per user, and its updater would need the same UAC prompt to replace the protected helper and services. ADR 0360 already rejected a per-user installation.
- **A privileged update service.** ADR 0360 rejected a permanent machine-wide execution boundary; Windows Installer's patch authorization already exists.
- **Register services in the administrator script, as the ZIP does.** Then the elevated patch could not stop and restart them without custom actions. Services the MSI owns are stopped and started by Windows Installer's own elevated actions, and a failed restart rolls the patch back.
- **A patch built from the previous release.** Every installation would need every intermediate patch. Cumulative patches from the installed baseline need one download, and Windows Installer reapplies the patch family to its cached baseline.
- **Let the shell run msiexec.** The shell would have to receive the patch path, and the gap between verification and use would widen. Rust keeps the path, the checksums and the waiter, as Velopack's relauncher does on macOS.
- **Rely on Windows Installer to reject a stale baseline.** A machine on an unsupported baseline would download and fail every hour.

## Consequences

- A Windows desktop installed from the MSI follows the same hourly, work-aware schedule as a Mac. A patch closes and reopens Muster and briefly stops the network helper and stream host.
- Machines installed from the ZIP stay on the ADR 0310 path until an administrator runs `Install-MsiChannel.ps1` once. If that script fails after removing the ZIP services, reinstalling the ZIP release with `Apply-Update.cmd -MachineArchive` restores them.
- Release work grows: keep each supported baseline's build output (MSI, `Muster.wixpdb`, `baseline.json`) and extracted payload, build one patch per baseline, sign with the registered certificate, and publish patches before the feed. Removing a payload file, changing the signer or dropping a baseline needs a new baseline MSI, installed by an administrator.
- Policy `DisableLUAPatching` or a property `MSIDISABLELUAPATCHING` turns the channel off. The failure marker and log then show the refusal.
- The console worker task is not removed by an MSI uninstall. It points to a missing file until the next install or until an administrator deletes it.
- The Windows Updates settings text lives in `Strings.resx` and `Strings.zh-Hans.resx` (`desktop_update_*`, `settings_group_updates`), with the Chinese wording the macOS Updates section already uses (ADR 0412). Rust error text uses the Rust catalog.

## Verification

### Source and tests (build Mac, 2026-12-09)

- `cargo test -p muster-app-core --lib -- desktop_update`: patch selection per baseline, refusal of entries the packager never writes, current and newer installations, an unreachable baseline, the failure marker, the waiter's order (wait for this app, patch quietly, reopen) and quoting, and the encoded command. The existing feed, lease and cached-package tests also pass.
- `cargo check -p muster-app-core --target x86_64-pc-windows-gnu` compiles the `cfg(windows)` platform layer without warnings. `cargo clippy -p muster-app-core --tests` (macOS) and `cargo clippy -p muster-app-core --target x86_64-pc-windows-gnu` report nothing in the changed code; the one remaining muster-app-core warning (`desktop_startup.rs`) predates this change.
- `cargo test -p muster-app-core --lib -- desktop_update automatic_updates unattended_update` and `cargo test -p muster-i18n` pass; `scripts/check-i18n.py` accepts the new Rust and Windows catalog entries.
- `python3 -m unittest scripts/tests/test_msi_channel.py`: the product code, app component and registry key match the Rust constants. Component identities are stable across releases. The baseline registers the patch certificate and records itself. The services, their controls and the enrolled account are authored as described. The patch family covers every component. The feed lists one signed patch per baseline, rejects unsigned or altered patches, and is signed with its file name bound in.
- msitools `wixl` built the generated product source, with the elements it does not support removed (PatchCertificates, PermissionEx). Its ServiceInstall, ServiceControl (events 0xA3 and 0xA2), Registry, Shortcut, AppSearch/RegLocator and LaunchCondition tables are as intended. The shortcut's component is in ProgramMenuFolder with an HKCU key path, and the browser-host value is in the manifest's component. This is not a WiX 3.14 build.
- The tests also check the rules behind ICE43, ICE57 and ICE69: a non-advertised shortcut is alone in a component with an HKCU key path, nothing else has an HKCU key path, and every `[#file]` reference names a file in its own component. They fail on the authoring that WiX rejected.

### WiX 3.14 on Windows (home-desktop, 2026-12-09)

- WiX 3.14.1 `light` rejected the first authoring with ICE43 and ICE57 errors. The shortcut was in a component keyed by an HKLM value. It also warned about ICE69 (the shortcut target and the browser-host value referenced other components' files) and CNDL1150 (ServiceConfig). This revision addresses all four; the build has not been rerun.

### Not verified

- A WiX 3.14 build (`candle`, `light`, `torch`, `pyro`) and ICE validation of this revision, and the C# build (no .NET SDK on the build Mac). `Install-MsiChannel.ps1` and `package-windows-msi.ps1` have not run.
- Signing with the release token, SignTool verification and publishing the feed.
- Installed acceptance on Windows, as ADR 0360 requires: a signed per-machine baseline installed with `Install-MsiChannel.ps1` on an enrolled desktop. Then an hourly unattended update by a standard user with no UAC prompt, rejection of a patch from an unauthorized signer, recovery after an interrupted update, and the running node, services, console worker and device identity after the restart. The start of `MusterStream` at first install, before the worker task exists, is part of this check.
