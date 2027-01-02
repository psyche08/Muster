# ADR 0021: Updates and distribution

- Date: 2026-12-18
- Status: Accepted
- Domain: updates-distribution
- Fact document: [DESKTOP_UPDATES.md](../DESKTOP_UPDATES.md)
- Related: [ADR 0001](0001-repository-process.md), [ADR 0018](0018-mac-app.md), [ADR 0019](0019-windows-app.md), [ADR 0020](0020-mobile-apps.md), [ADR 0022](0022-diagnostics.md)

## Context

This record covers how a Muster release is numbered, built, published and
installed, and how each installed app learns of a newer one. macOS updates
itself through Velopack. Windows uses a per-machine WiX MSI and a demand-start update service. iOS is installed from a registered-device OTA page or
TestFlight. Android and HarmonyOS packages are attached to the GitHub release.

Several forces shape it:

- An update restarts musterd. That stops CLI agent turns, closes remote
  desktop sessions and tears down the virtual network, which may be the link
  an operator uses to reach the Mac.
- Trust in a package must not depend on the download host. The app verifies
  a signed feed with a key compiled into it.
- One operator builds every release on their own machines, from one commit.
- Phones cannot replace their own app.

Release-by-release records live in [docs/RELEASES.md](../RELEASES.md). This
record consolidates the archived records listed under "Records it replaces".
It also keeps the lasting rules that release records stated; those records
are summarized in RELEASES.md and archived under their old numbers, and the
bullets that come from them cite those numbers.

## Decision

- Compile private OTA and HarmonyOS host names into configured builds.
  The desktop feed and iOS use the same host. Keep the signed-feed key,
  transport and fixed path checks independent of these inputs. Without the
  corresponding host, skip private network access. Public GitHub release
  discovery is independent.

### 1. Version numbers

- `scripts/desktop-version.py` derives the desktop version from history. It
  counts first-parent commits after the integration anchor, adds the count to
  120 for the product number (three digits with decimal carry, so 120 is
  1.2.0) and to 139 for the Apple build number. On `main` the count continues
  from the main baseline at distance 24. (was 0359, 0372)
- The first integration after a product milestone takes the selected
  product version. Historical milestones advanced the patch on subsequent
  integrations. From the 1.9.4 correction onward the product version stays
  fixed until the next explicit milestone. Starting with 26.12.13,
  store year.month.day labels as dotted strings so multi-digit components do
  not carry into the next component. Milestones live only in
  `scripts/desktop-version.py`. A milestone or anchor counts only when it is
  on the first-parent line of the commit being stamped; a branch whose
  first-parent line lacks it keeps its numbers. (was 0359, 0372, 0402, 0403,
  0407, 0453)
- The shared Apple and Windows build number keeps the full integration distance, so it only
  increases across milestones and platforms. The first-parent line that
  incorporates the separately stamped 1.9.7 release resumes at 336 on
  the integration commit. Histories without that commit retain the
  previous calculation. The first integration of 26.12.13 skips the
  already installed validation build 344 and starts at 345. The release
  record merge for 26.12.25 build 360 and the following review add-on
  produced no app binaries. Count from the add-on merge at 360 so the
  first fix integration takes 361. Private Mac builds and the iOS OTA
  on the release branch used numbers through 370. The stable 26.12.26
  integration starts at 371. The combined 26.12.27 integration resumes
  at 375 because private desktop validation consumed builds through 374.
  (was 0402, 0403, 0407, 0453)
- Different sources may share a marketing version. Never reuse a build
  number or a published update package version for different source.
  The updater offers only a strictly newer package version:
  Velopack runs with downgrades off, and the MSI selector skips an equal or
  older MSI. (was 0050, 0057, 0081, 0085, 0138, 0152, 0166, 0403)
