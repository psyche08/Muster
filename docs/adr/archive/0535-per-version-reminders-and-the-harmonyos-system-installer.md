# ADR 0535: Remind once per version a day, and update HarmonyOS through the system's designated-device installer

- Date: 2026-12-18
- Status: Superseded by [ADR 0021](../0021-updates-and-distribution.md) on 2026-12-18 (was: Accepted; source, unit tests and the update site's download checks verified; HAP build (the ArkTS change is uncompiled), first signed manifest, publication and device acceptance pending)
- Domain: updates-distribution
- Related: amends the reminder cadence of
  [ADR 0417](0417-hourly-desktop-updates-and-phone-update-reminder.md) and
  the HarmonyOS Update button of
  [ADR 0419](0419-android-and-harmonyos-packages-on-github-releases.md);
  [ADR 0523](0523-release-1-9-2.md) (release HAP signed with an
  `internaltesting` profile),
  [ADR 0412](0412-display-strings-in-english-and-chinese.md),
  [DESKTOP_UPDATES](../../DESKTOP_UPDATES.md),
  [HarmonyOS README](../../../src/native/harmonyos/muster/README.md)

## Context

The owner asked for two changes to the phone update reminder (translated):
"When HarmonyOS finds an update, download and install it directly; on the
phone it cannot be downloaded and installed", and "show the update prompt at
most once per version and day".

ADR 0417 counted reminders per local day, whatever the version, and stopped
checking for the rest of a day once it had shown one. A version published
later that day therefore waited until the next day.

ADR 0419 has the Update button on Android and HarmonyOS open the GitHub
release page. On a HarmonyOS phone the browser can download the HAP, but
nothing on the phone installs it. Huawei's documentation, read on
2026-12-18, explains why:

- An app cannot install a package itself. `@ohos.bundle.installer` is a
  system API, and its permissions (`INSTALL_BUNDLE`, `INSTALL_SELF_BUNDLE`,
  `INSTALL_INTERNALTESTING_BUNDLE`, the enterprise ones) are `system_core`.
  `updateBundleForSelf` is for enterprise device management only. Huawei's
  FAQ says sideloading is not supported.
- A HAP whose profile is of type `internaltesting`, as the release HAPs are
  (ADR 0523), is installed through Huawei's designated-device release,
  formerly internal testing. The system's installer opens
  `store://enterprise/manifest?url=<manifest URL, encodeURIComponent-encoded>`.
  It downloads a signed install manifest and checks the signature, the
  package hash, the profile and the device's UDID. Then it asks the person
  and installs. Huawei documents that an app may open this link itself with
  `UIAbilityContext.openLink` to update itself (API 12 and later, in the
  foreground).
- The manifest is `{"app": {...}, "sign": "..."}`. The app object holds
  `bundleName`, `bundleType`, `versionCode`, `versionName`, `label`,
  `deployDomain`, `icons`, `minAPIVersion`, `targetAPIVersion` and
  `modules`; each module has a name, type, device types, `packageUrl` and
  `packageHash`. The installer's documented checks (error codes 10000-10027)
  include:
  - The manifest URL ends in `.json5` and its host equals `deployDomain`,
    which names a host without a port.
  - The package and icon URLs are HTTPS on that host, with no query and the
    right suffix.
  - The manifest is at most 1 MB.
  - Each file answers `HEAD` with its size, and a `Range` request with
    `206`.
  - `bundleName`, `versionCode` and `minAPIVersion` equal the HAP's
    `module.json`.
  - The manifest is signed with the key that signed the HAP. Huawei's
    `manifest-sign-tool-1.0.0.jar` (Gitee,
    `arkin-internal-testing/internal-testing`) signs it.
- Distribution limits: an enterprise developer account, at most 100 listed
  devices, mainland China, developer mode on, each installed version valid
  for 90 days, and a version code that increases.
- A GitHub release asset URL answers `302` to another host with a query
  string, and whether the installer follows redirects is undocumented. The
  update site's usual origin is on port 8443, which `deployDomain` cannot
  name. The same site is also served on the standard port at
  `install.example.org`, which already mirrors the HAP.

## Decision

1. **One reminder per version and local day.** `app-update.json` also
   records the releases reminded of on the day of the last reminder
   (`shown_releases`: `build <n>` from the iOS OTA page, `v<x.y.z>` from
   GitHub; the day's last 16). A newer release reminds unless it is in that
   list for today. The check itself still runs at most once an hour; it no
   longer stops for the day after a reminder. So each version reminds at
   most once a day, even when a withdrawn release makes an older one newest
   again, a version published later that day gets its own reminder, and the
   same version reminds again the next day while the phone lags. A record
   written before this ADR has no `shown_releases`; its day then counts for
   every release, so updating the app brings no second dialog that day.
2. **The HarmonyOS installer link.** On HarmonyOS, once the GitHub check
   finds a release newer than the app, Shared Rust asks the update site for
   `https://install.example.org/muster/harmonyos/Muster-<x.y.z>-harmonyos.json5`.
   The request uses DoH and verified HTTPS, with no system DNS, proxy or
   redirect, and reads at most 1 MiB.
   - The manifest is used if it is JSON (after an optional UTF-8 byte order
     mark) and names `dev.linsheng.muster`, that version and
     `install.example.org`, and carries a non-empty `sign`.
     The release then carries the installer link. The core does not verify
     the signature or hash; the installer does.
   - The dialog then reads "Muster {version} is available. Download and
     install it now?" (catalog key `install_message`). **Update** opens the
     installer link with a new effect kind, and the core keeps the release
     page.
   - The HarmonyOS shell now waits for `openLink` and reports whether it
     opened. If the system could not open the link, the core opens the
     release page.
   - Without a usable manifest (none published, another version, unsigned,
     or not JSON), the dialog and the Update button stay as in ADR 0419.
   - The host, path and bundle name are compiled in. Nothing in the GitHub
     answer or the manifest chooses where the phone goes.
3. **Release tooling.**
   - `src/muster/deploy/phone/harmonyos-manifest.py write <hap> <out>`
     derives the app object from the release HAP's `module.json`. API level
     codes are spelled as Huawei's examples show (`50000012` as
     `5.0.0(12)`, `260000026` as `26.0.0`); Muster's minimum, `60000020`,
     becomes `6.0.0(20)`, the SDK spelling in `build-profile.example.json5`.
     It hashes the HAP, and points
     the package and the flattened app icon at the site's
     `/muster/harmonyos/` directory. It stages the HAP and the icon beside
     the unsigned manifest.
   - The owner signs the manifest on the release Mac with Huawei's tool and
     the HAP's key. The script never sees the key or its passwords.
   - `check <hap> <manifest>` refuses a manifest that no longer matches the
     HAP, is unsigned, is not named where the reminder looks, or cannot be
     read as the reminder reads it (UTF-8 JSON after an optional byte order
     mark, no `NaN`, `Infinity` or out-of-range number, no unpaired
     surrogate, limited nesting).
   - The HAP and icon are mirrored before the manifest, since the reminder
     offers the installer as soon as the manifest is there; `check` prints
     them in that order. All three go up before `publish-github.py
     --publish` attaches the HAP to the release the Mac release created.
     The phone asks for a version's manifest only once the release carries
     its uploaded HAP, so an early manifest does no harm, while a reminder
     shown before the manifest is there opens the release page and uses up
     that version's reminder for the day.
4. **Protocol.** No field changes. The `AppUpdatePrompt` comment describes
   the new cadence and the installer; the generated Swift carries the same
   comment.

## Alternatives

- **Download the HAP in the app and install it.** The installer API and its
  permissions are for system apps, and `updateBundleForSelf` is for
  enterprise device management. Not available to Muster.
- **List Muster on AppGallery and use its update API.** It would need a
  store listing and review, which this product does not have.
- **Point the manifest at the GitHub release assets.** Every asset URL
  redirects to another host with a query, and whether the installer follows
  that is undocumented. The update site already mirrors the HAP.
- **Use the site's port 8443 origin.** `deployDomain` has no port, and the
  installer requires the package host to equal it.
- **Open the installer link without fetching the manifest first.** A
  version published without a manifest would show the installer's error in
  place of a working page. The check costs one small request, and only when
  a newer version exists.
- **Keep one reminder a day for all versions.** The owner asked for the
  limit per version.

## Consequences

- A HarmonyOS phone listed in the release profile can install a newer
  version from the reminder: Update, then the system's own confirmation and
  possibly a Huawei account or biometric check. Installation is not silent.
  The app should keep its data, since the new HAP carries the same
  signature; no device has shown it yet.
- Each HarmonyOS release needs one more step on the release Mac: write, sign
  and check the manifest, then mirror the three files before attaching the
  HAP to the GitHub release. Until the manifest is there, the reminder opens the release page
  as before, and a reminder shown then holds that version until the next
  day.
- The designated-device limits apply: listed devices only, developer mode,
  90 days per installed version, an increasing `versionCode`, and an
  enterprise developer account. A device that is not listed gets the
  installer's error.
- The site sits behind a CDN. It answers `HEAD` with sizes and `Range` with
  `206`, but sends the HAP as `application/octet-stream` with no
  `Content-Disposition`. Huawei's example headers show `application/hap`.
  Whether the installer insists on that is unverified.
- Phones that lag may see more than one reminder in a day when several
  versions are published that day, but never two about the same version
  (up to 16 versions a day).
- Android keeps the release page. iOS keeps the OTA page.

## Verification

- **Source and tests.**
  - `cargo test --offline -p muster-app-core --lib -- app_update update_reminder`:
    17 passed. The crate's whole library suite: 502 passed, 1 ignored.
  - New and changed tests cover:
    - per-version counting by build and by product version, a release that
      is newest again later the same day, and the bound on the day's list;
    - a record from before this ADR;
    - the installer link's encoding, compared with `encodeURIComponent` in
      Node;
    - which manifests are offered: wrong version, bundle or host, unsigned,
      JSON5 that is not JSON, oversize, and one with a byte order mark;
    - the manifest request path, and falling back when the manifest is
      missing or stale;
    - the reducer from the dialog to the installer link, then the page when
      the system refuses the link, and nothing more when it opens;
    - each installer link keeping its own fallback page by effect id, and a
      dialog without an installer link opening the page alone.
  - `cargo clippy --offline --no-deps -p muster-app-core --tests -- -D warnings`
    is clean. Without `--no-deps`, clippy also lints the workspace crates
    muster-app-core depends on, and fails in
    `musterd/src/locked_use/receipt.rs` (`large_enum_variant` on `Awaited`).
    That file is unchanged from `main`, and so are the request types its
    variants carry: `muster.proto` is untouched, and only a comment changed
    in `app.proto`.
  - `python3 -m unittest scripts/tests/test_harmonyos_manifest.py scripts/tests/test_publish_phone_release.py`:
    10 passed. They cover API level spelling, the manifest's URLs and fields,
    write then sign then check with a stand-in signature, the order `check`
    prints the files in, refusals, parsing as serde_json does (a byte order
    mark and an extra key pass; UTF-16, `NaN`, `-Infinity`, out-of-range
    numbers, an unpaired surrogate, deep nesting and a non-object fail), and
    constants shared with `app_update.rs` and `AppScope/app.json5`. With
    `check` parsing by `json.loads(bytes)` as before, or without the refusal
    of `NaN` and `Infinity`, the parsing test fails.
  - Swift protos regenerated; only the `AppUpdatePrompt` comment changed.
- **Review.** An adversarial review in three parts (Rust, HarmonyOS and
  release tooling, documents), each finding checked by a second agent,
  confirmed 11 minor findings, several reported by two parts, and refuted
  5. Fixed: a release that is
  newest again the same day reminded twice; `check` accepted manifests the
  reminder cannot parse; `check` listed the manifest before the icon; the
  README staged release files inside the checkout and called installing
  from the release page unverified; the clippy note named the wrong
  command; the status line left out the HAP build; the release order
  relative to GitHub was unstated. A fallback page left by an unanswered
  installer link, found while waiting for the review, is fixed as well: each
  link now keeps its own page by effect id. A second pass over these fixes
  found the release order named the wrong step, a `NaN` case that passed
  for the wrong reason, and numbers and nesting that the script and
  serde_json read differently; all are fixed.
- **Builds.**
  - The Rust crate builds for the host in the test and clippy runs above.
  - The HAP was not built. `src/native/harmonyos/muster/scripts/build.sh`
    stopped at its SDK check: this Mac's DevEco Studio carries SDK API 21,
    not 26. The ArkTS change (wait for `openLink` and report its outcome)
    follows the scan branch beside it, but no compiler has checked it.
- **Live checks (2026-12-18).**
  - `HEAD https://install.example.org/muster/harmonyos/Muster-1.9.2-harmonyos.hap`
    returned `200` with `content-length: 70070023` and
    `accept-ranges: bytes`.
  - A `Range: bytes=0-99` request returned `206` with 100 bytes.
  - The same checks against the `:8443` origin passed as well.
- **Not done.**
  - Huawei's signing tool was not downloaded, and no manifest has been
    signed or published. Until the owner publishes one, phones keep the
    release page.
  - The iOS and Android apps were not built; the new cadence ran in unit
    tests only.
  - No HarmonyOS device ran this build. Unverified on a device:
    - whether `openLink` opens `store://` links from the app, and what it
      reports when the link is refused;
    - the installer's dialogs;
    - whether the app is stopped while it is replaced, and keeps its data;
    - whether the CDN's headers satisfy the installer.
  - `minAPIVersion`'s code for API 20 (`60000020`) follows Huawei's
    documented examples for other levels, not a built HAP.
