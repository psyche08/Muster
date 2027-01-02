# Desktop updates and permission restart

Decisions: [ADR 0021](adr/0021-updates-and-distribution.md).

> Privacy note: operational identities in this record are anonymized examples; see [public content policy](PUBLIC_CONTENT.md). Technical outcomes and acceptance limits are unchanged.

Muster's macOS client uses Velopack 1.2.158. Shared Rust owns update state,
version/downgrade decisions, transport and validation. The Windows shell uses
the same Shared Rust updater. A machine service installs Windows MSI upgrades (see [Packaging](#packaging)). iOS uses its registered-device
OTA page and separately published TestFlight builds; publishing one does not
update the other. Android and HarmonyOS packages are attached to the GitHub
release, and phones only remind (see
[Phone update reminder](#phone-update-reminder)).

## Private service hosts

Export these DNS names from private build settings before running Cargo, Xcode
or packaging scripts. They must contain only the host name. Keep the same
settings for every part of a release, including the Windows service.
A new host requires a rebuild. Never place credentials in these values.

| Variable | Purpose |
| --- | --- |
| `MUSTER_OTA_HOST` | Signed desktop feed, corresponding source mirror and iOS OTA under `/muster/` on HTTPS port 8443 |
| `MUSTER_HARMONYOS_HOST` | HarmonyOS signed manifest and assets on HTTPS port 443 |
| `MUSTER_SUPPORT_HOST` | Website links to support and privacy pages on HTTPS port 443 |
| `MUSTER_LOG_HOST` | Configured release log and report collector on HTTPS port 443 |
| `MUSTER_RELAY_HOST` | Optional default for relay probes and the fake desktop at runtime |

For example, source a private file containing shell exports with
`. "$HOME/.config/muster-release/service-hosts.env"`. Use protected build
variables for other builders. SSH release settings are independent.
Desktop and iOS checks without an OTA host stop before DNS. Without an
installer host HarmonyOS keeps the GitHub release link. The iOS packager
requires an explicit HTTPS base URL or an OTA host. HarmonyOS packaging
requires its installer host. Unconfigured builds have no default collector.

Render the Nginx snippets, website templates and any legacy OTA fixtures
before staging. For example, run
`python3 scripts/service_hosts.py deploy/public/download.html "$STAGING/download.html"`.
The output must be a new file outside the checkout. Substitution leaves Nginx
variables, encoded installer links and unrelated content intact. Support and
privacy pages use the configured support host.

## Permissions

The core remembers observed missing permissions during this app lifetime. A
missing-to-granted Accessibility, Locked Use installation or iTerm2 Automation
transition keeps the setup sheet open with **Restart Muster**. Unknown/checking
observations do not create transitions. Existing grants at launch do not cause a
restart loop. Restart exits Muster, sends SIGTERM to its own launchd daemon and
reopens the app. It never restarts Codex, Claude or iTerm2. Pairing/store remain
in Application Support. Busy sends, terminal attachments, authentication and
Locked Use prevent a restart from the UI.

Uninstalled iTerm2 is detected through Launch Services and existing bundle paths.
It does not show an authorization row or trigger the setup sheet. An installed
but stopped iTerm2 remains a distinct observation.

## Upgrade protocol

- Settings → Muster Updates: check, download, install and restart explicitly,
  or leave **Automatic updates** on (the default). The shell stores
  only that choice and sends it to Shared Rust, which then checks two minutes
  after launch and every hour, downloads an available update at once, and
  installs it through the same lease as soon as no work is in progress:
  no send, terminal, Locked Use or privacy cover in the app, and
  no CLI agent turn or remote desktop session in musterd, which refuses the
  unattended lease with `BUSY` until they end. A deferred update is retried
  every minute. A locked screen does not block it. An unattended install that
  fails after stopping the service waits for the next check.
- Source fixed at build time: `https://${MUSTER_OTA_HOST}:8443/muster/desktop/`.
- Separate `osx-arm64`, `osx-x64`, `win-arm64`, `win-x64` channels.
- Windows MSI installations use `msi.win-x64.json` and its `.sig`.
  The signed JSON binds the upgrade family, strictly newer three-part
  version, exact Release MSI name, length and SHA-256. The desktop and
  demand-start LocalSystem service fetch and verify the feed independently.
  The service accepts a digest for `stage` and a digest and receipt ID for
  `apply`. It keeps the package and signed metadata in the protected
  `UpdateCache` directory beside the installed app. Only the enrolled
  account and administrators can request service operations.
- **Also install test versions on this PC** in Settings › Updates adds
  `msi.win-x64.test.json` to the feeds the app and the service accept. It is
  signed with the test key (`desktop_update/test-public.pem`), never with
  the release key. Turning it on asks for an administrator's approval once
  and creates `HKLM\SOFTWARE\Muster\TestUpdates`; turning it off does not.
  Off is the default. Only an MSI installation whose build has a test key
  offers it. The newest version of both feeds is installed. See
  [Test versions for Windows](#test-versions-for-windows).
- After the desktop exits, its user-session waiter starts `MusterUpdate`.
  A protected worker waits for the service to stop, verifies the staged
  release again, runs `msiexec /i ... /qn /norestart` and records the
  exit code. Only the waiter restarts the desktop. The install log is
  `UpdateCache\install.log`. Failure suppresses automatic retries for that
  release, except 1618 which backs off for four hours. Settings can retry.
- `releases.CHANNEL.json` and `.json.sig`: P-256/SHA-256 signature over
  `UTF8(filename) + LF + exact JSON bytes`. Public key is compiled in
  `muster-app-core/src/desktop_update/release-public.pem`. The private release
  key stays on the release Mac, outside the repository, at
  `~/.config/muster-release/desktop-feed-key.pem` (mode 0600); it must never be
  uploaded with artifacts. The package and feed travel to the key for
  signing; no script or agent copies the key. The owner made one copy on a
  second Mac for 1.9.0 ([ADR 0021](adr/0021-updates-and-distribution.md)
  `2). Sign with
  `src/muster/deploy/desktop/sign-feed.py <velopack-out>/releases.osx-arm64.json
  --key ~/.config/muster-release/desktop-feed-key.pem`, which checks every
  listed package and verifies the result against the compiled public key. The
  key was replaced for 1.1.10: earlier builds trust the previous key and can
  only be updated by installing a portable.
- DoH only, verified HTTPS, no system DNS fallback/proxy/redirect, 3-second
  connect deadline, bounded feed/signature/package size. Full packages only.
- Require package ID Muster, a plain filename, SHA256 and exact byte size.
  Recheck cached downloads and check again immediately before application.
  Downgrades and automatic application of cached packages on startup are off.
- Rust retains opaque candidate/prepared objects. UI receives display fields;
  it cannot supply a package URL, hash or path to the apply operation.
- Before stopping the service, Shared Rust acquires a local-only streaming
  update lease from musterd. Its exclusive console fence waits up to 18 seconds
  for in-flight operations and protection cleanup, blocks new console writes,
  and checks persistent orphan protection. A Mac's standing unlock is ended
  with its ordinary relock instead of being waited for
  ([LOCKED_USE.md](LOCKED_USE.md)). Failure leaves the daemon running.
  The opaque lease remains owned by Rust through the platform stop callback;
  cancelling/abandoning the update releases it.
- macOS stops its user launchd service before bundle replacement; on failure
  it restores the service. Velopack waits for the UI to exit, replaces the
  bundle and relaunches normally only if Muster was active before and
  after service preparation. Otherwise Rust runs UpdateMac with
  `--norestart` and waits for it to exit before reopening the installed
  app with `open -n -g -j`. A new instance avoids the ordinary reopen
  handoff via musterd, which shares the bundle ID. The staged installer
  leaves an already running GUI alone during background recovery.
  Only a successful apply carries `--muster-updated`.
  Local replacements, staged installs and rollback preserve the pre-stop
  foreground choice too. Unknown focus defaults to hidden. Startup re-registers musterd
  when necessary.
- A failed check, download, install start or install is shown in Settings
  and also written to `app.log` as one warning line, so the hourly
  unattended checks leave a record.

## Experimental GPUI viewer

Open **Settings → Overview → App updates** to check, download and install
the viewer, or change automatic updates. AppCore saves the choice in the
viewer's own data directory. The default schedule above applies. A local
draft, active editor or remote desktop can defer the restart. A viewer
restart takes the daemon lease and leaves the service running. On macOS
a background update reopens hidden, preserving the menu bar option.

The package ID is `MusterGPUI`. The channel is `gpui-osx-arm64`,
`gpui-osx-x64` or `gpui-win-x64`. Each has its own
`releases.<channel>.json` and detached signature. Only a full
`MusterGPUI-<version>-<channel>-full.nupkg` is accepted. The signer
checks the inner and outer manifests, binary architecture, updater,
size and digest. The client checks the installed manifest, running
executable, signed feed and package again before replacement. The viewer
never installs the shipping app or changes the Windows MSI channel.

Local packaging requires Python 3, Velopack CLI 1.2.158 and its .NET
runtime. Configure the private OTA host as above before compiling to enable
network checks. Use a fresh output directory on internal storage. From
`src/native/gpui` run one of the following commands with a local
three-part version (the Mac script defaults to `0.1.<commit count>`).

```sh
GPUI_VERSION=0.1.2 scripts/build-macos-debug.sh "$output"
python3 scripts/pack-viewer.py "$windows_exe" 0.1.2 "$output"
```

Keep the entire extracted portable together, including the Windows
`.portable` marker and `Update.exe` beside `current`. Local builds create
a portable zip, a full package and **unsigned** feed input. These commands
do not publish, authorize an update, or include musterd. The standalone
binary, Linux builds and builds without an OTA host offer no update
actions. Local package creation does not imply a published channel exists.

For an offline macOS rehearsal, copy the AppCore test executable into a
disposable older viewer bundle as `Contents/MacOS/muster-gpui` and ad-hoc
sign the copy. Use a new temporary `HOME` inside `TMPDIR`, set
`MUSTER_GPUI_TEST_FEED` to the new local feed and run the copied binary
with `--ignored gpui_offline_upgrade`. This test uses an in-memory fixture
key and the real SDK cache. It stops before replacement. Verify the
separate apply step on the disposable copy only.

## Phone update reminder

Phones do not update themselves. At launch and on return to the foreground
(at most once an hour) the app asks where its platform's packages are
published whether a newer one exists. If one does, it shows a dialog at most
once per published version and local calendar day: a version published
later the same day gets its own reminder. TestFlight installations never
remind.

- **iOS** reads `https://${MUSTER_OTA_HOST}:8443/muster/ios/version.json`:

  ```json
  {"build": 190, "version": "1.6.2"}
  ```

  It reminds when `build` is greater than the installed `CFBundleVersion`.
  **Update** opens the OTA page. `version` is display only.
  `package-ota.py` writes this file from the packaged `Info.plist`; publish
  it with the manifest and page.
- **Android and HarmonyOS** read the releases of `psyche08/Muster` through
  the GitHub API, ten to a page and newest first, until a page carries
  their package (at most five pages).
  - The newest `v<x.y.z>` release that is neither a draft nor a prerelease
    and carries `Muster-<x.y.z>-android.apk` or
    `Muster-<x.y.z>-harmonyos.hap` is compared with the installed version
    name.
  - **Update** opens that release's page. On HarmonyOS, when the update
    site holds a signed install manifest for that version, **Update** opens
    the system's designated-device installer instead (see below).
  - Attach the packages with
    `src/muster/deploy/phone/publish-github.py v<x.y.z> --apk … --hap …`.
    It checks and stages; `--publish` uploads.
  - The release must already exist, created by the Mac release at the build
    commit. The APK must be signed with the release key
    (`MUSTER_ANDROID_SIGNING`, see the Android README). The publisher merges
    the packages' digests into the release's `SHA256SUMS` and checks
    GitHub's digests after uploading.
- **HarmonyOS installation.** An app cannot install a package
  itself, and a phone cannot install a HAP from the release page. Huawei's
  designated-device release (formerly internal testing) has the system
  download, verify and install it from a signed manifest instead.
  - Once a newer release is found, the app asks for
    `https://${MUSTER_HARMONYOS_HOST}/muster/harmonyos/Muster-<x.y.z>-harmonyos.json5`.
    If that manifest carries a signature and names this app, version and
    host, **Update** opens
    `store://enterprise/manifest?url=<the manifest URL, encodeURIComponent-encoded>`.
    The dialog then asks "Download and install it now?" instead of pointing
    at the download page.
  - For first installation, generate the site with `--harmonyos` only after
    verifying the signed manifest. The HarmonyOS button opens the same
    system installer from Huawei Browser. The separate HAP link is for
    `hdc install` from a computer.
  - The system asks again before it installs, and may ask for the Huawei
    account or biometrics. If it cannot open the link, the release page
    opens instead. Without a manifest, **Update** opens the release page as
    before.
  - Only devices listed in the `internaltesting` profile can install, with
    developer mode on, and an installation is valid for 90 days. The
    installer wants the manifest, HAP and icon on the one host the manifest
    names, with no port and no query. That is why the manifest points at the
    site on the standard port rather than at `:8443` or a GitHub asset, which
    redirects to another host.
  - The app checks only that the manifest carries a signature; the installer
    verifies it. A manifest signed with the wrong key therefore opens the
    installer, which shows its error.
  - Write and check the manifest with
    `src/muster/deploy/phone/harmonyos-manifest.py`, and sign it on the
    release Mac with Huawei's manifest signing tool and the key that signed
    the HAP. Mirror the HAP and icon, then the manifest, before
    `publish-github.py --publish` attaches the HAP to the release: a
    reminder shown before the manifest is there opens the release page and
    counts for that version's day. The HarmonyOS README has the steps.

## Multica container: install, version and manual upgrade

Multica is a separate product from Muster and has its own update cycle. Muster
manages a local Apple container that runs the Multica daemon; it does **not**
upgrade or stop Multica through an in-app button. This section is the operator
runbook for the desktop side. It applies to the current managed bridge
([ADR 0014](adr/0014-multica.md)), not to the historical ACP shim of
[archived ADR 0009](adr/archive/0009-task-contract-and-runtime-manifest.md).

### Prerequisites

- Apple `container` installed on the Mac (from Apple's public releases; Muster
  does not bundle it), and enough disk for the guest image and the data root.
- A trusted HTTPS installer URL for the Multica CLI, and the server and
  application HTTPS URLs, obtained from the deployment operator. Muster writes
  none of these into the repository or its own binary; treat the installer as
  executable code and verify its source before use.
- A terminal for `multica login`. Login is an explicit terminal operation and
  is never performed or proxied by Muster.

### Install and status

Settings → Multica supplies the data root (default `~/Documents/Multica`), the
container name and the URLs, then starts the guided install. The daemon reports
stages and bounded, redacted installer output (stdout and stderr, last 64 KiB).
An existing container is adopted without changing it; its tools, mounts and
login are preserved. The Multica tab appears after Agents and Terminals only
when Rust observes an installed container.

The status shown by Muster is read-only and comes from the daemon:

- `installed` — the guest Multica CLI is present;
- `running` — the Multica daemon is running inside the container;
- `version` — the guest `multica --version` report;
- `migration_required` — the installed container's bind mounts no longer match
  the saved data root; saving a changed root is refused until the attended
  offline migration below is done;
- a message and the terminal login command.

Stopped container, installed-but-stopped daemon and missing login are distinct
states; do not infer success from a running container alone.

### keep-alive

Keep-alive opts the container and the Multica daemon into `musterd`'s
supervisor. When it is on, `musterd` starts the Apple container runtime and the
container if they are stopped, reconciles the bridge listener, token and
provider wrappers, and starts the daemon. Closing the app does not stop them.
When keep-alive is off, Muster does not start stopped services; it still
reconciles a running container's bridge and wrappers so the next task does not
use a stale bridge. Turning keep-alive off is not a stop operation.

### Manual Multica upgrade

There is no in-app Multica upgrade, image pull or rollback in this release.

1. Record the current version shown in Settings and let running tasks finish;
   do not upgrade while a task is executing.
2. Turn keep-alive off and stop the container with Apple
   `container stop <name>`. Do not delete or move the data root.
3. Install the desired Multica CLI version inside the container and on the host
   from the trusted installer. Muster's Install provisions the host copy in the
   host-only `multica-bin/` beside `multica.json`, with `MULTICA_BIN_DIR` set
   there; a copy in the data root is never used. Keep the existing mounts, login configuration
   and workspace paths unchanged.
4. Start the container and daemon again; re-enable keep-alive to have Muster
   supervise them, then save the Multica settings once so bridge wrappers are
   reconciled.
5. Verify the version, that workspaces and tasks load, and that a task runs on
   the intended runtime. If login was invalidated, repeat `multica login` in
   the terminal as shown by Settings.

Muster does not verify an upgrade or provide a downgrade path; keep a backup of
the data root before changing versions. Device and end-to-end acceptance of
this runbook is pending; the checks recorded in the archived Multica records
are historical, not a repeatable test.

### Data-root migration

Changing the data root is attended and offline, never automatic. Disable
keep-alive and stop the container, move the data on the same filesystem, update
every bind mount (including the guest workspace path and the daemon workspace
configuration), remove the old path, then save the new root. Muster accepts it
only when the old path is absent, the new root is a real directory (not a
symlink) and the stopped container inventory confirms the required mounts. It
never creates a compatibility symlink, moves data itself or rewrites Apple's
private container metadata. Cross-volume moves and version-specific container
metadata remain manual.

## App Store Connect credentials and TestFlight

On the release Mac, the existing credentials are configured in
`${MUSTER_APPLE_CREDENTIALS_FILE}`: `APPLE_NOTARY_KEY_ID`,
`APPLE_NOTARY_ISSUER_ID`, and `APPLE_NOTARY_PRIVATE_KEY` (a path to the `.p8`
file). Despite the variable names, these credentials also authorize the
Muster Agents App Store Connect record (`6817180898`, bundle identifier
`dev.linsheng.muster`). Read them locally without printing their values;
never commit the environment file or private key.

The development-signed OTA IPA is not a TestFlight upload. Export a separate
`app-store-connect` IPA with Xcode, team `89LGY6BD53`, automatic signing and
`manageAppVersionAndBuildNumber=false`. Pass the existing key through
`-authenticationKeyPath`, `-authenticationKeyID`, and
`-authenticationKeyIssuerID`, with `-allowProvisioningUpdates`. Verify the
exported bundle version, strict signature, production push entitlement and
disabled debugging before uploading it with `xcrun altool --upload-package`.
The upload tool accepts the private key's path with `--p8-file-path`.

An upload acknowledgment alone is not release acceptance. Read back the build
and its prerelease version through App Store Connect; require processing
`VALID` and internal state `IN_BETA_TESTING`, and confirm access through the
existing Internal beta group. Do not claim physical iPhone installation from
these server-side states. Xcode Cloud onboarding is a separate operation and
is not implied by a successful API-authenticated upload.

## Packaging

Use Velopack CLI **1.2.158**. A macOS bundle must already have all nested helpers
signed with their proper entitlements. `package-macos.sh` preserves nested
signatures with `--signDisableDeep`; provide `SIGN_IDENTITY`, `VPK` and
`MUSTER_RELEASE_KEY`. Set `MUSTER_NOTARY_PROFILE` for notarized publication.
No script unlocks a Keychain. Interactive Keychain unlock, if required, belongs
to the user.

`package-macos.sh` first runs `verify-release.sh`, which refuses the bundle
unless its daemon:

- carries exactly one `MUSTER-BUILD-COMMIT:<sha>` stamp (written by the musterd
  build script and printed in the daemon's startup log) that is neither
  `-dirty` nor `unknown`, equals the packaging tree's `HEAD`, and that tree
  has no uncommitted tracked changes;
- was built from a source that contains every commit in
  `deploy/desktop/released-commits.txt`;
- contains every string in `deploy/desktop/release-fingerprints.txt`, each of
  which stands for a fix an earlier release shipped.

`package-macos.sh` also refuses a bundle that still carries a source
archive or whose `Resources/ThirdParty/Host-Sources.txt` names an archive
it cannot find with that SHA-256 in `HostSources/` beside the app
(`MUSTER_HOST_SOURCES_DIR` overrides), and one whose stripped executables
lack matching dSYMs beside the app (`MUSTER_DSYM_DIR` overrides). It
copies the archive into the output directory: upload it to the site's
`desktop/` and attach it to the GitHub release with the packages, before
the feed (ADR 0016, ADR 0021). Keep `symbols/Muster-<version>-<channel>-dSYMs.zip`
with the release's files; it is not published (ADR 0018).

A prerelease such as 1.7.0-beta1 (see [RELEASES.md](RELEASES.md)) keeps the
label out of the bundles, whose `CFBundleShortVersionString` is three integers. Pass the
labelled version to `package-macos.sh`, which accepts only the bundle's
version with an optional `-label`, and to `package-ota.py --mac-version`.
Velopack orders it before the final version, and `prune-releases.py` reads
the package version from the portable's `sq.version`. Mark its GitHub
release as a prerelease.

GitHub's Mac package and the site's are two builds of the same commit
(ADR 0021, ADR 0023). Before building, export the policy on the reference
Mac with Settings › 文件保护 › 导出策略 and copy
`~/Downloads/Muster File Protection Policy.json` to the build Mac, outside
the repository. Build and package once without
`MUSTER_FILEGUARD_DEFAULT_POLICY` for the GitHub release, and once with it
naming that file, for the site: in the environment of `install-mac.sh` (or
as a setting on the `xcodebuild` command line) and of `package-macos.sh`.
Notarize both. The site gets that second run's portable, `-full.nupkg` and
feed; the GitHub release gets the first run's portable.

After publishing, append the new version and its stamped commit to
`released-commits.txt`. A version number alone proves nothing about content:
1.0.20 was built from a line that never received 1.0.16–1.0.18.

The Windows shell calls
`muster_desktop_update_startup()` before creating windows/runtime, renders
`DesktopUpdateView` in Settings › Updates, sends `DesktopUpdateAction` (and
`AUTO_ON`/`AUTO_OFF` from `HKCU\Software\Muster\Desktop\AutomaticUpdates`),
stops its own daemon on `PrepareDesktopUpdate`, and answers the effect. On
`FinishDesktopUpdate` it exits when `exit=true`, otherwise restarts the daemon.
These are OS lifecycle callbacks; verification and update decisions stay in
Rust.

Use `src/muster/deploy/desktop/package-windows-msi.ps1` on x64 Windows.
Supply `-Version`, `-Wix` (WiX 3.14), fresh `-OutputDirectory` and
`-PublishDirectory` paths and `-Certificate` (public DER certificate
for the installed signing identity). The script builds Release from
source, signs and verifies the MSI and versioned bootstrap script with
SignTool, copies corresponding sources and writes `msi.win-x64.json`.
Transfer the staged files to the release Mac. Run `sign-feed.py` with
the feed path and `--key` there. It checks the adjacent MSI against
the feed before signing. Keep the MSI, sources, bootstrap and checksums
together. Never publish local runtime reuse builds or Debug artifacts.

For an explicitly authorized managed-client update without Authenticode,
build Release with `build-msi.ps1`. A trusted `-MediaDirectory` may supply
the media build with both corresponding source ZIPs. The terminal archives
still pass the pinned checks. Use the resulting versioned Release directory
for both commands below. Transfer it to the release Mac with only the MSI,
its sources and the JSON. Do not distribute a bootstrap script in this mode.

```sh
python3 msi-feed.py "$dir" --version "$version" --managed-only
python3 sign-feed.py "$dir/msi.win-x64.json" --key "$key" --managed-only
```

Keep the versioned MSI and its corresponding sources under `desktop/`.
Verify the uploaded SHA-256 before replacing `msi.win-x64.json.sig` and
then `msi.win-x64.json` there. Retrieve both files from the fixed HTTPS
source and compare them with the signed copies. A missing feed is a
publication failure. This option never changes the service trust checks.

### Test versions for Windows

The key is made once, on the PC that builds test versions, by the owner in
their own PowerShell 7 window. Windows asks for a new PIN. The private key
stays in that PC's TPM; the script writes the public half to
`test-public.pem`, which is committed. The script stops if the TPM would
sign without the PIN, or if it already holds a key of that name that the
source tree does not name. The channel works on a PC from the first build
with that file.

```powershell
src/muster/deploy/desktop/test-feed.ps1 -CreateKey
```

For each test version, build Release with `build-msi.ps1` and a
`-MediaDirectory` that has both source ZIPs, as for a managed-client update.
A build with reused local runtimes (`local-build.txt`) is refused. Then sign;
Windows asks for the PIN:

```powershell
src/muster/deploy/desktop/test-feed.ps1 -Directory $dir -Version $version
```

Publish the MSI and its sources, then `msi.win-x64.test.json.sig`, then
`msi.win-x64.test.json` under `desktop/`. The release feed stays as it is.
Never replace an MSI that is already there.

Signing adds the version to `src/muster/deploy/desktop/test-versions.txt`.
Commit that line to a branch that reaches `main`. A PC on a test version
takes only a higher one, so `msi-feed.py` refuses a later test version or
release that is not above it, and `desktop-version.py --stamp-next` asks for
a new baseline in `build_number`.

The product label uses year.month.day. It stays at 26.12.28 until the
next explicit release milestone
in `scripts/desktop-version.py`. The shared build number continues to advance
with first-parent integrations. The release record for build 360 and the
following review add-on shipped no app binaries. The next app integration
uses 361. The candidate label
`26.12.25.fix` keeps numeric bundle version `26.12.25` and build 361.
The private 26.12.26-fix.362 package uses 26.12.26 (362). The Mac
candidates and the registered-device iOS OTA consumed builds through 370
on a side branch. The stable 26.12.26 integration uses 371 and subsequent
first-parent integrations advance from there. Private AX and receipt
verification used builds through 374. The combined 26.12.27 build starts
at 375. Private delivery and focus verification used builds through
382. The stable 26.12.27 integration resumes the first-parent count at 383.
Private Mac verification used builds through 397. The 26.12.28 integration
starts at 398.
A prerelease
on the same numeric version as the stable feed sorts below it, so the
updater can replace a newer local build with an older stable build. Use
a higher numeric version for local candidates with updates enabled.
Do not republish an existing Velopack version. Build 344 was used for a local
validation package. The first 26.12.13 integration uses 345. Build 335 was published from the local
1.9.7 release line. The main merge resumes at 336 and increments from
there without renumbering the tag. Build 307 is already spent. The Windows
assembly uses the Apple `CURRENT_PROJECT_VERSION` as its fourth field.
The desktop displays `version (build)`.
`scripts/desktop-version.py --stamp-next` stamps both projects. Check
them with `--check` after committing. The CLI and daemon report the same
product version. The MSI ProductVersion, filename and signed manifest use
`major.minor.build` with that same Apple and Windows build number.
For example, desktop 1.9.4 (308) uses package 1.9.308, assembly 1.9.4.308
and executable FileVersion 1.9.308.0. Check both the MSI and the file
version against the prior package before publishing. Use the package
version for `msi-feed.py`.

An administrator runs the [bootstrap](../src/native/windows/README.md)
once, including for a machine previously installed from ZIP. Each new
build must advance the Windows Installer version. The MSI upgrades the
prior product in one transaction, preserves the registered account and
keeps the managed application path stable.

Publish package files first, then signed feed and signature. A transient
feed/signature mismatch fails closed and is retryable. Keep the private key
outside the repository and site. Existing plain `.app` installations need a
one-time signed Velopack portable-bundle installation to bootstrap metadata
and the updater. Building or signing alone does not prove a live update.

For attended portable-bundle installation, keep the Rust desktop-update lease
open through the daemon stop and replace only the verified app bundle. For an
existing, matching system LaunchAgent ([ADR 0018](adr/0018-mac-app.md)), stage
`src/native/apple/MusterApp/scripts/update_launchagent.py` with the installer.
Save its `current-pid` output before bootout. After exchange, run
`python3 update_launchagent.py restore "$old_pid"` inside the same target-owned
job, then verify the build and identity through RPC. If the UI was closed,
leave it closed. If it was open, restore it through normal Launch Services.

For legacy installations that rely on the GUI to register the daemon, start
with normal Launch Services. A background `open -g` can leave the process alive
without materializing the SwiftUI window task that registers musterd. If the
expected daemon/socket is still absent after a
bounded initial wait, issue **one** normal `open /Applications/Muster.app`, then
wait for the expected daemon version, unchanged identity, relay and Vnet. Do not
infer startup from `open` returning zero, loop GUI relaunches, force launchd, or
repeat installation when only post-install verification is incomplete. A
protected-session refusal still stops installation before bundle replacement.

Two conditions look alike here and are not the same. Launch Services needs a
moment to pick up a replaced bundle and returns -609 until it has; that is why
`MusterApp/scripts/install-mac.sh` retries `open` at the same point. The "one
`open`, no relaunch loop" rule is about a *launched* app that fails to
materialize its window task and register its daemon. So wait long enough before
the single launch (ten seconds; three is too short) and do not relaunch
afterwards. A script that treats the two as one condition
either launches too early and stops, or relaunches when it must not.

A normal `open` can also reach the daemon rather than the app. `musterd` holds
a Launch Services record under the app's bundle id
([ADR 0018](adr/0018-mac-app.md)). While the daemon runs, `open`, the Dock and
Finder resolve to that record, even when an app process is running. A current
daemon passes the request on: it forwards it to the running app or starts one
with `open -n`. A daemon built before that change (archived ADR 0185, see
[docs/adr/archive/](adr/archive/0185-the-daemon-hands-launch-requests-to-the-app.md))
drops the request, so no window appears. On such a Mac, when the daemon is
running and the app is not, make the single launch
`open -n /Applications/Muster.app`.

Do not drive a fleet installation over the Vnet address. Stopping musterd tears
down the virtual network, so an SSH session addressed to a member's `192.168.13.x`
address is cut at the daemon stop, mid-script. The Mac can be left with a
replaced bundle, no running daemon and no route back. Address each member by an
address that does not depend on Muster. If no independent route is reachable,
stage and verify all inputs, then submit a one-shot installer to the target
user's GUI launchd domain; `scripts/install-staged-macos.py` does this, keeps
the previous app until a paired Mac confirms the new one, and restores it on
failure. Confirm submission and retain durable
local results; the job must own the complete stop/replace/start sequence without
an SSH-session dependency. Never replay an unknown outcome. If the daemon does
not recover, report it as unverified and use independent physical recovery.
`launchctl asuser <uid> open` is not an alternative from such a session; it needs root and fails with "Could not switch
to audit session".

`xcrun stapler validate` can also fail transiently on a bundle whose ticket it
must fetch from Apple, while `spctl -a -t install` on the same bytes reports
"accepted, source=Notarized Developer ID". Treat a single stapler failure as
inconclusive, re-check with `-v` and against `spctl`, and never weaken the gate
to get past it.

For a provider send acceptance through the bundled CLI, `muster send` and
`muster messages` need the **full** session id. `muster agents` prints ids
truncated to eight characters and a truncated id returns `NotFound`, which reads
like a missing session rather than a malformed argument; the full ids come from
the `agent_list` RPC. Only sessions whose `native_app` column is set can be
addressed, a session listed with `none` returns the same `NotFound`, and the
listing can show a session that no longer exists. The CLI addresses only its own
daemon, so a cross-device send is not reachable this way.

Release destination: connect as `${MUSTER_RELEASE_HOST}`
over SSH port `${MUSTER_RELEASE_SSH_PORT}` and publish to `${MUSTER_RELEASE_ROOT}/desktop/`, served at
the fixed HTTPS source above. Subsequent Mac releases use this distribution
path. The publisher keeps only the latest installable release. Each notarized
Mac release also publishes its Velopack update: first the
`Muster-<version>-osx-arm64-full.nupkg` from the same `vpk pack` run as the
portable (its app must have the notarized portable's CDHash, so the bytes it
installs are the notarized ones even though the ticket is stapled only to the
portable), then
`releases.osx-arm64.json` and its `.sig`. Verify public downloads and the feed
signature after publishing. The separate iOS OTA directory is
`${MUSTER_RELEASE_ROOT}/ios/`; it must not be overwritten by desktop packaging.
The unified download page is `https://${MUSTER_OTA_HOST}:8443/muster/`. Its source is
`package-ota.py`'s generated `index.html`, which includes both the Apple-silicon
Mac download and registered-device iOS installation. For coordinated stable
releases, pass `--windows --android` to `package-ota.py` to include the
Windows x64 MSI and the release-signed Android APK. Mirror GitHub's
`desktop/Muster-<version>-x64.msi`, `desktop/Install-MsiChannel-<version>.ps1` and `android/Muster-<version>-android.apk`
on the site with a `SHA256SUMS` in each directory. Verify these downloads
before switching the page. Omit a flag if that package is unavailable.
The page shows the latest
versions and links to the fixed `manifest.plist` and `Muster.ipa` aliases.
It does not send visitors to an independently older TestFlight release.
On the server, `${MUSTER_RELEASE_ROOT}/index.html` links to `ios/index.html`, and
`desktop/index.html` links to `../ios/index.html`. All entry pages and artifacts
use `Cache-Control: no-store, no-cache, must-revalidate, max-age=0`; install
`MusterApp/deploy/nginx-ios.conf` and reload nginx when changing this policy.

The iOS manifest still binds its asset to the exact hash-named IPA. Promote
files in this order: packages (nupkg, hash-named IPA, HAP), hash-named iOS
manifests, fixed aliases, `SHA256SUMS`, the feed with its `.sig` and
`version.json`, then the pages. Read each one back over HTTPS and match its
digest. Publish
all six packager outputs. Historical hash-named manifest URLs redirect to the
latest fixed manifest, including links from a previously opened page. Old IPA
and desktop package URLs return 410 after removal. Never serve different bytes
under an existing hash-named package URL.

Superseded files are removed only with the owner's explicit approval of the
exact list. After verifying the new public aliases, run the script in
`MusterApp/scripts/` without `--apply`; it is a dry run by default and prints
each file it would remove:

```sh
python3 prune-releases.py ${MUSTER_RELEASE_ROOT}
```

Show that list to the owner. An automatic approval is not the owner's. Once the
owner approves it, repeat the dry run immediately before deleting, check that
it prints the same list, then run:

```sh
python3 prune-releases.py ${MUSTER_RELEASE_ROOT} --apply
```

Until the owner approves, the superseded files stay. The script checks current
IPA hashes/build and desktop version before removing superseded
packages/manifests. It also removes an old
macOS feed and its metadata if no feed for the latest portable version was
published. Missing signing credentials must not leave an older version offered
as the current update. In that case in-app updates are unavailable; the signed
latest portable download remains available. Do not retain publisher backups of
old releases. These latest-only rules supersede retention in historical records.
Retired version-page bookmarks redirect to the latest download page, and their
`install.plist` links redirect to the current iOS manifest.
Public acceptance follows the actual page install link through the manifest to
the IPA, checks both package versions/hashes and cache headers, and verifies that
old manifests resolve the latest build and old packages cannot be downloaded.

Each macOS publication also publishes a corresponding iOS build, unless the
user explicitly requests otherwise. Report the two platforms separately.

## Acceptance boundaries

The macOS UI and shared updater are implemented. Installed acceptance of the
hourly unattended update on a Mac in use is open. The Windows shell wiring and
the MSI service are implemented in source. Machine adoption, a signed
standard-user upgrade and rollback still need installed verification
([ADR 0021](adr/0021-updates-and-distribution.md)). The first signed HarmonyOS
install manifest and device acceptance of the phone reminders are open.
Cross-platform SDK support is not a Windows end-to-end acceptance result.

Dated release records from 2026-09-29 (desktop 1.0.15) to 2026-10-26
(1.0.94) are in [validation/DESKTOP-RELEASES-2026-09-29-TO-10-26.md](validation/DESKTOP-RELEASES-2026-09-29-TO-10-26.md).
Later releases are recorded in [RELEASES.md](RELEASES.md); add new ones there, not here.
