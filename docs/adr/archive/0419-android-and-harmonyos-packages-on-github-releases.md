# ADR 0419: Publish Android and HarmonyOS packages on the GitHub release

- Date: 2026-12-09
- Status: Superseded by [ADR 0021](../0021-updates-and-distribution.md) on 2026-12-18 (was: Accepted; source, unit tests and the live release query verified, first publication and device acceptance pending; HarmonyOS Update button amended by [ADR 0535](0535-per-version-reminders-and-the-harmonyos-system-installer.md) (the system's installer when a signed manifest is published))
- Domain: updates-distribution
- Related: supersedes the Android and HarmonyOS download page of
  [ADR 0417](0417-hourly-desktop-updates-and-phone-update-reminder.md);
  [ADR 0407](0407-product-version-1-6-1.md),
  [ADR 0211](0211-release-apple-1-1-45.md),
  [DESKTOP_UPDATES](../../DESKTOP_UPDATES.md)

## Context

ADR 0417's phone reminder reads a `version.json` beside each platform's page
on the release server. iOS has that page (the registered-device OTA page).
Android and HarmonyOS never had one, so their reminder could not find
anything. The owner asked for Android and HarmonyOS to be published to
GitHub as well. Each product version already has a GitHub release, tagged
`v<x.y.z>` at the build commit, that carries the Mac portable and
`SHA256SUMS`. All platforms share the product version (ADR 0407 sets the
Android and HarmonyOS version names to it).

## Decision

- **Where the packages go.** The Android APK and the HarmonyOS HAP become
  assets of that same release, named `Muster-<x.y.z>-android.apk` and
  `Muster-<x.y.z>-harmonyos.hap`.
- **Publisher.** `src/muster/deploy/phone/publish-github.py` attaches them.
  - It refuses a tag that is not `v<x.y.z>`, a release that does not exist or
    is a draft or prerelease, and a package whose version name differs from
    the tag.
  - It refuses an APK that is unsigned or carries an Android debug
    certificate.
  - It uploads the packages first, then `SHA256SUMS` merged with their
    digests, then compares GitHub's digest of every uploaded file with the
    staged one.
  - Without `--publish` it only checks and stages.
- **Android release signing.** The release build type signs with a key read
  from the properties file named by `MUSTER_ANDROID_SIGNING`, which stays on
  the release Mac outside the repository. A relative `storeFile` is resolved
  beside that file, not inside the repository. A missing file, keystore or
  key fails the build with a message naming it. Without the variable the
  release APK is unsigned, so the publisher refuses it.
- **Reminder source.** On Android and HarmonyOS the reminder now reads the
  repository's release list through
  `api.github.com/repos/psyche08/Muster/releases`, using the same DoH,
  verified-HTTPS, no-proxy and no-redirect client as before.
  - It reads pages of ten releases, newest first, until a page carries this
    platform's package. It stops at the last page, after five pages, or
    after 1 MiB in all.
  - On that page it takes the highest `v<x.y.z>` release that is neither a
    draft nor a prerelease and whose assets include this platform's package
    in the `uploaded` state.
  - It reminds when that version is higher than the installed version name.
  - **Update** opens `github.com/psyche08/Muster/releases/tag/v<x.y.z>`,
    built from the compiled-in repository and the checked version, never
    from a URL in the answer.
  - The daily limit, hourly check and TestFlight rule of ADR 0417 are
    unchanged.
- **iOS.** iOS keeps the OTA page and its build-number comparison, since an
  IPA from GitHub cannot be installed.

## Alternatives

- **An Android/HarmonyOS page on the release server, as ADR 0417 planned.**
  The owner chose GitHub. A server page would also add another set of files
  to keep in step with the GitHub release.
- **The `releases/latest` endpoint or `releases/latest/download/<asset>`.**
  `latest` is whichever release was published last. A Mac-only release would
  hide an earlier phone package. The download URL also redirects to another
  host, which the client does not follow.
- **A per-platform `version.json` asset.** Downloading it redirects to
  GitHub's asset host. The release list already carries the tag and the
  asset names.
- **Comparing `versionCode`.** A GitHub release carries no build number. The
  shared product version is monotonic per release (ADR 0359, ADR 0403), and
  a phone package is published only with its product release.

## Consequences

- Phones reach the reminder through GitHub. Unauthenticated API calls are
  limited to 60 an hour per address; one launch check an hour per phone fits
  well within that. A refused or unreachable answer only means no reminder.
- Android:
  - The release APK installs from the browser after the person allows
    installing unknown apps.
  - A phone that has a debug build must uninstall it once, which removes its
    pairing, because the signatures differ.
  - The release keystore must be created and kept by the owner. Losing it
    means every phone must uninstall before the next release.
- HarmonyOS:
  - The published HAP is signed with the owner's own Huawei release
    certificate and a release profile for `dev.linsheng.muster` whose
    distribution type is `internaltesting` and which lists device IDs. The
    signing material stays on the release Mac, outside the repository. This
    is not DevEco's automatic debug signature, so the 14-day debug profile
    does not apply.
  - Only the devices that profile lists can install the HAP. `hdc install`
    works for them.
  - Whether a listed phone can install a HAP downloaded from the release
    page without `hdc` is unverified. Until it is, the release page serves
    people who install with `hdc` or DevEco onto a listed phone.
  - Phones the profile does not list need AppGallery distribution, which is
    out of scope here.
- A run of releases published without a phone package (Mac-only hotfixes,
  for example) still lets phones find the newest earlier release that has
  one, within the newest 50 releases.

## Verification

- **Source and tests.**
  - `cargo test -p muster-app-core --lib -- app_update update_reminder`
    covers the release-list parser: drafts, prereleases, packages still
    uploading, malformed tags, out-of-order versions and the size limit. It
    also covers paging past full pages of Mac-only releases, the shared byte
    budget, the stop at a short page and at the page limit, product-version
    comparison, the page that is opened, and the unchanged iOS path.
  - `python3 -m unittest scripts/tests/test_publish_phone_release.py` covers
    tag parsing, asset names (checked against `app_update.rs`), `SHA256SUMS`
    merging and the HAP version name.
- **Live query.** A one-off run of `fetch` from this Mac on 2026-12-09
  resolved `api.github.com` through DoH and parsed the real release list,
  about 50 KiB for ten releases. It reported that no release carries an
  Android or HarmonyOS package yet, which is correct. iOS returned 404,
  because `ios/version.json` is published with the next iOS OTA release. A
  second run with paging read page 1 (ten releases, 51,499 bytes) and an
  empty page 2, then stopped.
- **Publisher dry runs** against the existing `v1.6.1` release:
  - It refused a debug-signed APK, a version name that differs from the tag,
    and a missing release.
  - For a synthetic HAP it staged `Muster-1.6.1-harmonyos.hap` with
    `SHA256SUMS` merged under the existing Mac line.
  - Nothing was uploaded.
- **Gradle.** `./gradlew :app:signingReport` shows no release signing
  config without `MUSTER_ANDROID_SIGNING`. With a stand-in properties file
  naming a relative `storeFile`, it shows the `release` config with the
  keystore beside that file. A missing `keyAlias`, keystore or properties
  file each failed with a message naming it. `assembleRelease` was not
  built.
- **HarmonyOS signing.** The integration session reported that on 2026-12-09
  a HAP signed with the owner's release certificate and `internaltesting`
  profile installed with `hdc` and launched on the owner's HarmonyOS phone.
  That was a build installed directly, not a package published on a release.
- **Pending:**
  - creating the Android release key;
  - the first `--publish` with a product release;
  - Android installation from the release page;
  - HarmonyOS installation of a published HAP, with `hdc` and from the
    release page without it;
  - the dialog on both phones when a newer release carries their package.
