# ADR 0417: Hourly desktop updates that wait only for work in progress, and a daily phone update reminder

- Date: 2026-12-09
- Status: Superseded by [ADR 0021](../0021-updates-and-distribution.md) on 2026-12-18 (was: Accepted; source and unit tests verified, installed-device acceptance pending; Android and HarmonyOS download source superseded by [ADR 0419](0419-android-and-harmonyos-packages-on-github-releases.md); reminder cadence amended by [ADR 0535](0535-per-version-reminders-and-the-harmonyos-system-installer.md) (once per version and day))
- Domain: updates-distribution
- Related: supersedes the cadence and idle rule of [ADR 0088](0088-unattended-desktop-updates.md);
  [ADR 0144](0144-local-release-and-independent-installation.md),
  [ADR 0310](0310-windows-elevated-release-updates.md),
  [ADR 0360](0360-windows-installer-signed-patches.md),
  [ADR 0373](0373-settings-general-about-and-acknowledgements.md),
  [ADR 0412](0412-display-strings-in-english-and-chinese.md),
  [DESKTOP_UPDATES](../../DESKTOP_UPDATES.md)

## Context

The owner asked: "check for updates every hour; if there is one, restart and
update at once. On phones, check at launch and remind with a dialog, at most
once a day."

ADR 0088 already installs signed desktop updates unattended, but checks every
six hours and installs only after nobody has touched the Mac's keyboard or
pointer for 15 minutes. Releases therefore took up to six hours plus a quiet
period to arrive, and a Mac in use never updated.

Restarting at once is not free: stopping musterd stops every CLI agent child
it runs (a turn in progress is lost), closes a member's remote desktop
session, and drops terminals that are not tmux-backed. The core's own guards
(send, terminal attachment, Locked Use, presence prompt, privacy cover) and the
update lease's console drain already exist. Asked how "at once" should treat
work in progress, the owner chose: install as soon as no work is in progress,
with no idle wait.

Phones cannot replace their own app. No phone shell checked for a newer
version. iOS is distributed through the registered-device OTA page
(`https://ota.example.org:8443/muster/ios/`) and through TestFlight, whose
versions the app cannot query. Android and HarmonyOS have no release channel
yet: they are installed from development builds. The owner chose: on iOS,
remind from the OTA page and not for TestFlight installations; on Android and
HarmonyOS, use an OTA page of the same kind.

The Windows shell does not use the Shared Rust updater, and each Windows
update needs a UAC prompt (ADR 0310) until the signed-patch channel of
ADR 0360 exists. The owner asked for that work in a separate session.

## Decision

### Desktop (macOS; Windows once its shell uses the updater)

- **Policy in Shared Rust** (`desktop_update::auto`):
  - check two minutes after launch, then **every hour** (was six hours);
  - download an available update at once (unchanged);
  - install a downloaded update **as soon as nothing is in progress**: the
    core's guards hold (`State::can_update_unattended`: no send, terminal,
    Locked Use, presence prompt or cover; a locked screen does not block), and
    the daemon grants the lease. The 15-minute HID idle rule and its
    CoreGraphics query are removed.
  - A downloaded update looks again every **60 seconds** (was five minutes),
    so the restart follows the end of the work closely.
- **Daemon deferral.** `DesktopUpdateLeaseRequest.unattended` (new field 1)
  marks the automatic updater's request. musterd refuses it with `BUSY`,
  before taking the console fence and without stopping anything, while
  `Daemon::update_deferral` finds work a restart would interrupt:
  - a member's remote desktop session (`Occupancy::occupied`);
  - a CLI agent turn in progress with a live child
    (`NativeRuntime::running_turns`; a turn journaled as running by an
    earlier daemon has no child and does not count).
  The Settings "Install" button sends `unattended = false` and is not
  deferred; its existing guards apply. The request stays local-only.
- **Core handling.** `Lease::acquire` returns `LeaseError::Busy` for that
  refusal. The core keeps the downloaded update, shows the status `deferred`
  (no error) and retries on the next tick. A local guard that holds back the
  install shows the same status. Other lease failures behave as before.
- **Shell.** macOS Settings shows the new footer and the `deferred` status
  text in English and Simplified Chinese. The on/off preference stays in the
  shell as in ADR 0088.

### Phones (iOS, Android, HarmonyOS)

- **Policy in Shared Rust** (`app_update`, `update::app_update`):
  - The embedded core checks at launch and on each return to the foreground
    (phones stay in memory for days), at most once an hour; the last check
    time persists in `app-update.json` in the core's directory.
  - It reads `https://ota.example.org:8443/muster/<ios|android|harmonyos>/version.json`
    (`{"build": 190, "version": "1.6.2"}`) over DoH and verified HTTPS, with
    no system DNS, proxy or redirect, 4 KiB at most, like the desktop feed.
  - A published `build` greater than this app's build (the number in the
    shell's version string `"1.6.1 (189)"`: `CFBundleVersion`, `versionCode`)
    shows the reminder, unless one was shown on the same **local calendar
    day**. The day is recorded when the dialog is shown, so killing the app
    under the dialog does not bring it back that day.
  - "Update" emits `OpenUrl` for the platform's fixed page
    (`https://ota.example.org:8443/muster/<platform>/`); "Later" closes it. The
    URL is compiled in; nothing in the version file chooses where to go, so
    the file is unsigned. The worst a forged file can do is show the reminder.
  - **TestFlight**: the shell reports `install_source = "testflight"` in its
    start configuration and Shared Rust never checks. TestFlight notifies its
    own testers.