- The owner kept 1.9.4 after targeted installations and Windows updates
  had carried 1.9.4 to 1.9.6 (builds 301 to 303). `PRE_194_RESTAMP`
  starts the correction with build 307. Apple clients on higher versions
  require manual installation. Windows compares the MSI version (`5).
- A targeted installation is not a release. Its build number is above every
  build already installed on the owner's Macs, so no installation is a
  downgrade. `src/muster/deploy/desktop/released-commits.txt` lists published
  versions only, each with its stamped commit. (was 0057)
- `--stamp-next` writes the next version into the Windows project, the
  XcodeGen source and the generated Xcode project before the release commit.
  `--check` verifies them at `HEAD`. A rebase means recomputing. (was 0359)
- `project.yml` is the only source of the Mac project's version.
  `install-mac.sh` runs `xcodegen generate` and fails when the committed
  `project.pbxproj` no longer matches, printing the diff. (was 0121)

### 2. Building and publishing

- The operator builds both Apple artifacts on their own workstation from one
  clean, merged commit. macOS is signed with the local Developer ID and
  notarized; iOS is signed for registered devices. (was 0144, 0327)
- The desktop feed's private key stays on the Mac that holds it, outside the
  repository and the site. The package and feed travel to the key for
  signing; the key does not travel. No script or agent copies it;
  `sign-feed.py` takes it only as `--key`. (was 0089, 0144, 0166)
- One exception is on record. For 1.9.0 the owner made a copy of the key on
  a second Mac, and the 1.9.0 and 1.9.1 feeds were signed there. That was
  the owner's own decision, not a precedent. Later records say only that
  the feed was signed on the release Mac. Whether the copy still exists is
  not recorded; until the owner says otherwise, both Macs hold the key.
  (was 0512, 0518)
- Every macOS publication also publishes the matching iOS build, unless the
  owner explicitly asks otherwise. 1.9.0 and 1.9.1 were published for the
  Mac only, and their records name no such request; 1.9.3 returned to the
  rule. (was 0081, 0166, 0182, 0512, 0518, 0541)
- Every Mac package on the download site or a GitHub release is the Velopack
  portable built by `src/muster/deploy/desktop/package-macos.sh` with
  `vpk pack`, from the same run as the published `-full.nupkg` and feed. A
  plain Xcode build or an `install-mac.sh` bundle is never published. The
  publisher checks that the zip holds `UpdateMac` and
  `Contents/Resources/sq.version` with the package version. (was 0457)
- GitHub's Mac package and the site's are two notarized builds of the same
  commit and version. GitHub's carries no default file protection policy;
  the site's carries the policy exported on the owner's reference Mac (ADR
  0023). The feed and `-full.nupkg` come from the site build's `vpk pack`
  run, and the feed serves every installation, so a Mac installed from
  GitHub takes the site's build at its next automatic update. (amended
  2026-12-21)
- Publication to the update site goes in this order: packages (portable,
  `Muster-<version>-osx-arm64-full.nupkg`, the
  `Muster-Host-Sources-macos-<arch>-<prefix>.tar.gz` that
  `package-macos.sh` copies beside them, hash-named IPA, HAP), hash-named
  iOS manifests, the fixed aliases, `SHA256SUMS`, the feed with its `.sig`
  and `version.json`, then the pages. A client therefore never sees a feed,
  manifest or page that names a missing file. Every file is read back over
  HTTPS and matched by digest. (was 0088, 0089, 0138, 0166, 0523, 0541)
- The `.nupkg`'s app carries the notarized portable's CDHash, so the bytes
  it installs are the notarized ones. `sign-feed.py` checks every listed
  package and verifies its signature against the compiled-in public key
  before it writes the `.sig`. (was 0088, 0089, 0166)
- The download page shows a card only for a package the publisher staged.
  Package file names carry the version, each directory carries a
  `SHA256SUMS`, and a package mirrored from GitHub matches GitHub's bytes
  exactly, checked before the page switches. (was 0466, 0487)
- A GitHub release is created as a draft with its assets. Their digests are
  checked against the local files, and only then is it published. A Mac
  release attaches the host source archive its app's notice names (ADR
  0016). That archive stays on the site and on GitHub as long as any
  offered package names it. (was 0541; amended 2026-12-21)
- A private candidate that must stay installed with updates enabled uses
  a numeric core above the stable feed. The updater compares package
  versions, so a larger bundle build number alone cannot protect it.
  A prerelease label belongs to the package, not the bundle: the package
  version, Git tag, GitHub release and page say `1.7.0-beta1`, the bundles
  say `1.7.0`. The GitHub release is marked prerelease, phone reminders
  ignore it, and no phone packages are attached. The site keeps one
  latest-only feed, so installations with automatic updates take a
  prerelease. (was 0453)
- Superseded files leave the site only with the owner's explicit approval
  of the exact list. `prune-releases.py` is a dry run by default and prints
  that list. Immediately before `--apply` the dry run is repeated, and it
  must produce the same list. An automatic approval is not the owner's.
  Until the owner approves, the old files stay. (was 0050, 0059, 0081, 0143,
  0182)
- The default Xcode Cloud workflow archives `MusteriOS` for App Store
  distribution without a TestFlight External Testing post-action. External
  beta submission happens only for a build the operator selects explicitly; a
  request to build does not authorize it. No internal-testing action is added
  in its place. The setting lives in App Store Connect and must be read back
  there. Cancelling old runs is a separate operation. (was 0024, 0059)
- The Android APK and HarmonyOS HAP are assets of the same GitHub release, as
  `Muster-<x.y.z>-android.apk` and `Muster-<x.y.z>-harmonyos.hap`.
  `src/muster/deploy/phone/publish-github.py` attaches them. It refuses a tag
  that is not `v<x.y.z>`, a missing, draft or prerelease release, a version
  mismatch, and an unsigned or debug-signed APK. It uploads packages first,
  then the merged `SHA256SUMS`, then compares GitHub's digests. Without
  `--publish` it only checks. (was 0419)
- The Android release build signs with the key named by the properties file
  in `MUSTER_ANDROID_SIGNING`, kept on the release Mac. Without it the APK is
  unsigned and the publisher refuses it. (was 0419)
- `src/muster/deploy/phone/harmonyos-manifest.py write` derives the HarmonyOS
  install manifest from the release HAP; the owner signs it with Huawei's
  tool and the HAP's key, which the script never sees. `check` refuses a
  manifest that does not match the HAP, is unsigned, or cannot be read the
  way the reminder reads it. The HAP and icon are mirrored before the
  manifest, and all three before `publish-github.py --publish`. (was 0535)

### 3. The macOS updater

- Shared Rust owns update state, policy, transport and validation
  (`muster-app-core/src/desktop_update`). The shell renders
  `DesktopUpdateView` and performs OS callbacks; it cannot supply a package
  URL, hash or path. (earlier than the archived records)
- The feed `releases.<channel>.json` is signed with P-256/SHA-256 over the
  UTF-8 file name, LF and the exact JSON bytes. The public key is compiled in
  from `desktop_update/release-public.pem`. The private key lives outside the
  repository with mode 0600 and is never uploaded. `sign-feed.py` signs and
  checks every listed package against the compiled key. (was 0088)
- The key was replaced for 1.1.10. Earlier builds trust the old key and can
  only move forward by installing a portable by hand. (was 0088)
- Fetches use DoH only and verified HTTPS, with no system DNS, proxy or
  redirect, and bounded sizes. Only full packages are used. Package ID, plain
  file name, SHA-256 and exact size are checked after download and again
  before applying. Downgrades and automatic apply on startup are off.
  (earlier than the archived records)
- Before stopping the service, Shared Rust takes a local-only update lease
  from musterd. Its console fence waits up to 18 seconds for operations in
  flight, then blocks new console writes. A failed lease leaves the daemon
  running. (earlier than the archived records)
- The Mac's standing unlock (ADR 0004) is not an operation in flight and has
  no end of its own. The fence ends it: operations already running under it
  finish, the Mac relocks, and only then is the lease granted. It may start
  again after its delay if the update does not go ahead.
- Preserve focus on macOS. AppKit reports whether Muster remained active
  across preparation. Only a positive result permits Velopack's ordinary
  restart. Otherwise apply with restart disabled and have Launch Services
  reopen the installed bundle hidden without activation after UpdateMac
  returns. Local replacements, staged installations and rollback use the
  pre-stop foreground executable, defaulting to a hidden launch if it
  cannot be read. After the GUI exits, background launches request a
  new instance to avoid the daemon's foreground reopen handoff (ADR 0018).
  Skip a staged background reopen if the GUI is already running.
- Automatic updates are on by default. The shell stores only the on/off
  choice and sends it as `AUTO_ON` or `AUTO_OFF`. `desktop_update::auto`
  checks two minutes after launch and then every hour, downloads an available
  update at once, and installs it as soon as no work is in progress. (was
  0088, 0417)
- "No work in progress" has two halves. The core's guards
  (`State::can_update_unattended`) hold: no send, terminal attachment, Locked
  Use, presence prompt or privacy cover. A locked screen does not block. And
  musterd grants the unattended lease: it refuses
  `DesktopUpdateLeaseRequest.unattended` with `BUSY`, before taking the
  console fence, while a member's remote desktop session or a CLI agent turn
  with a live child is running. (was 0417)
- A refused or held-back install shows the status `deferred`, keeps the
  download and retries every 60 seconds. The Settings Install button sends
  `unattended = false` and is not deferred, but needs an unlocked screen. An
  unattended install that fails after stopping the service waits for the
  next check. (was 0088, 0417)
- A failed check, download, install start or install writes one `warn` line
  to `app.log` with the text Settings shows. A deferral is `info`; a check
  that finds nothing logs nothing. (was 0458)

### 4. Installing a Mac by hand or remotely

- `install-mac.sh` waits for the app to exit before replacing it: it polls
  every 0.5 s, sends SIGKILL once at 5 s, and at 10 s exits 1 without
  touching `/Applications/Muster.app`. The daemon's `launchctl bootout` comes
  after the wait. (was 0122)
- A remote installation prefers a route that does not depend on Muster.
  Bundle replacement is never driven inside an SSH session carried by the
  virtual network, because stopping musterd cuts it. (was 0050, 0144)
- Otherwise the operator stages and verifies all inputs, then submits a
  one-shot job to the target user's launchd domain. The job owns the whole
  stop, replace and start sequence and records progress locally. The
  operator confirms the job was accepted before disconnecting, never replays
  a job whose result is unknown, and treats an unreachable target as
  unverified. (was 0144)
- `scripts/install-staged-macos.py` runs that job. It checks both bundles and
  the system LaunchAgent, keeps a verified copy of the installed app on the
  same volume, and starts a 60-second deadline at replacement. Success needs
  a new daemon PID with the intended build stamp, identity and running app,
  and a fresh device-info call from a designated paired Mac, bound to this
  attempt. On a missed deadline or failure it restores the previous app and
  its services. The copy is removed only after confirmation. (was 0353,
  0355)

- A Mac is installed from the published Velopack portable. A plain
  `install-mac.sh` bundle has no updater metadata, so the signed feed cannot
  reach it; it is for development only. (was 0138)
- Macs are installed one at a time. After the bundle is replaced, the
  operator waits about ten seconds, runs `open` once and then checks; a
  launched app that fails is not relaunched. A single `xcrun stapler
  validate` failure is inconclusive and is re-checked with `spctl`; it is
  never a reason to relax the gate. (was 0050)
- Publication, installation and acceptance are separate results. An OTA
  publication is not an installation, and an installation is not
  acceptance. (was 0143, 0166)

### 5. Windows

- From the 1.9.4 correction the MSI ProductVersion, package filename and
  signed feed use `major.minor.build`. The executable FileVersion must
  follow the same sequence with a trailing zero. Windows Installer costs
  the component before removing the previous product and can skip a lower
  file version. The app assembly, daemon and CLI keep the product label.
  The first-parent history already accounts for withdrawn build 307.
  Never overwrite an earlier MSI or weaken the service comparison.
- Debug and Release use one x64 WiX MSI product family. Each version has
  its own product code. A major upgrade removes the prior product inside
  the new installation transaction. Keep the account, console task, data
  and stable managed path. Installing never grants Agent access or changes
  identity or SSH policy. Development fixtures remain uninstalled.
- An administrator authorizes the initial machine install, migration from
  ZIP, and any local build outside the release trust chain. A local build
  needs explicit digest approval. Never let an account submit a file for
  SYSTEM installation. Debug does not enter the production feed.
- WiX registers MusterUpdate as demand-start LocalSystem. The enrolled
  account may start and query it. The service independently verifies
  the signed msi.win-x64.json feed with the compiled release key, requires
  a newer version and stages the complete MSI in protected storage.
  A requested digest only constrains selection. The service accepts no
  URL, file path, install switches or package bytes.
- Shared Rust retains the user preference, hourly check, idle lease, daemon
  stop and refusal handling including the four-hour busy backoff. The user
  waiter requests apply only after the GUI exits. A protected worker
  rechecks the signed feed, installed version and package digest and runs
  Windows Installer after the service exits, so MSI can replace the
  service itself. Only the original user reopens the GUI.
- Test versions reach a Windows PC through the same path without a UAC
  prompt for each one, but only where an administrator allows them. They
  have their own feed, `msi.win-x64.test.json`, in the same directory and
  their own compiled-in key. The signature covers the feed's file name, so
  neither key can sign for the other channel. The rules for the MSI, the
  strictly newer version and the service's arguments are the same.
- The permission is the key `HKLM\SOFTWARE\Muster\TestUpdates`, off when
  absent. Settings › Updates starts the installed `muster-update.exe`
  elevated to create it. That option takes only `on` or `off`: no key,
  address or file. The key's protected ACL gives SYSTEM and administrators
  everything, lets every account read it and lets the enrolled account
  delete it, so turning it off needs no approval. No package creates it, and
  a build without a test key refuses to. An upgrade keeps it and a completed
  removal of Muster removes it.
- The app and the service each read the permission whenever they act: the
  app right before it closes for the installation, the service again right
  before it installs. A staged test version is refused once the permission
  is gone. The highest version of the accepted feeds wins; of the same
  version, the release. A feed that cannot be read, or a version that cannot
  be downloaded or failed on this PC, never hides what the other feed offers.
- The test key lives in the TPM of the PC that builds test versions.
  `test-feed.ps1` creates it there as non-exportable, with a PIN that
  Windows asks for at every signature. Before it names the key and before
  each signature it checks that the key refuses to sign silently. It never
  adopts a key it finds. Each publication is the owner's decision, as for a
  release. An empty `test-public.pem` means that the build has no test
  channel, and Settings does not offer it.
- Test versions and releases share one number sequence, and a test version
  built on a branch can be numbered above `main`. A signed test version
  spends its number: `test-versions.txt` records it, and `msi-feed.py` and
  `desktop-version.py` refuse a later number that is not above it. PCs on
  that test version would not take such a release.

### Experimental GPUI desktop viewer

The standalone viewer can coexist with a shipping installation. Replacing
the latter would also replace a service that the viewer does not own. Use
the separate `MusterGPUI` package ID and per-architecture `gpui-` channels
listed in [Desktop updates](../DESKTOP_UPDATES.md#experimental-gpui-viewer).
The shell identifies its product at startup. AppCore checks the installed
manifest and executable, requires the portable layout on Windows and keeps
this choice through verification and apply. No MSI detection, MSI policy
change or fallback to the shipping feed is allowed for the viewer.

Reuse the signed full-package protocol, transport, release public key,
automatic schedule and local lease. Bind the package name to the version
and channel. Validate both package manifests and the viewer architecture
before signing. A local build produces unsigned feed input only. Shipping
version numbers, installers and release jobs remain independent.

AppCore stores the viewer's automatic update choice in its private cache.
An open desktop session blocks desktop restarts. After acquiring the lease,
recheck the viewer's work and defer while a local editor is busy. Replace
only the viewer while leaving musterd running. Preserve macOS background
and menu bar mode on relaunch, including recovery after a failed apply.

### 6. Phone update reminders

- Phones do not update themselves. Shared Rust's `app_update` checks at
  launch and on return to the foreground, at most once an hour, and keeps its
  state in `app-update.json`. TestFlight installations never check. (was
  0417)
- iOS reads `version.json` from its OTA directory and reminds when `build` is
  greater than the installed build. **Update** opens the fixed OTA page. The
  URL is compiled in, so the file is unsigned: a forged file can only show
  the reminder. `package-ota.py` writes it. (was 0417)
- Android and HarmonyOS read the repository's GitHub releases, ten a page,
  newest first, at most five pages and 1 MiB. They take the highest
  `v<x.y.z>` release that is not a draft or prerelease and carries this
  platform's uploaded package, and compare it with the installed version
  name. **Update** opens that release's page, built from the compiled-in
  repository and the checked version. (was 0419)
- A reminder appears at most once per published version per local calendar
  day. `shown_releases` keeps the day's last 16. A record from before this
  rule counts its day for every release. (was 0535)
- On HarmonyOS, once a newer release is found, the core reads that version's
  install manifest from the update site's standard-port host. If it names
  this app, that version and that host and carries a non-empty `sign`,
  **Update** opens `store://enterprise/manifest?url=<encoded manifest URL>`.
  The system's installer verifies the signature; the core does not. If the
  link does not open, or there is no usable manifest, the release page
  opens. (was 0535)
- Shells only render the prompt (`ViewModel.app_update`) and send
  `Intent.app_update_action`. Cadence and throttling stay in Rust. (was 0417)

## Alternatives

- Install after 15 minutes of HID idle. Replaced: a Mac in use never updated,
  and releases took hours to arrive. (was 0088, 0417)
- Restart at once, whatever is running. Rejected: it kills CLI turns and
  closes remote desktops mid-use. (was 0417)
- Count work in progress in the app core. Rejected: CLI children and remote
  desktop sessions live in musterd, which grants the lease anyway. (was 0417)
- Diff the generated Xcode project before regenerating it. Rejected: it would
  compare against the previous build's output, not `project.yml`. (was 0121)
- Running every Windows setup interactively would require administrator
  access for each update. Keep elevation at bootstrap and authorize later
  releases through the service. (was 0233, 0240)
- A per-user Windows install directory. Replaced by Program Files: code that
  LocalSystem services run must not be writable by the account. (was 0240,
  0310)
- Cumulative MSP patches bind elevation to a certificate and require every
  baseline to be retained. A separate ZIP installer in SYSTEM would duplicate
  Windows Installer rollback and service management. (was 0444)
- Sign test versions with the release key. Rejected: every test build
  would travel to the release Mac, and a mistaken feed would reach every
  Windows installation instead of the PCs that asked for it.
- Install test versions with a UAC prompt each. Replaced: the owner tests
  on PCs nobody sits at, and a habit of approving prompts is worse than one
  approval with a stated meaning.
- Let the administrator register any public key. Rejected: the approval
  would then depend on reading a key, and any program of the account could
  offer its own.
- Allow test versions with a setting of the account. Rejected: any program
  of the account could then widen what a SYSTEM service installs.
- Sign the phone version file. Rejected: a second release key on phones, for
  a file that can only open a fixed page. (was 0417)
- Prune superseded files as soon as the new aliases verify. Rejected: a
  deletion from the public site cannot be undone, so the owner approves the
  exact list each time. (was 0050, 0059, 0143)
- Re-sign the feed wherever a release is built. Rejected: the key would
  spread to every build machine. The feed travels to the key instead. (was
  0089, 0144)
- Install the HarmonyOS HAP from the GitHub release. Not possible: a phone
  cannot install from the release page, and GitHub assets redirect to
  another host, which the installer refuses. (was 0535)

## Consequences

- An automatic install restarts the app and daemon whenever nothing is in
  progress, even while the owner is at the Mac. Only the listed work defers
  it.
- Installations older than 1.1.10 need a manual portable install.
- Bootstrap requires an administrator. Unattended upgrades need a published
  signed feed and real Windows service and rollback acceptance.
- HarmonyOS installs through the designated-device installer work only on
  devices listed in the signing profile, with developer mode on, and last 90
  days. (was 0535)
- A release number depends on first-parent history. If another pull request
  lands first, the stamp check fails and the version must be recomputed.
  (was 0359)
- A reminder shown before the HarmonyOS manifest is published opens the
  release page and uses up that version's reminder for the day. (was 0535)
- On a PC that allows test versions, the test key counts as much as the
  release key: whoever can use it and publish to the site can run code as
  SYSTEM there. Using it takes the PC that holds it, its PIN and write access
  to the site. Other installations never trust it.
- The first build that knows the test channel must arrive as a release or
  with one approved installation. Replacing the test key, or losing it when
  the TPM is cleared, needs the same.
- Turning test versions off does not go back: the PC keeps its version until
  a newer release is published.
- Superseded files stay on the site until the owner approves a prune, which
  can be several releases later. Their URLs keep working until then.
- A key copy the owner makes is outside every check in this repository; only
  the owner can say where copies are.

## Verification

- `cargo test -p muster-app-core desktop_update` covers the policy, feed and
  MSI selection, including
  `an_unattended_lease_is_deferred_while_work_is_in_progress`.
- `cargo test -p muster-app-core desktop_update` also covers the test
  channel: which key counts for which feed, a package staged before the
  permission went away, and a broken feed or package beside a good one.
  `cargo test -p muster-local admin_switch` covers the permission's ACL.
  `test_msi_channel.py` covers the numbers that test versions spent.
- `cargo test -p muster-app-core app_update` covers the reminders, including
  `reminds_of_each_newer_build_at_most_once_a_day`,
  `pages_past_releases_without_the_package` and
  `only_a_signed_manifest_for_this_app_and_version_is_offered`.
- `crates/muster-app-core/src/update/tests.rs` checks
  `State::can_update_unattended`; `crates/musterd/tests/desk_service.rs`
  checks the daemon's deferral (`update_deferred_while_sending_or_occupied`,
  `update_deferred_while_pointing`).
- `python3 -m unittest discover scripts/tests`: `test_install_staged_macos.py`,
  `test_msi_channel.py`, `test_harmonyos_manifest.py`,
  `test_publish_phone_release.py`, `test_release_ancestry.py`.
- `python3 scripts/desktop-version.py --check` at a release commit.
- Open: installed acceptance of hourly unattended updates on a Mac in use; a
  signed MSI and an enrolled standard-user service upgrade; a device install
  from the signed HarmonyOS manifest (the first, for 1.9.4, was signed,
  checked and published on 2026-12-21); device acceptance of the Android and
  HarmonyOS reminders; a readback of the Xcode Cloud post-action setting;
  whether the copy of the feed key made for 1.9.0 still exists.

## Records it replaces

| Archived | Title | Outcome |
|---|---|---|
| [0024](archive/0024-cloud-external-testing-opt-in.md) | Make Cloud external testing opt-in | In force: §2; hosted setting not read back |
| [0088](archive/0088-unattended-desktop-updates.md) | Unattended desktop updates and a new feed signing key | In force: §2, §3; idle rule and cadence amended by 0417 |
| [0121](archive/0121-generated-xcode-project-follows-project-yml.md) | `project.yml` is the Mac project's only version, and drift is reported | In force: §1 |
| [0122](archive/0122-wait-for-the-app-to-exit-before-replacing-it.md) | Wait for Muster to exit before replacing its bundle | In force: §4 |
| [0144](archive/0144-local-release-and-independent-installation.md) | Local Apple release and independent installation jobs | In force: §2, §4; "no program backup" amended by 0353 and 0355 |
| [0233](archive/0233-windows-desktop-msi.md) | Windows desktop and MSI distribution | In force: §5 (install invariants); MSI-only distribution replaced by 0240 |
| [0240](archive/0240-windows-portable-distribution.md) | Distribute Windows as a per-user portable package | Replaced by §5, keep the protected installation path from 0310 |
| [0310](archive/0310-windows-elevated-release-updates.md) | Install Windows release files with UAC | Bootstrap only in §5 |
| [0327](archive/0327-native-desktop-release.md) | Build the desktop release from a shared main commit | Release record: shared-commit rule in §2 |
| [0353](archive/0353-supervised-macos-install.md) | Require peer confirmation for a remote-only macOS replacement | In force: §4 |
| [0355](archive/0355-peer-confirmed-staged-install.md) | Confirm a staged macOS installation from its paired viewer | In force: §4 |
| [0359](archive/0359-commit-derived-desktop-version.md) | Derive desktop release numbers from the integration history | In force: §1 |
| [0360](archive/0360-windows-installer-signed-patches.md) | Service the Windows desktop with signed Windows Installer patches | Replaced by full MSI upgrades in §5 |
| [0372](archive/0372-main-release-line.md) | Continue the desktop release sequence on main | In force: §1 (main baseline); the 1.4.6 release is a release record |
| [0417](archive/0417-hourly-desktop-updates-and-phone-update-reminder.md) | Hourly desktop updates that wait only for work in progress, and a daily phone update reminder | In force: §3, §6; phone source amended by 0419, cadence by 0535 |
| [0418](archive/0418-windows-msi-patch-updates.md) | Update a Windows MSI installation with signed patches from the shared updater | Replaced by full MSI upgrades in §5 |
| [0419](archive/0419-android-and-harmonyos-packages-on-github-releases.md) | Publish Android and HarmonyOS packages on the GitHub release | In force: §2, §6; HarmonyOS Update button amended by 0535 |
| [0444](archive/0444-windows-system-updater-trusted-by-the-release-key.md) | Update Windows installations from a SYSTEM updater that trusts the release key | Service trust adopted in §5 with MSI instead of ZIP |
| [0457](archive/0457-mac-releases-are-velopack-packages.md) | Mac packages on the download site and GitHub are Velopack portables | In force: §2 |
| [0458](archive/0458-desktop-update-errors-in-app-log.md) | Desktop update errors are written to app.log | In force: §3 |
| [0535](archive/0535-per-version-reminders-and-the-harmonyos-system-installer.md) | Remind once per version a day, and update HarmonyOS through the system's designated-device installer | In force: §2, §6 |