- **Protocol.** `ViewModel.app_update` (`AppUpdatePrompt`, field 417: title,
  message, button labels from the zh/en catalog `app_update`) and
  `Intent.app_update_action` (`AppUpdateAction` LATER/OPEN, field 417).
- **Shells only render.**
  - iOS: `MusterConfig.installSource` is `"testflight"` for a device build
    without `embedded.mobileprovision` (the OTA page and Xcode install
    development-signed builds, which carry one). The root view shows an
    `.alert` bound to `vm.appUpdate`.
  - Android: an `AlertDialog` in `MusterRoot`.
  - HarmonyOS: `showAlertDialog` from `Index`, opened once per prompt.
- **Publishing.** `package-ota.py` writes `version.json` beside the iOS
  manifest from the same `Info.plist`. Android and HarmonyOS have no
  publisher yet: until `android/` and `harmonyos/` pages with a
  `version.json` exist, those apps check and find nothing, silently.

## Alternatives

- **Restart unconditionally.** Simplest reading of "at once", but it kills
  CLI turns and closes remote desktops mid-use. The owner chose to wait for
  work in progress.
- **Keep the 15-minute idle wait.** A Mac in use would still never update.
- **Count the work in the app core.** The core sees only its own sends and
  terminals; CLI children and remote desktop sessions live in musterd, which
  must decide anyway when it grants the lease.
- **Check the deferral after the console drain.** Narrows the window in which
  a turn can start after the check, but holds the console fence up to 18 s
  for a request that is then refused. The window is a single RPC.
- **Sign the phone version file.** Needs a second release key on phones for
  a file that can only trigger a dialog pointing to a fixed page.
- **Read the iOS `manifest.plist`.** Works without publisher changes but
  gives Android and HarmonyOS a different format; one JSON for all three is
  simpler, and the next iOS release publishes it with the checker.
- **24-hour rolling window instead of a calendar day.** Simpler, but a
  reminder dismissed late in the evening would not return the next morning.
- **Store the last-shown day in the shell.** The throttle is policy; it
  stays in Rust with its tests.

## Consequences

- A published Mac release reaches each Mac within about an hour plus the end
  of any CLI turn or remote desktop session there. An unattended install still
  drops Vnet and remote control briefly. Plain (non-tmux) terminals and
  managed Multica tasks are not deferred and are interrupted, as in ADR 0088.
- A Mac that is never free of CLI turns or remote desktop sessions keeps its
  downloaded update and does not check again until it installs.
- A turn started between the deferral check and the console drain is
  interrupted by the restart.
- Phone users on the OTA page see at most one reminder a day while they lag
  behind the page; TestFlight users see none.
- Android and HarmonyOS reminders need a published page with `version.json`;
  creating those channels (release signing, APK/HAP pages) is separate work.
- Windows keeps manual UAC updates until ADR 0360 is implemented.

## Verification

### Source and tests — 2026-12-09 (this Mac, serial, under the build lock)

- `cargo check -p muster-app-core -p musterd -p muster-agent -p muster-ffi --tests`: clean.
- `cargo test -p muster-app-core --lib`: `desktop_update::auto` (hourly
  check, install at once unless busy, busy keeps the download, a failed
  install waits for the next check), `desktop_update` lease (an unattended
  lease is deferred as `Busy` while the attended one is granted),
  `app_update` (build parsing, version-file parsing and limits, at most once
  per local day across restarts, hourly check throttle, TestFlight/desktop/
  unknown builds never remind, failed checks and a clock set back),
  `the_update_reminder_opens_the_download_page_once` (view carries the
  prompt; "Update" emits one `OpenUrl` for the fixed page).
- `cargo test -p muster-agent --test native_cli opens_a_pre_cutover`: a
  journaled running turn without a child counts 0; a live turn waiting on a
  prompt counts 1.
- `cargo test -p musterd --test access`: a remote member cannot take the
  update lease, attended or unattended.
- `python3 scripts/check-i18n.py`: the `app_update` catalog and the two new
  Apple strings pass.
- Swift protos regenerated with `protoc` 36.2 and `protoc-gen-swift` 1.38.1
  built from the pinned SwiftProtobuf revision; HarmonyOS protos with
  `protobufjs-cli` 1.3.3. Android generates its protos at build time.

### Not yet verified

- Swift, Android and HarmonyOS builds of the shell changes; the
  `MusterCoreTests` config test.
- An unattended update on a Mac: hourly check, deferral during a CLI turn and
  a remote desktop session, install within a minute after both end.
- The reminder on an OTA-installed iPhone, its absence on a TestFlight
  installation, and once-a-day behaviour across days and restarts.
- Android and HarmonyOS reminders: no page publishes `version.json` there yet.
- `version.json` publication with the next iOS release.