Release records are superseded by [docs/RELEASES.md](../RELEASES.md), not by
this record. The lasting rules in these ones are kept in §1, §2 and §4:
[0050](archive/0050-paired-release-1-0-94.md), [0057](archive/0057-targeted-deployment-1-1-0.md), [0059](archive/0059-first-public-apple-release.md), [0081](archive/0081-paired-release-1-1-8.md), [0085](archive/0085-paired-release-1-1-9.md), [0089](archive/0089-paired-release-1-1-10.md), [0138](archive/0138-paired-release-1-1-22.md), [0143](archive/0143-paired-release-1-1-23.md), [0152](archive/0152-install-1-1-26-for-desktop-session-acceptance.md), [0166](archive/0166-release-apple-1-1-28.md), [0182](archive/0182-publish-native-create-options.md), [0402](archive/0402-product-version-1-5-0.md), [0403](archive/0403-product-version-1-6-0-on-main.md), [0407](archive/0407-product-version-1-6-1.md), [0453](archive/0453-release-1-7-0-beta1.md), [0466](archive/0466-release-1-7-2.md), [0487](archive/0487-release-1-8-0.md), [0512](archive/0512-release-1-9-0.md), [0518](archive/0518-release-1-9-1.md), [0523](archive/0523-release-1-9-2.md), [0541](archive/0541-release-1-9-3.md).

## Amendments

### 2026-12-30 — Isolate standalone GPUI viewer updates

Give the experimental viewer its own portable packages so it cannot
service the installed daemon or consume an MSI. Check signed feed and
manifest separation, the local editing and remote session guards, and
both foreground and background launch. A disposable macOS upgrade and
Windows x64 package inspection cover local packaging. Published feed and
Windows installation acceptance remain open.

### 2026-12-29 — Private service hosts

Bind the OTA and HarmonyOS hosts at build time from private settings.
Keep signed feeds, HTTPS ports, directories and manifest validation unchanged.
An absent host disables the corresponding private lookup. Public GitHub
release discovery remains available. Check both configured and unconfigured
builds and render deployment templates before use.

- 2026-12-27. Add a test channel for Windows (§5) with its own key, off
  until an administrator allows it on a PC. The owner asked for test builds
  to arrive as automatic updates without a UAC prompt for each, and chose a
  separate key over signing them with the release key. Verified by Rust and
  packaging tests and by a dry run of `test-feed.ps1` with a throwaway TPM
  key without a PIN: the script refused that key, and with the check taken
  out OpenSSL accepted the signature. Open: the PIN dialog, turning the
  permission on through UAC, and an installed test version.

- 2026-12-27. Preserve the Apple candidate and AX verification build
  numbers when joining the two branches. Check that the integration and
  the next first-parent build stamp as 375 and 376.

- 2026-12-26. Reserve the builds used on the candidate branch through
  iOS OTA build 370 so the stable integration cannot reuse them. Test the
  preceding main build, the next stamp, the integrated build and its
  successor in the shared version tests.

- 2026-12-25. Use 26.12.26-fix.362 for private verification after the stable
  26.12.25 feed replaced 26.12.25-fix.361. Check milestone ordering, the
  packaged updater version and post-restart build identity on each Mac.

- 2026-12-25. Exclude the documentation-only record for build 360 and the
  subsequent review add-on from the next build number. Verify both project
  stamps and test first-parent ordering across both merges.
  The 26.12.25.fix label identifies a candidate only.

- 2026-12-24. Offer the signed designated-device manifest from the download
  page too. Direct HAP downloads require a computer. Check the encoded
  installer link independently of the other platform cards.

- 2026-12-23 — Preserve multi-digit components in explicit milestones.
  Verify the transition from 1.9.7 to 26.12.13 and the generated MSI
  package version. Reserve 344 for the installed validation build and
  continue the first-parent sequence at 345.

- 2026-12-23 — An installed daemon received the hidden reopen and started
  a visible GUI. Target a new GUI instance after exit. Cover the launch
  arguments and already-running staged recovery in tests.

- 2026-12-23 — Prevent background replacements taking keyboard focus.
  Tested installer arguments, failure recovery and staged focus detection.

- 2026-12-23. Anchor build numbering to the first-parent integration of
  1.9.7. Build 335 shipped from a longer local line. Counting its merge
  as a single increment produced 325. Test the new baseline, next step,
  later integrations and unchanged release branch independently.

- 2026-12-22. The update lease ends the standing unlock (§3) instead of
  waiting for it. An unattended update was refused once a minute for over an
  hour on a locked Mac nobody touched. Verified by
  `an_update_ends_the_standing_unlock_with_a_relock`; an installed update
  under a standing unlock is open.

- 2026-12-21. The first correction passed MSI version checks but an upgrade
  from 1.9.6 treated the lower executable file version as ineligible and
  left the GUI missing. The feed was rolled back. Require a strictly newer
  FileVersion in the compiled MSI, independently check the assembly label,
  and verify installed files after the replacement upgrade.

- 2026-12-21. Two Windows updates advanced the product label while the
  intended release was still 1.9.4. Keep the selected label across integrations
  and advance the shared build number. A one-off project edit would be
  overwritten by the next stamp. Check the correction boundary, later
  builds and all project metadata. Check compiled MSI and executable
  versions separately. Preserve existing published packages.

- 2026-12-20. Replace the ZIP install and certificate-bound MSP proposal
  with WiX major upgrades through a release-key-authorized system service.
  Rust update and Python packaging tests passed. WiX compiled both
  profiles with reused local runtimes. Checked the service, permissions
  and major upgrade tables and extracted service hashes. Signed machine
  upgrade and rollback acceptance remain open.
- 2026-12-20. The owner selected 1.9.4 after the unstamped history
  reached 2.0.0. Use the existing product milestone mechanism and retain
  the Apple build sequence. Stamp the Windows assembly and executable
  revision with the same build. Keep MSI ProductVersion at three fields
  for upgrade comparisons. Check stamped metadata against the integration
  commit and both compiled MSI file tables. Publication is separate.

- 2026-12-20. Installer error 1943 came from embedding a property in
  MsiLockPermissionsEx. Keep static protected ACLs there. Use checked deferred
  system tools after service installation for the enrolled SID grants instead
  of per-device transforms or broad user access. Verify compiled tables and
  check actual ACLs after a major upgrade.
- 2026-12-20. The missing Windows feed left managed clients with HTTP 404.
  Allow an operator to explicitly authorize a Release update without an
  Authenticode certificate at both manifest creation and signing. This
  exception is for existing managed clients only. Keep Authenticode as the
  default and retain mandatory release-key signature and digest checks.
  Publish corresponding sources and the versioned package before the signed
  feed. Check the served bytes, standard-user upgrade, restart and enrollment
  separately from packaging. This does not authorize unsigned bootstrap.

- 2026-12-21. The owner kept 1.9.4 for the release in preparation, which
  no feed has published. Add a product milestone at the integration's
  parent and keep the shared build sequence, so the build number still only
  increases. The spent product numbers 1.9.4 to 1.9.6 are reused as the
  §1 exception. Checked `desktop-version.py --stamp-next` and the three
  stamped files.

- 2026-12-20. Machine acceptance of 1.9.4 to 1.9.5 showed that the
  previous waiter reopened the GUI without restoring the user daemon.
  Let the new client consume a fresh successful service receipt once,
  matched to the signed feed and installed MSI version. Keep the daemon
  in the user's session. A new waiter argument alone cannot fix upgrades
  initiated by older clients. Decline stale, incomplete, invalid or
  replayed receipts. Verify these cases separately from the paired upgrade.
- 2026-12-21. GitHub's Mac package and the site's are separate builds
  (§2): only the site's carries a default file protection policy, the
  owner's (ADR 0023). One feed still serves both. A second feed for GitHub
  installations was not added; the owner accepted that they take the
  site's build when they update.

- 2026-12-21. The Mac app no longer carries its remote desktop engines'
  corresponding source (ADR 0016). `package-macos.sh` checks the archive
  against the app's notice and copies it beside the packages; publication
  uploads it to the site's `desktop/` and the GitHub release with the other
  packages, before the feed. It also keeps the release's dSYMs in
  `symbols/` (ADR 0018). Verified by shell syntax checks and unit tests;
  the first release that uses it records the upload.
