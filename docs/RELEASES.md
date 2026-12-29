# Releases

This file has one section per published release, newest first. It also keeps
the targeted installations and prepared versions that earlier release records
describe; their sections say that they were not published.

- What a release carries is decided in the ADRs its section links. How
  releases are built, versioned, signed and published is decided in
  [ADR 0021] and described in [DESKTOP_UPDATES.md](DESKTOP_UPDATES.md).
- Release records from desktop 1.0.15 (2026-09-29) up to desktop 1.0.94 are in
  [DESKTOP-RELEASES-2026-09-29-TO-10-26.md](validation/DESKTOP-RELEASES-2026-09-29-TO-10-26.md).
  1.0.94 also has a section here.
- From 2026-12-18 a release gets a section here instead of an ADR (see
  [ADR 0001] and [ADR 0021]). Add the section when the release is published,
  newest first, in the shape below.
- Every published desktop version and its stamped commit is also a line in
  `src/muster/deploy/desktop/released-commits.txt`.

Each section lists what shipped, what was built and published on which
platforms, and the verification states kept apart: source and tests, CI,
signing and notarization, publication, installation, and device or provider
acceptance, then what stayed open. Publication is not installation, and
installation is not acceptance. Each entry reports the hosted CI results
available at publication. Older releases may link to archived records for
artifact digests and notarization submission IDs.

## 26.12.28 (Apple build 398, 2026-12-29)

- **Changes.** Workspace and accessibility events drive Mac discovery.
  Idle observers reuse history summaries and narrow process scans. Native
  input checks revalidate empty editors after focus changes. Agent handoff
  and late receipt checks preserve the original delivery operation
  ([ADR 0006] and [ADR 0013]). Builds read service hosts from private
  settings ([ADR 0021]).
- **Source and tests.** Both Apple platforms came from clean merge
  `fe77c1ea`. All seven checks passed on
  [PR #595](https://github.com/psyche08/Muster/pull/595). Local checks
  passed 24 version and MSI tests and ten iOS packaging tests.
- **Signing and publication.** Both Developer ID packages passed Apple
  notarization, stapling and Gatekeeper. Each portable includes the updater
  and matches the 13 Mach-O files in its own update package.
  [GitHub v26.12.28](https://github.com/psyche08/Muster/releases/tag/v26.12.28)
  carries no default file protection policy. The site keeps its preset.
  Both include matching host source downloads. The iOS OTA retained the
  previous profile, entitlements and five registered devices. IPA SHA-256
  is `0e162b1cfedda99f8c6169ba9b86407b0f1f6cc0606749dcaaa44c76c611b36d`.
- **Verification.** All three GitHub attachments, 16 site files and seven
  aliases matched on download. Three Macs running the higher private
  package version verified the published feed and downloaded and verified
  the full update. They kept their private builds. No physical installation
  of build 398, provider send or TestFlight submission was performed.

## 26.12.27 (Apple build 383, 2026-12-28)

- **Changes.** Agent settings now separate languages to leave unchanged,
  the target for replies and reasoning, and the target for outgoing drafts.
  Mac voice input, read-aloud and gateway settings ship alongside these
  preferences ([ADR 0010]). Authorized accessibility recovery continues
  after direct actions fail. Claude delivery checks reuse the operation ID
  after a receipt timeout ([ADR 0006] and [ADR 0013]).
- **Source and tests.** Built from clean merge `365a83ae`. All seven
  checks passed on [PR #581](https://github.com/psyche08/Muster/pull/581)
  after a hosted macOS runner retry. Local verification passed 21 Apple
  settings and voice input tests and ten OTA packaging tests.
- **Signing and publication.** Apple accepted both Developer ID builds.
  Both passed stapling and Gatekeeper. Each portable includes the updater
  and matches all 13 Mach-O files in its own update package.
  [GitHub v26.12.27](https://github.com/psyche08/Muster/releases/tag/v26.12.27)
  ships without a preset file protection policy. All three downloaded
  asset digests matched. The site retains its preset policy and the other
  platforms' download links. Both channels include matching host sources.
  The iOS OTA kept the previous entitlements and registered devices.
  Its IPA SHA-256 is
  `df72eb57a78e74bd9b7385eed750013aba53427fb611016912d8648d171b6dc5`.
- **Rollout at publication.** HTTPS readback verified 16 files and seven
  aliases. The signed Mac feed stayed on 26.12.25 during an active transfer.
  The 26.12.27 update package and signed metadata were verified separately.
  The first Mac installation from the site passed signature, updater,
  GUI, daemon and paired restart checks. Further installations were
  scheduled around active work. No provider send, physical iOS install
  or TestFlight submission was part of this publication.

## 26.12.26 (iOS build 370, 2026-12-25)

- **Changes.** Apple viewers can choose on-device or host translation,
  select translation only or bilingual comparison and render translated
  Markdown. Wrapped cells reserve their full height. Visible reasoning
  and replies get priority when translation requests back up.
- **Source and checks.** Built from `e84d1b52`. The local app core suite
  passed 573 tests with two ignored. Apple conversation, Markdown and
  settings suites passed 55 tests with one optional private replay skipped.
  No hosted CI or PR was requested.
- **Publication.** Signed the registered-device iPhone and iPad package
  with unchanged provisioning scope. Verified the public manifests, IPA,
  checksums, version and download pages over HTTPS. The IPA SHA-256 is
  `2417a411d063a0f09eee712724eddf1406408be06bb7fa01a37cbe1eaa8b9c56`.
  Physical iOS installation and language download acceptance remain open.
- **Mac verification.** Installed the signed Debug build privately on four
  Macs with updates enabled. Verified the GUI, updater, daemon stamp,
  paired restart receipts and a two-line gateway translation. System
  language pack availability was checked separately. No Mac notarization
  or public desktop feed change.

## 26.12.25 (2026-12-25)

- **Ships.** [PR #565](https://github.com/psyche08/Muster/pull/565) pairs
  translated paragraphs with the originals and keeps code and commands
  intact. [PR #567](https://github.com/psyche08/Muster/pull/567) preserves
  suggestions across turn updates and checks working folders when
  recovering Claude rows. [PR #568](https://github.com/psyche08/Muster/pull/568)
  keeps LLM API settings on the host Mac. Authorized controllers use that
  host's translation and speech routes under ADR 0003 and ADR 0010.
- **Build and checks.** Apple build 360 comes from the clean merge
  `8bf66145`. Six hosted checks passed on the release PR, including the
  Linux workspace and Swift tests. The hosted macOS ARM64 job was
  cancelled without a runner. Local app core tests passed (540, one
  ignored), as did the ten host gateway and voice tests, ten Apple
  settings tests and ten OTA packaging tests.
- **Signing and publication.** Apple accepted both Developer ID builds.
  Both passed stapling and Gatekeeper. Each portable includes its updater
  and matches all 13 Mach-O files in its own update package. GitHub
  published [v26.12.25](https://github.com/psyche08/Muster/releases/tag/v26.12.25)
  without a preset file protection policy. All three asset digests matched.
  The site carries the owner policy, signed feed, corresponding host
  sources and registered-device iOS OTA. The IPA kept the prior entitlements
  and device set. HTTPS readback verified 16 files, seven aliases and the
  feed signature. Other platform download links remain unchanged.
- **Installation and acceptance.** Four Macs installed the site's
  portable. Local and paired RPC confirmed the same running commit,
  with the signed daemon, updater and GUI present. Remote configuration
  reads were denied on each host. Two configured hosts handled synthetic
  translation requests in both directions. Paired Codex and Claude test
  histories were distinct after refreshing the catalog. These checks did
  not exercise a fresh provider send, automatic update or iOS device installation.

## 26.12.24 (2026-12-24, withdrawn)

- **Withdrawn on December 24.** The GitHub release and its assets were
  deleted. The site and update feeds returned to 26.12.13 (345) for
  macOS and iOS and 1.9.4 for Android and HarmonyOS. The site Mac zip was
  restored from the original 26.12.13 full update with the original
  signed executables and notarization ticket. Its archive checksum and
  the signature over the original feed were regenerated. Old iOS install
  links now resolve to the restored manifest. Installed copies were
  left in place.

- **Ships.** Separate gateway and model choices for AX Agent, translation,
  speech recognition and speech synthesis. Codex and Claude conversations
  can translate per session. Desktop starts with translation on and CLI
  with it off. Claude Desktop sends through the native composer and can
  recover missing controls through AX Agent. Working and Worked each have
  six styles. A new reader sees the latest step and a one-line summary.
- **Built.** Released as `v26.12.24` from `0b86f87d`, the clean merge of
  [PR #561](https://github.com/psyche08/Muster/pull/561). Apple build 355,
  Android version code 12 and HarmonyOS version code 59.
- **Original distribution.** GitHub carried the Apple silicon portable
  without a default policy, matching host sources, APK, HAP and checksums.
  The site carried the Mac build with site policy, signed update feed and full
  package, host sources, registered-device iOS OTA, APK and HarmonyOS
  designated-device installation. Windows and Linux retained their downloads.
- **Verified.**
  - All seven integration checks passed. Android passed 46 unit tests.
    Ten OTA and IPA tests passed. The iOS 17 minimum, entitlements and all
    five registered devices were preserved. The IPA SHA-256 is
    `ef9c18da5ed7e421ef6913da94697b17c8c1e325ca190d55724cf2ed5d7a847e`.
  - Apple accepted the site (`3d99a30b`) and GitHub (`4223af31`) builds.
    Both passed stapling, Gatekeeper, File Protection and release ancestry
    checks. All 13 Mach-O files matched each corresponding full update.
    The installed site build retained its device identity, launched the
    daemon and GUI and reported the merge commit with the updater present.
  - GitHub reported the expected tag and five digests. HTTPS readback
    matched 22 files and seven routes and verified the desktop signature.
    The HarmonyOS installer host returned the signed descriptor and icon,
    correct file lengths and HTTP 206 for descriptor and HAP ranges.
    The full download and all 205 reassembled ranges matched the signed HAP.
  - A registered HarmonyOS phone upgraded from 1.6.1 with the same signing
    certificate through hdc and launched the release. An Android 15 emulator
    retained its identity across the signed upgrade from 1.9.4. The APK
    passed signature and 16 KiB alignment checks.
- **Open.** No Android hardware or Huawei Browser installation was tested.
  The installer host was slow on full HAP transfers. The download site's
  HAP matched the signed original. A physical iPhone exercised all 36
  display pairs on the earlier validation build. It was unavailable for
  final build 355.

## 26.12.13 (2026-12-24)

- **Ships.** Codex session creation distinguishes local and remote projects
  with the same name. The new session picker offers models and reasoning
  levels reported by the target. Claude can restore a collapsed sidebar.
  The desktop integration removes legacy launch overrides that interfered
  with ChatGPT Remote. A background Mac update preserves window focus.
- **Built.** Tag `v26.12.13`, commit `5bdd073f`, Apple build 345. Both
  Apple platforms use the same clean merge of
  [PR #553](https://github.com/psyche08/Muster/pull/553).
- **Published.** [GitHub](https://github.com/psyche08/Muster/releases/tag/v26.12.13)
  carries the Apple silicon portable without default rules, the host
  sources and checksums. The download site
  carries the Mac build with the site policy, full update, signed feed,
  host sources and registered-device iOS OTA. Other platforms kept their
  previous downloads.
- **Verified.**
  - All seven source PR checks and ten local OTA and IPA tests passed.
    After correcting stale build paths and the iOS deployment target,
    the builds passed with the merged source stamp and iOS 17 minimum.
  - Apple accepted both Mac submissions (site `0b9abb60`, GitHub
    `ab9aa126`). Both stapled bundles passed Gatekeeper, signing,
    ancestry and File Protection checks. All 13 Mach-O files in each
    portable matched its full update byte for byte.
  - The published tag and three GitHub assets matched. HTTPS readback
    verified 16 site files, seven download routes and the feed signature.
    The IPA retained all five registered devices and the previous
    entitlements. Its SHA-256 is
    `e60591e8868cf5a8b9990e856e715aab6857efab55fb1229a5a81ae596b13dbd`.
  - Two Macs installed the site build with the updater. Each retained
    its background state and passed daemon, GUI and paired RPC checks
    from the other Mac.
- **Open.** No new provider send or physical iOS installation was tested
  during publication. No TestFlight build was submitted. Superseded
  downloads remain available pending approval to remove them.

## 1.9.7 (2026-12-23)

- **Ships.** File Protection recognizes configured signed applications
  without requiring library validation ([ADR 0023]). AX recovery runs
  inside the admitted operation and verifies uncertain delivery without
  replay. Session creation refreshes provider locations, supports named
  Orca agents and DeepSeek Harness, and recovers the Codex project picker
  and Claude model upgrade notice. Apple viewers can fetch original images
  and open explicitly exported workspace previews.
- **Built.** Tag `v1.9.7`, commit `054b4381`, Apple build 335. The
  [source PR](https://github.com/psyche08/Muster/pull/545) also contains
  two later changes for Rust compatibility, event storage and profile
  lookups. They are outside the tagged binaries.
- **Published.** [GitHub](https://github.com/psyche08/Muster/releases/tag/v1.9.7)
  carries the Mac portable without a default policy, host sources and
  checksums. The download site carries the
  policy build, its full update, signed feed, host sources and iOS OTA for
  five registered devices. Other platforms retained their versions.
- **Verified.**
  - Source and CI. Image regressions passed locally. All nine PR checks
    passed on `94f2d0ed` after hosted Mac capacity retries. One local
    logging test failed with a shell log filter and passed three times
    with the default filter.
  - Apple accepted both Mac submissions (site `d561fcaa`, GitHub
    `1432efe7`). Both stapled bundles passed Gatekeeper. For each build
    the signed executables match the corresponding full package.
  - Delivery. Checked all three GitHub asset digests and the published tag.
    Read back all 19 site files and six download routes over HTTPS,
    checked the feed signature and matched the iOS provisioning profile
    to 1.9.6. The IPA SHA-256 is
    `49079a716d9bfcab62c9d7bac3379baee04141f84cf5ea69fdb3876ea12b117c`.
    The site full package SHA-256 is
    `a2520fdf64de0e8f286f1176eea32cc64c1975389a4160255bccae125afeda9e`.
  - Installation. A paired Mac confirmed the site upgrade from validation
    build 334 to 335, including the GUI, daemon and updater. Paired reads
    verified three original PNGs and the two providers' test histories.
    Creation, switching and reply isolation were exercised on build 334.
- **Open.** No physical iOS installation was performed. The Mac retained
  its enabled build 326 File Protection extension. Standing Unlock recovered
  automatically after a watchdog relock. Long-term stability remains open.

## 1.9.6 (2026-12-22)

- **Ships.** Locked Use survives a stop of the daemon. A daemon that stopped
  while it held its standing unlock was gone before its cover came down, and
  the next one refused Locked Use until logout. It now relocks and takes the
  cover down before it stops ([ADR 0004]). A desktop update ends the standing
  unlock with the ordinary relock instead of being refused by it ([ADR 0021]).
  iOS carries no other change.
- **Built.** `54cad34e`, tag `v1.9.6`, Apple build 323, on M4mini. One Mac
  build per destination from that commit ([ADR 0021], [ADR 0023]): the GitHub
  build carries no default file protection policy, and the update site's
  build carries the same owner's policy as 1.9.5. The Developer ID profiles
  were borrowed from the installed 1.9.5 app by UUID and removed afterwards.
  The dSYMs are kept with the release files and not published.
- **Published.** macOS on GitHub (the policy-less build, with the host
  sources archive and `SHA256SUMS`) and the update site (the policy build:
  notarized Velopack portable, full package, signed feed, and the host
  sources archive). Registered-device iOS OTA build 323. Windows stays on
  1.9.4 (308), Android and HarmonyOS on 1.9.4, Linux on 1.8.1.
- **Verified.**
  - Source: `scripts/desktop-version.py --check` reports 1.9.6, and
    `verify-release.sh` found both packaged apps built from `54cad34e`. The
    new shutdown test fails without the fix and passes with it.
  - Local tests: the full workspace run on M4mini had three failures.
    `monitors_helper` fails on this Mac's unnamed display. `pair`
    `create_invite_join_approve_call_and_remove` and `access`
    `catalog_watch_coalesces_changes_and_invalidates_ownership_immediately`
    also fail intermittently on the source from before this change.
  - CI: the pull request was merged at the owner's word before its Linux and
    macOS checks had finished. On `54cad34e` every hosted job passed except
    macOS, which failed `concurrent_service_streams_reuse_one_peer_connection`
    and `capture_first_output_enters_and_admit_flushes_restamped`. Both
    passed locally in the full run and in three separate runs. The rerun of
    that job had not finished at publication.
  - Signing: both builds were notarized and accepted (GitHub `4511018c`,
    site `f6106446`). Both stapled apps passed Gatekeeper ("Notarized
    Developer ID").
  - Publication: 14 staged files were checked by SHA-256 on the server and
    promoted in release order, and all 19 public paths were read back with
    `no-store`. The GitHub release was created as a draft, its digests
    checked, then published as latest. GitHub zip SHA-256
    `cf322b59702071fd202ffe411625f561aa8aa992bbb493e68acf06d0f01e1cfe`;
    site full package SHA-256
    `6356337b9bb4cc2367664cd38e66569627d5694c82d43b81e193597c7ce7dab8`;
    host sources archive SHA-256
    `826b5302ad4e2275af22fabd448ad9ab24f1ab2e720398e0f25f604ba83febcd`.
  - iOS: signed with the five-device profile `fd23ed6a`; its device list
    matches the 1.9.5 IPA. IPA SHA-256
    `c11c41ed166309c2c992dfe6a0bd3ca9975f23cead50509966125ac589f74d09`.
- **Open.** No Mac or phone was updated from the published files yet, and the
  fix has not been exercised on a locked Mac. A Mac that already refuses
  Locked Use needs one logout and login; the update does not clear it.

## 1.9.5 (2026-12-21)

- **Ships.** A smaller Mac package, with nothing else changed from 1.9.4. The
  corresponding source of the remote-desktop host (Sunshine and Moonlight,
  GPLv3) is published beside the app instead of inside it, without AMD
  AMF's prebuilt Windows FFmpeg binaries, and
  `Contents/Resources/ThirdParty/Host-Sources.txt` names the archive, its
  SHA-256 and where to get it ([ADR 0016], [ADR 0021]). Release executables
  are stripped of local symbols with their dSYMs kept, and Rust builds use
  thin LTO with one codegen unit ([ADR 0018]). The full package fell from
  762 MB to 62 MB and the installed app from 892 MB to 139 MB.
- **Built.** `119e409f`, tag `v1.9.5`, Apple build 321, on M4mini. One Mac
  build per destination from that commit ([ADR 0021], [ADR 0023]): the
  GitHub build carries no default file protection policy, and the update
  site's build carries the same owner's policy as 1.9.4. The Developer ID
  Presence and file protection profiles were borrowed from the installed
  1.9.4 app by UUID and removed afterwards. The build-deps codec submodules
  were seeded from the local cache of the same pins after GitHub clones
  failed. The dSYMs are kept with the release files and not published.
- **Published.** macOS on GitHub (the policy-less build, with the host
  sources archive and `SHA256SUMS`) and the update site (the policy build:
  notarized Velopack portable, full package, signed feed, and the host
  sources archive). Registered-device iOS OTA build 321. Windows stays on
  1.9.4 (308), Android and HarmonyOS on 1.9.4, Linux on 1.8.1.
- **Verified.**
  - Source: `scripts/desktop-version.py --check` reports 1.9.5;
    `check-fileguard.py` passed for both builds; `package-macos.sh` checked
    the host sources archive against `Host-Sources.txt` and every shipped
    executable's dSYM UUID, and accepted the GitHub build without a policy
    and the site build with the given policy. Both builds produced the same
    host sources archive, SHA-256
    `8851b35ff82216571b353a48f7868800fb6cca527cfbbdb039fcfe122e670a49`.
  - Signing: both builds were notarized and accepted (GitHub `03dc7623`,
    site `3a20aa18`). The stapled GitHub app and the site's portable app
    passed Gatekeeper ("Notarized Developer ID").
  - Publication: 14 staged files were checked by SHA-256 on the server and
    promoted in release order, and all 19 public paths were read back with
    `no-store`. The GitHub release was created as a draft, its digests
    checked, then published as latest. GitHub zip SHA-256
    `b2032efb317c4aabbbf0443fb2e52ab974ee9f711cfc40534bcc37b2423399f2`;
    site full package SHA-256
    `93df457dec73a7529cc44c75703880021e89ac910dae9edc0dc4b114055f2fe7`.
  - iOS: the first archive signed with the stale four-device profile
    `40d28e33` and was briefly live on the site. It was re-archived with the
    five-device profile `fd23ed6a` of the 1.9.4 IPA, whose device list it
    matches, and republished; IPA SHA-256
    `b0f3d4369ca6aa048ad68dee19ca0bd0d89668710dd84d44e37b12fd5856e039`.
- **Open.** No Mac or phone was updated from the published files yet. The
  1.9.4 full package stays on the update site until it is pruned with the
  owner's approval. Hosted CI is reported in the source pull requests
  (#538, #541), not for the release.

## 1.9.4 (2026-12-21)

- **Ships.** Prompts to a running Codex or Claude desktop app take
  Accessibility first, with app-server IPC and the Claude peer as fallbacks,
  and Muster no longer opens the Codex app to start a session ([ADR 0005],
  [ADR 0006]). The Locked Use cover stays up until the lock screen shows
  ([ADR 0004]). AX errors classified by their header, bounded `musterd` and
  `l4forwarder` logs, and Orca in New session ([ADR 0006], [ADR 0011],
  [ADR 0022]). The AX agent filled in from CatBoss or Magpie and accepting a
  base URL that ends in `/v1`; failure screenshot analysis removed
  ([ADR 0024], [ADR 0022]). File protection: the profile points at a policy
  file, every list entry has a description, recent records fold by program,
  and **Export policy** saves the rules shown ([ADR 0023]). Claude Cloud
  sessions read with the Claude CLI's own Keychain item, and the CLI ends
  quietly on a closed pipe. Windows changes of the same period shipped as
  Windows 1.9.4 (308).
- **Built.** `80b740c2`, tag `v1.9.4`, Apple build 312. One Mac build per
  destination from that commit ([ADR 0021], [ADR 0023]): the GitHub build
  carries no default file protection policy; the update site's build carries
  the owner's policy, the five rules applied on the owner's Mac, as
  `FileGuardDefaultPolicy.json`. The policy file is not in the repository.
  On the release Mac for phones: the HarmonyOS HAP (1.9.4, code 58) from
  `2121bf05` and the Android APK (1.9.4, code 11) from `a119eb81`. Both differ
  from the tag only in their version numbers, comments and records, the
  wording of two refusals a Mac's daemon sends, and for the APK the app
  module's NDK pin. The first APK, built from `2121bf05`, carried an
  unstripped 375 MB `libmuster_jni.so` (428 MB in all) and was not published
  ([ADR 0020]).
- **Published.** macOS on GitHub (the policy-less build) and the update site
  (the policy build: notarized Velopack portable, full package, signed feed).
  Registered-device iOS OTA build 312, and build 312 submitted to TestFlight
  beta review for the public group. Windows 1.9.4 (308): the managed update,
  the MSI and its corresponding sources on the GitHub release, and the update
  site's Windows card. Android 1.9.4 and HarmonyOS 1.9.4 on the GitHub
  release and the update site, with the first signed HarmonyOS install
  manifest and its icon ([ADR 0021]). Linux stays on 1.8.1.
- **Pruned.** From the update site, after the owner's approval: the 1.9.3
  full package and the three hash-named iOS files of build 292. Ten older
  superseded files remain.
- **Verified.**
  - Source: `scripts/desktop-version.py --check` reports 1.9.4;
    `verify-release.sh` accepted the daemon's build stamp for both builds;
    `check-fileguard.py` passed before and after `vpk pack` for both;
    `package-macos.sh` accepted the GitHub build without a policy and the
    site build with a policy equal to the file it was given.
  - Signing: built with the Developer ID certificate that the Presence and
    file protection profiles list. Both builds were notarized and accepted
    (GitHub `669cdb16`, site `911b3bcc`). The stapled GitHub app passed
    `stapler validate` and Gatekeeper ("Notarized Developer ID"). The site's
    unstapled update portable has the notarized app's CDHash and passed
    Gatekeeper online.
  - Publication: the GitHub zip and the site's portable carry `UpdateMac` and
    `sq.version` 1.9.4; the feed names this run's full package with its
    SHA-256 and size and verifies with `release-public.pem`. 13 staged files
    were checked by SHA-256 on the server and promoted as packages, hash-named
    iOS manifests, aliases, checksums, feed and `version.json`, then the six
    copies of the shared page, where only the Mac and iOS cards and the iOS
    release time changed. All 18 were read back with `no-store`. The GitHub
    release was created as a draft, its digests checked, then published as
    latest. GitHub zip SHA-256
    `89c40bb3977b737899cabb5ea37f986402b7899233890f86487186a4b3224f76`;
    site full package SHA-256
    `a9810770449f6c43e2048c3face1c01a2fd3b9033777881e24d4230273334d40`.
  - iOS: archived with the live five-device team profile in place of the
    stale four-device one; the archive's devices match the 1.9.3 IPA's.
  - Phone packages: the APK reads 1.9.4 (11) in its badging, `apksigner`
    verifies the release certificate (SHA-256 `c427600e…`), `zipalign -c -P
    16` passes, and both of its libraries have 0x4000 LOAD alignment and no
    debug sections; it is 91 MB. The HAP passes `verify-app` with the release
    certificate and an internal-testing profile and reads 1.9.4 (58); like
    1.9.2 it is built in debug mode. `harmonyos-manifest.py` wrote the
    manifest from the HAP; Huawei's manifest-sign-tool 1.0.0 signed it with
    the HAP's key and verified it, and `harmonyos-manifest.py check` accepted
    it.
  - Phone publication: 7 staged files were checked by SHA-256 on the server
    and promoted as the APK, HAP, icon, checksums and manifest, then the six
    copies of the shared page, where only the Android and HarmonyOS cards
    changed. All 12 were read back with `no-store`, and the manifest, icon and
    HAP also from the manifest's host. `publish-github.py --publish` uploaded
    the APK and HAP and merged `SHA256SUMS`; GitHub's digests match. APK
    SHA-256 `c15d7a069319b9e1bbdeed83c16f4d6b538f16d5959b57d82709a27a1714fe06`;
    HAP SHA-256
    `f4cdf07a0e2e810396a5b339465e735e8e9a813728a82aca27232366e370c396`;
    manifest SHA-256
    `82b2b524de138d7345dd2329f43371c524e678cf75ecab74381016a5939ed161`.
  - Installation: a separately notarized build of the same commit, not the
    published files, was installed by hand on one Mac before publication, and
    its file protection extension was updated to 312 there. Another Mac
    updated itself from the update site's feed to 1.9.4 (312), carrying the
    site's policy file; its app passes `codesign --strict` and Gatekeeper
    ("Notarized Developer ID"). For about an hour before, its updater refused
    the install 67 times because Mac protection had not finished.
- **Open.** No iOS, Android or HarmonyOS device was updated from the
  published files, and the HarmonyOS manifest has not been installed on a
  device: the test phones run 1.9.2, whose reminder opens the release page.
  Public TestFlight waits for beta review. Hosted CI is reported in each
  source pull request, not for the release.

## Windows 1.9.4 (308) (2026-12-21)

- **Ships.** Restore the 1.9.4 desktop label. Windows Installer and the
  executable FileVersion use the shared Apple build number for ordering
  ([ADR 0021](adr/0021-updates-and-distribution.md)).
- **Built.** Source `05aa4e49`, x64 Release MSI 1.9.308, assembly
  1.9.4.308 and FileVersion 1.9.308.0. The CLI reports 1.9.4. Apple
  project metadata is synchronized. No Apple build was published.
- **Verified.** Version and public content checks, packaging regression tests,
  compiled MSI tables and extracted file versions passed. Hosted CI and
  installed-device verification are reported separately in the pull request.
- **Published.** Managed Windows update only. The signed manifest and
  package were verified over HTTPS. The MSI has no Authenticode signature.
  SHA-256 `229c822dfad223052dc7adeaaf5ee269c873c287aec8fe835ca5ed24ef44cfa6`.

## Windows 1.9.4 (307), withdrawn (2026-12-21)

- **Built and published.** Source `f43e8b6f` used MSI 1.9.307 and a
  release-key signed manifest. No Apple release accompanied this Windows
  correction.
- **Withdrawn.** Windows Installer returned success when upgrading from
  1.9.6 but skipped the lower-versioned GUI component before removing the
  previous product. The prior signed feed was restored. An affected
  machine with a missing GUI requires Windows Installer repair or a
  machine installation of the replacement package. Preserve the enrollment.

## 1.9.3 (2026-12-18)

- **Ships.** File access policies as block and allow lists, and file
  protection logging off the decision path ([ADR 0023]). Orca started hidden
  when it is not running ([ADR 0011]). One key sender for desktop apps with a
  measured process route ([ADR 0006]), and the background `muster ax`
  commands of the AX agent add-on ([ADR 0024]). A Remote viewer that types on
  the Mac lock screen and reconnects after sleep ([ADR 0016]). Update
  reminders once per version a day, and HarmonyOS updates through the system
  installer ([ADR 0021]). The Codex desktop worker found under the app's
  helper, and side chats that say why they cannot answer ([ADR 0007]). Ending
  a session's idle process ([ADR 0008]). The Windows shell changes of the same
  period are in the source but not in this release.
- **Built.** `9611b658`, tag `v1.9.3`, Apple build 292. The version is
  anchored to the first integration after `c60ed842`.
- **Published.** macOS on GitHub and the update site (notarized Velopack
  portable, full package, signed feed). Registered-device iOS OTA build 292.
  HarmonyOS stays on 1.9.2 (57); Windows, Linux and Android stay on 1.8.1;
  public TestFlight stays on 1.9.2 (277).
- **Verified.**
  - Source: `scripts/desktop-version.py --check` reports 1.9.3;
    `verify-release.sh` accepted the daemon's build stamp;
    `check-fileguard.py` passed before and after `vpk pack`.
  - Signing: built with the Developer ID certificate that the Presence and
    file protection profiles list. Notarization accepted; stapled app passed
    `stapler validate` and Gatekeeper; the unstapled update portable has the
    same CDHash.
  - Publication: the GitHub zip, update portable and full package carry
    `UpdateMac` and `sq.version` 1.9.3; the feed verifies with
    `release-public.pem`. 13 staged files, promoted as packages, hash-named
    iOS manifests, aliases, checksums, feed and `version.json`, then the six
    copies of the shared page, all read back with `no-store`. The GitHub
    release was created as a draft, its digests checked, then published as
    latest.
  - iOS: automatic signing first chose an older team profile with four
    devices; the archive was redone with the five-device profile and the
    first archive was not published.
- **Open.** No Mac or iOS device was installed or updated from the published
  files. Old site files were not pruned.
- **Record.** Archived [0541](adr/archive/0541-release-1-9-3.md).

## 1.9.2 (2026-12-17)

- **Ships.** The Presence enrollment travels only with a presence proof
  ([ADR 0003]). A desktop app launch's passed signature check is reused for a
  minute ([ADR 0005]). A speculative permission-card read never starts Locked
  Use, and locked control and the standing unlock start on ([ADR 0004]). The
  file access policy installs before the extension, new rules stop only the
  processes they list, and signed builds save an MDM profile for the
  extension ([ADR 0023]). The HarmonyOS bridge links `libtime_service_ndk.so`
  ([ADR 0020]).
- **Built.** `0e91bf6d`, tag `v1.9.2`, Apple build 277, HarmonyOS code 57.
  Anchored after `3cb5792e`. Builds for two earlier anchors were stopped
  before packaging: the first so that the locked-control change ships, the
  second because the HAP failed to link.
- **Published.** macOS, registered-device iOS OTA and HarmonyOS
  (`internaltesting` profile) on GitHub and the update site. After
  publication, build 277 also went to the public TestFlight group. Windows,
  Linux and Android stay on 1.8.1.
- **Verified.**
  - Source: version check reports 1.9.2; `verify-release.sh` and
    `check-fileguard.py` passed.
  - Signing: notarization accepted, staple and Gatekeeper passed; the feed
    verifies with `release-public.pem`. The IPA reads 1.9.2 (277) with five
    registered devices; `verify-app` accepted the HAP at 1.9.2 (57).
  - Publication: 20 files staged and promoted in order (packages, hash-named
    manifests, aliases, checksums, feed and `version.json`, pages) and read
    back with `no-store`. The page's install link resolves through
    `manifest.plist` to the build 277 IPA. GitHub release is latest; digests
    match.
  - TestFlight: build 277 processed as VALID, submitted 2026-12-17, approved
    early on 2026-12-18 and `IN_BETA_TESTING` externally. It expires on
    2027-03-17.
- **Open.** The owner chose to publish without a device check of the
  locked-control change. No device was installed before publication, and no
  TestFlight installation was checked after approval. Old iOS and HarmonyOS
  files were not pruned.
- **Record.** Archived [0523](adr/archive/0523-release-1-9-2.md).

## 1.9.1 (2026-12-16)

- **Ships.** Provider quota windows read through each provider's CLI
  ([ADR 0013]). Lower idle CPU on the watched catalog path ([ADR 0009]). A
  Codex thread continued in Muster's own app-server child while the Codex app
  is closed, and Codex desktop approvals answered over the app-server IPC
  ([ADR 0005]). The Orca terminal of a CLI found by its process ([ADR 0011]).
- **Built.** `7211b0f1`, tag `v1.9.1`, Apple build 271. Anchored after
  `e6b60aef`.
- **Published.** macOS only, on GitHub and the update site. iOS stays on 1.8.3
  (253); Windows, Linux, Android and HarmonyOS stay on 1.8.1.
- **Verified.** Version check, `verify-release.sh` and `check-fileguard.py`
  passed. Notarization, staple and Gatekeeper passed. Both packages carry
  `UpdateMac` and `sq.version` 1.9.1, and the feed verifies with
  `release-public.pem`. 11 files staged, promoted (package, aliases and feed,
  pages) and read back. GitHub digests match.
- **Open.** No Mac was installed ahead of publication; installed Macs take it
  from the feed, which is not confirmed here. No iOS build or pruning.
- **Record.** Archived [0518](adr/archive/0518-release-1-9-1.md).

## 1.9.0 (2026-12-16)

- **Ships.** The send and Locked Use fixes merged since 1.8.3 ([ADR 0004],
  [ADR 0005], [ADR 0007]), the review agent on a personal machine driven from
  a chat ([ADR 0024]), and the standing unlock under the Locked Use cover
  ([ADR 0004]).
- **Built.** `bbe41b54`, tag `v1.9.0`, Apple build 264. Anchored after
  `469f9332`.
- **Published.** macOS only, on GitHub and the update site. The feed was
  signed on another Mac with a copy of the feed key that the owner made. iOS
  stays on 1.8.3 (253); the other platforms stay on 1.8.1.
- **Verified.** Version check, `verify-release.sh` and `check-fileguard.py`
  passed. Notarization, staple and Gatekeeper passed. Both packages carry
  `UpdateMac` and `sq.version` 1.9.0; the feed names this run's package and
  verifies. 11 files staged, promoted and read back. Two Macs installed the
  portable before publication and passed bundle version, signature,
  `UpdateMac`, daemon commit and running-daemon checks.
- **Open.** No iOS build, other platform or pruning.
- **Record.** Archived [0512](adr/archive/0512-release-1-9-0.md).

## 1.8.3 (2026-12-14)

- **Ships.** Apple file and image previews, trace navigation and local usage
  windows ([ADR 0010]), the daily price catalog read from a public table
  ([ADR 0013]), and Orca agent selection in the new-session form
  ([ADR 0011]).
- **Built.** `f9718fde`, tag `v1.8.3`, Apple build 253. Anchored after
  `f5ebc1f1`.
- **Published.** macOS (portable and signed feed) and registered-device iOS
  OTA build 253. Windows, Linux, Android and HarmonyOS stay on 1.8.1.
- **Verified.**
  - Source: 157 Orca tests and 60 Apple menu, trace and preview tests passed.
    A Mac conversation suite failed 29 assertions in five scroll tests; the
    same failures occur on the 1.8.2 source.
  - Signing and publication: entitlement, ancestry, notarization, staple,
    Gatekeeper and feed checks passed. 22 site files and both GitHub digests
    matched. The iOS OTA kept all five registered devices.
  - Installation: four paired Macs installed the portable and passed launch
    job, app, daemon, identity and peer RPC checks.
  - Acceptance: an installed Mac created a fresh Codex CLI session on another
    Mac and got one user turn, the exact reply and a delivery receipt. The
    installed Orca read probe passed. All four daemons cached the same price
    catalog revision.
- **Open.** Live Orca agent creation and DSH delivery, the unattended update
  timer, TestFlight and a physical phone installation.
- **Record.** Archived [0500](adr/archive/0500-apple-session-inspection.md)
  (filed under conversation-ui).

## 1.8.2 (2026-12-14)

- **Ships.** Agent delivery and desktop IPC changes ([ADR 0005]), menu
  changes, and device controls with bounded send failure reports
  ([ADR 0003]), through `6f4cfc26`.
- **Built.** `00616455`, tag `v1.8.2`, Apple build 251.
- **Published.** macOS and registered-device iOS OTA build 251. Windows,
  Linux, Android and HarmonyOS stay on 1.8.1. External TestFlight stays off.
- **Verified.** Entitlement, ancestry, notarization, staple and Gatekeeper
  passed; the feed verified on public download; the rebuilt full package has
  the portable's CDHash. The iOS OTA kept all five devices. 22 site files and
  both GitHub digests matched. Four paired Macs installed the portable. On one
  Mac the first attempt rolled back after its confirmation channel timed out;
  a second paired viewer confirmed the retry. All four passed bundle, daemon,
  launch job, identity and peer RPC checks.
- **Open.** The unattended update timer, TestFlight, a physical iOS
  installation and the oldest supported OS. Xcode reported deployment target
  and concurrency warnings.
- **Record.** Archived [0499](adr/archive/0499-release-1-8-2.md).

## 1.8.1 (2026-12-13)

- **Ships.** The single ChatGPT Dots home conversation ([ADR 0007]) and the
  Windows Codex title menu ([ADR 0019]). Hosts and viewers both need the new
  Dots mapping.
- **Built.** `daf4d624`, tag `v1.8.1`, Apple build 241, Android code 9,
  HarmonyOS code 55. Anchored after `d8966da2`.
- **Published.** Six platforms on GitHub and the site: macOS portable and
  signed feed, registered-device iOS OTA 241, Windows x64 ZIP, Linux ARM64
  server, Android APK and HarmonyOS internal-testing HAP.
- **Verified.** Six GitHub digests and 24 site files matched with `no-store`.
  Apple signing, notarization, staple and Gatekeeper passed; the full update
  matched its signed feed. Windows payload and corresponding sources passed;
  the ZIP has no Authenticode signature. The Linux server tools and TUI
  started and exited in an isolated ARM64 container. Android kept its release
  certificate; HarmonyOS passed certificate and profile checks.
- **Open.** No TestFlight submission or new device installation. Dots
  acceptance is limited to read-only checks. Oldest supported OS untested.
- **Record.** Archived [0490](adr/archive/0490-release-1-8-1.md).

## 1.8.0 (2026-12-13)

- **Ships.** Paired administrators, agent continuity, the Linux server TUI
  and its service bound to a local account ([ADR 0003]), and the Windows
  elevation fix ([ADR 0019]). The download page gains optional Linux ARM64
  server and HarmonyOS internal-testing cards ([ADR 0021]).
- **Built.** `0b8b8187`, tag `v1.8.0`, Apple build 239, Android code 8,
  HarmonyOS code 54. Anchored after `c0fd3ddc`.
- **Published.** Six platforms: macOS portable and signed feed,
  registered-device iOS OTA 239, Windows x64 ZIP, Linux ARM64 server, Android
  APK and HarmonyOS internal-testing HAP.
- **Verified.** Six GitHub digests and 24 site files matched staging. Mac
  notarization, staple, Gatekeeper and the signed feed passed. The Windows
  payload, the Linux ARM64 TUI under a PTY, Android signing continuity and
  HarmonyOS internal testing were checked. The Windows ZIP has no
  Authenticode signature.
- **Open.** No installation, paired send acceptance or TestFlight submission.
- **Record.** Archived [0487](adr/archive/0487-release-1-8-0.md); the
  publication evidence is in archived
  [0488](adr/archive/0488-windows-codex-title-menu.md).

## 1.7.2 (2026-12-12)

- **Ships.** The Claude question page readiness fix ([ADR 0006]), and the
  first Windows and Android downloads beside the Apple ones ([ADR 0021]).
- **Built.** `8d53e1bd`, tag `v1.7.2`, Apple build 218, Android code 7,
  HarmonyOS metadata code 53. Anchored after `1fb33727`.
- **Published.** On GitHub and the site: notarized Mac portable, Windows x64
  ZIP with its corresponding sources (manual installer with UAC, no
  Authenticode signature, no MSI feed), and the ARM64 release-signed APK. The
  signed Mac feed and the registered-device iOS OTA build 218 on the site.
- **Verified.**
  - Source: page, archive and pruning tests passed (16).
  - Apple: stamp, ancestry, Developer ID, notarization, staple and Gatekeeper
    passed; portable and full package match by CDHash; the feed verified.
  - Windows: 100 payload files, the pinned manifest and the daemon stamp
    passed; the ZIP carries the reused host and viewer sources and eight
    terminal source archives.
  - Android: v2 signature, version code 7, ARM64 ABI and 16 KB alignment
    passed. This is the first release certificate; later Android upgrades
    must use it.
  - Publication: four GitHub digests and 18 site files matched; the GitHub
    and site installers are byte-identical.
- **Open.** No TestFlight, device installation or runtime acceptance. The
  installed question flow and the oldest supported OS are unverified.
- **Record.** Archived [0466](adr/archive/0466-release-1-7-2.md).

## 1.7.1 (2026-12-12)

- **Ships.** The custom reply fix, the phone actions and the Orca changes
  merged since the beta.
- **Built.** `64ac1ef0`, tag `v1.7.1`, Apple build 215, Android code 6,
  HarmonyOS code 52. Anchored after `50c5f81c`.
- **Published.** The same stapled Velopack portable on GitHub and the site,
  the signed feed, the registered-device iOS OTA build 215, and an internal
  TestFlight export from the same archive. External testing was not
  requested.
- **Verified.** Version, ancestry and daemon stamp passed; hosted Actions
  were disabled. Notarization, staple and Gatekeeper passed; the portable
  carries `UpdateMac` and `sq.version` 1.7.1 and matches the full package by
  CDHash. 15 site files matched with `no-store`; the feed verified; the
  previous package and IPA return 410. App Store Connect reports 1.7.1 (215)
  VALID and `IN_BETA_TESTING` internally.
- **Open.** No device installation or runtime acceptance. The oldest
  supported system is unverified.
- **Record.** Archived [0464](adr/archive/0464-release-1-7-1.md).

## 1.7.0-beta1 (2026-12-10)

- **Ships.** Sixteen integrations since 1.6.1, and the first prerelease
  label: the label belongs to the published package, not to the bundle
  ([ADR 0021]).
- **Built.** `64bbc8ae`, tag `v1.7.0-beta1`. The bundles report 1.7.0, Apple
  build 206; Velopack's `sq.version` reports 1.7.0-beta1. Windows, Android
  and HarmonyOS versions move to 1.7.0, with Android code 5 and HarmonyOS
  code 51. Anchored after `8d2b4d84`.
- **Published.** GitHub prerelease with the notarized portable; the site's
  single latest-only feed and the registered-device iOS OTA build 206.
  Phones are not reminded of prereleases, so no phone packages were
  attached.
- **Verified.** Release script tests cover labelled feeds and page arguments.
  Stamp, ancestry and fingerprints passed; notarization, staple and
  Gatekeeper passed; the full package matches the portable by CDHash. The
  feed was signed on the Mac that holds the release key from a package copy
  that `sign-feed.py` checked, and verified there, locally and after
  publication. 15 site files matched; the pruner kept the labelled feed.
- **Open.** No TestFlight build, Windows or phone package. No installed build
  had taken the update yet.
- **Record.** Archived [0453](adr/archive/0453-release-1-7-0-beta1.md).

## 1.6.1 (2026-12-08)

- **Ships.** Linux devices with a TPM key, the macOS LaunchAgent written
  locally with automatic start, and a restart that leaves the setup sheet
  first, also after an update ([ADR 0018]). Live iOS raw text and opaque
  Mermaid edge labels ([ADR 0010]).
- **Built.** `ac21d963`, tag `v1.6.1`, Apple build 189, Android code 4,
  HarmonyOS code 50. Anchored after `8e561a11`.
- **Published.** Mac portable and signed feed, registered-device iOS OTA 189
  and internal TestFlight. At the owner's request, build 189 was also added to
  the public beta group and submitted for review on 2026-12-08.
- **Verified.** Version check and daemon stamp passed; notarization, staple
  and Gatekeeper passed; the full package matches by CDHash; the feed lists
  only 1.6.1 and verifies. The IPA covers four devices. All files matched;
  the 1.6.0 update package and IPA were pruned and return 410.
- **Open.** Beta review was pending at the time of the record. No Windows
  portable. The update exit path was not exercised on an installed build.
  Physical iPhone installation untested.
- **Record.** Archived [0407](adr/archive/0407-product-version-1-6-1.md).

## 1.6.0 (2026-12-08)

- **Ships.** Main's changes since the 1.5.0 branch point, merged with the
  1.5.0 line so that nothing 1.5.0 shipped is lost. That line's six records
  were renumbered after main's latest. The product version milestone became
  a list ([ADR 0021]).
- **Built.** `4fe2b0aa`, tag `v1.6.0`, Apple build 183, Android code 3,
  HarmonyOS code 49. Anchored after `1e42c76f`.
- **Published.** Mac portable and signed feed (listing only 1.6.0),
  registered-device iOS OTA 183 and internal TestFlight. Not submitted for
  external testing.
- **Verified.** Version check and daemon stamp passed; notarization, staple
  and Gatekeeper passed; the full package matches by CDHash; the feed
  verifies. The IPA covers four devices; App Store Connect reports 183 VALID
  in internal testing. All files matched; the 1.5.0 update package and IPA
  were pruned and return 410.
- **Open.** No Windows portable. Physical iPhone installation untested.
- **Record.** Archived [0403](adr/archive/0403-product-version-1-6-0-on-main.md).

## 1.5.0 (2026-12-05)

- **Ships.** The development line that branched from main at PR #383: the
  Claude settings integration, the Windows UAC secure-desktop helper
  ([ADR 0016]), the Windows Codex desktop send calibration ([ADR 0005]),
  Apple Events checks off the daemon runtime ([ADR 0018]), paired host path
  validation ([ADR 0001]) and pairing promotion with one reader
  ([ADR 0002]). The product version 1.5.0 is set by a first-parent milestone
  ([ADR 0021]).
- **Built.** `bd01249e`, Apple build 176, Android code 2, HarmonyOS code 48.
- **Published.** Notarized Mac portable, registered-device iOS OTA 176 and
  internal TestFlight (one group).
- **Verified.** Notarization, staple and Gatekeeper passed. App Store Connect
  reports 1.5.0 (176) VALID. A Windows x64 portable was built on Windows; its
  GUI and daemon ran in the user's session, and a paired client read back the
  version, commit and identity. The GUI has no Authenticode signature.
- **Open.** Physical iPhone installation untested. The record does not say
  that the Windows portable was published.
- **Record.** Archived [0402](adr/archive/0402-product-version-1-5-0.md).

## 1.4.6 (2026-12-03)

- **Ships.** The first release built on main after the refactor line joined
  it (PR #373). The release sequence continues on main's first-parent
  history ([ADR 0021]).
- **Built.** `0b35fd9d`, tag `v1.4.6`, Apple desktop build 165, iOS build 141.
- **Published.** Notarized Mac ZIP and `SHA256SUMS` on GitHub; signed feed
  and registered-device iOS OTA on the site.
- **Verified.** 1,737 Rust tests and 134 Swift tests passed locally, 30
  ignored; hosted Actions were disabled. Ancestry, stamp, fingerprint,
  signature, feed, notarization, staple and Gatekeeper passed. The GitHub ZIP
  and the site portable are the same bytes. The IPA covers four devices. 14
  files matched before pruning; four superseded files were removed.
- **Open.** No end-user device installation.
- **Record.** Archived [0372](adr/archive/0372-main-release-line.md) (filed
  under updates-distribution).

## HarmonyOS build 47 (2026-12-03)

- **Ships.** The application manifest moves from 0.1.0 (code 1) to 1.0.47
  (code 47), above the 1.0.46 build on the enrolled phone, with the same
  bundle name ([ADR 0020]).
- **Built.** An unsigned SDK 26 release HAP. Its archive passed the
  integrity check and its manifest reports 1.0.47, code 47, debug off. The
  ARM64 Rust archive came from the verified LevelDB link build.
- **Published.** Not published.
- **Open.** The phone runs a debug provision. Moving to the release identity
  needs a vendor-issued release profile; a provision-type mismatch fails
  installation. In-place installation and launch of 47 are unverified.
- **Record.** Archived [0335](adr/archive/0335-harmony-device-version-47.md).

## 1.3.5 (2026-12-03)

- **Ships.** The macOS Remote fix that keeps video running across
  overlapping pointer gestures ([ADR 0016]).
- **Built.** `296943d4`, macOS build 154, iOS build 140.
- **Published.** Signed feed, stable aliases and landing pages, after the
  immutable packages and manifest. Superseded packages pruned after the
  public check.
- **Verified.** Ancestry, fingerprint, stamp and signature checks passed;
  notarization, staple and Gatekeeper passed; the full update matches the
  portable; the feed verifies. 14 files matched over HTTPS; the iOS page
  resolves to the build 140 IPA; old packages return 410. Three Macs
  exchanged their bundles under an update lease, and another paired Mac
  confirmed each installation's identity and source stamp. Video and input
  acceptance on this commit is in archived
  [0367](adr/archive/0367-overlapping-remote-pointer-gestures.md).
- **Open.** Installation of iOS build 140 on a physical iPhone.
- **Record.** Archived [0368](adr/archive/0368-apple-release-1-3-5.md).

## 1.2.0 (2026-11-29)

- **Ships.** The Orca provider ([ADR 0011]), shared session routing and the
  AX work ([ADR 0006]), and the system LaunchAgent update fix
  ([ADR 0018]).
- **Built.** `1bc5fdc9`, from a local release snapshot that combines those
  lines with main. Only built artifacts were published. Apple build 139.
- **Published.** Notarized Apple silicon portable, signed feed and
  registered-device iOS OTA 139.
- **Verified.** Notarization, staple, Gatekeeper and Presence signing passed;
  the full package matches the notarized app. 14 files matched; old packages
  return 410 after pruning. Four Macs reported 1.2.0 and the release commit
  with their identities, relay and Vnet. The paired phone's installed-app
  list reported 1.2.0 (139).
- **Open.** The Windows node stayed on its previous build because the
  management login failed; Windows packaging and installation are
  outstanding.
- **Record.** Archived [0344](adr/archive/0344-version-1-2-0.md).

## 1.1.48 (2026-11-27)

- **Ships.** One shared main commit for every desktop build, joining the
  console worker's lineage to main ([ADR 0021]).
- **Built.** `45e088cc` (PR #359): Apple 1.1.48 (138) and Windows x64 1.1.128
  from the same commit.
- **Published.** Apple only: notarized portable, signed feed, GitHub release
  and registered-device iOS OTA. Public Windows distribution waits for
  Authenticode signing.
- **Verified.** The release PR reported no CI checks. Notarization,
  Gatekeeper, full update bytes and feed signature passed. On Windows the
  installer checked 99 manifest entries, the daemon carries the release
  commit, and the identity matched. Three signed-in Macs ran the release
  with their identities, relay and Vnet; a fourth received the bundle at the
  login window, with matching daemon hash and signature.
- **Open.** Runtime checks on the fourth Mac need a login. Remote-input
  acceptance and on-device iOS installation were not part of the run.
- **Record.** Archived [0327](adr/archive/0327-native-desktop-release.md)
  (filed under updates-distribution).

## 1.1.47 (2026-11-19) — prepared, not published

- **Ships.** Background-only native creation and Claude environments picked
  by their main folder ([ADR 0007]); Locked Use displays blackened with a
  gamma table ([ADR 0004]); Claude sidebar rows whose name includes their
  status ([ADR 0006]); a Multica run's grant closing after its first turn
  ([ADR 0014]); musterd under a system LaunchAgent ([ADR 0018]); hourly
  redacted log upload to the collector ([ADR 0022]).
- **Built.** The record sets 1.1.47 (137) in `project.yml` and the generated
  project only. Developer ID signing needed the owner's unlocked keychain.
- **Open.** The record holds no build or publication evidence, and the
  release ledger has no 1.1.47 line. The next published Apple build is
  1.1.48 (138).
- **Record.** Archived [0231](adr/archive/0231-release-apple-1-1-47.md).

## 1.1.46 (2026-11-16) — planned, no evidence

- **Ships.** A background Claude window for approval inspection
  ([ADR 0006]) and readmission of a removed device through a fresh
  administrator-approved Add ([ADR 0003]), with the desktop, transcript and
  session changes of PRs #210 and #235–#239.
- **Open.** The record states the plan only (GitHub portable, signed feed,
  iOS OTA, App Store export). It holds no build or publication evidence, and
  the release ledger has no 1.1.46 line.
- **Record.** Archived [0219](adr/archive/0219-release-apple-1-1-46.md).

## 1.1.45 (2026-11-14)

- **Ships.** The refreshed offline turn pricing catalog ([ADR 0013]).
- **Built.** `048336c2`, tag `v1.1.45`, Apple build 135.
- **Published.** Notarized Mac portable and signed update, GitHub release,
  registered-device iOS OTA and internal TestFlight.
- **Verified.** The daemon stamp matches and the binary carries the November
  catalog revision. Developer ID, Presence, notarization, staple and
  Gatekeeper passed; the full update matches the portable. The App Store
  export passed signature and entitlement checks; build 135 is VALID and
  `IN_BETA_TESTING` internally. 14 files, the feed signature, page links,
  manifest redirection and retired package responses passed. GitHub tag and
  digests match.
- **Open.** External beta submission left to the operator. No physical
  installation.
- **Record.** Archived [0211](adr/archive/0211-release-apple-1-1-45.md).

## 1.1.44 (2026-11-13) — planned, no evidence

- **Ships.** Existing desktop session operations bound to one window
  ([ADR 0006]).
- **Open.** The record plans a paired release with the two-window case
  exercised on an executor and the build submitted to the public TestFlight
  group. It holds no build or publication evidence, and the release ledger
  has no 1.1.44 line.
- **Record.** Archived [0209](adr/archive/0209-release-apple-1-1-44.md).

## Apple build 133 (2026-11-13) — macOS retest, not published

- **Ships.** Version 1.1.43 (133), with the same background session
  selection as build 132 ([ADR 0006]), so that a physical Mac retest is
  distinguishable from the previous run.
- **Open.** The record holds no build, installation or retest evidence.
- **Record.** Archived [0207](adr/archive/0207-apple-143-retest.md).

## 1.1.42 (2026-11-13) — planned, no evidence

- **Ships.** Desktop sessions located in the background for every operation
  ([ADR 0006]), after a locked-console test of 1.1.41 found no composer and a
  restoration timeout.
- **Open.** The record plans to exercise the signed build on the test
  executor before publishing. It holds no evidence, and the release ledger
  has no 1.1.42 line.
- **Record.** Archived [0206](adr/archive/0206-publish-apple-1-1-42.md).

## 1.1.41 (2026-11-13) — planned, no evidence

- **Ships.** A borrowed native session restored after an operation
  ([ADR 0006]).
- **Open.** The record plans GitHub, feed, iOS OTA and public TestFlight. It
  holds no evidence, and the release ledger has no 1.1.41 line. Two-device
  send and inspection acceptance stayed open.
- **Record.** Archived [0204](adr/archive/0204-release-apple-1-1-41.md).

## 1.1.40 (2026-11-13) — planned, no evidence

- **Ships.** Optional requester authentication for Locked Use on macOS
  ([ADR 0004]) and a Claude approval card found through its background
  sidebar ([ADR 0006]).
- **Open.** Build 130 was uploaded to Apple before distribution was paused
  (per archived 0204). The record holds no publication evidence, and the
  release ledger has no 1.1.40 line.
- **Record.** Archived [0202](adr/archive/0202-publish-apple-1-1-40.md).

## 1.1.39 (2026-11-13)

- **Ships.** Foreground handoffs kept out of occupied provider queues
  ([ADR 0006]) and recorded reasoning and tool descriptions shown inline
  ([ADR 0010]).
- **Built.** `3e1deedf`, tag `v1.1.39`, Apple build 129.
- **Published.** GitHub release, signed feed, registered-device iOS OTA, and
  build 129 submitted to the public TestFlight group.
- **Verified.** Developer ID, Presence, ancestry, notarization, staple and
  Gatekeeper passed. GitHub digests match. 14 files, links and cache headers
  passed; four superseded files were removed. Three Macs reported 1.1.39, the
  commit, their identities, relay and Vnet. Build 129 is VALID and was
  waiting for external review.
- **Open.** The iPhone was unavailable, so its installed version is
  unverified. External availability waited for Apple. The release ledger has
  no 1.1.39 line.
- **Record.** Archived [0198](adr/archive/0198-publish-apple-1-1-39.md).

## 1.1.38 (2026-11-12)

- **Ships.** The browser terminal identity probe through the installed CLI,
  native host and extension ([ADR 0015]).
- **Built.** `bc561678`, tag `v1.1.38`, Apple build 128.
- **Published.** macOS portable, signed feed and GitHub release;
  registered-device iOS OTA.
- **Verified.** Ancestry, stamp, Presence, notarization, staple, Gatekeeper
  and feed checks passed; the full update matches the install archive for the
  CLI, native host and extension. 14 files passed after four superseded files
  were removed. The test Mac installed the archive with its identity kept.
  Chrome loaded the extension from the installed app, the native host
  answered a 0.4.0 ping, and the skill ran with its overrides unset and read
  one account line before closing.
- **Open.** No physical iPhone installation.
- **Record.** Archived [0195](adr/archive/0195-publish-browser-terminal.md).

## 1.1.37 (2026-11-11)

- **Ships.** Trusted, task-scoped Multica dispatch on enrolled Macs
  ([ADR 0014]).
- **Built.** `3ff2da94`, tag `v1.1.37`, Apple build 127, linked for macOS 14.
- **Published.** macOS only, by the operator's choice: GitHub release and
  signed feed. The iOS manifest stays on build 126.
- **Verified.** Developer ID, Presence, ancestry, notarization, staple,
  Gatekeeper and feed checks passed; GitHub and site downloads were read
  back. Three enrolled Macs installed through independent jobs under the
  update lease and kept their identities, Accessibility and dispatch
  enrollment.
- **Open.** Locked issue execution was verified earlier on a diagnostic
  build, not on this release.
- **Record.** Archived [0188](adr/archive/0188-publish-macos-trusted-dispatch.md).

## 1.1.36 (2026-11-11)

- **Ships.** A new desktop session's model and effort chosen before its first
  message, advertised as `agent.native_create.options.v1` ([ADR 0007]).
- **Built.** `1319501a`, Apple build 126.
- **Published.** Mac portable and signed feed; registered-device iOS OTA 126.
- **Verified.** Stamp, ancestry, Presence, notarization, staple, Gatekeeper
  and feed passed. The IPA covers three devices and matches the manifest.
  14 files matched. With the owner's approval, seven superseded files were
  pruned and all 14 current files rechecked.
- **Open.** No installed Mac was updated and no iPhone was connected.
- **Record.** Archived [0182](adr/archive/0182-publish-native-create-options.md).

## 1.1.35 (2026-11-10)

- **Ships.** Status on the title line of iPhone catalog rows ([ADR 0020]).
- **Built.** `89e18f07`, Apple build 125.
- **Published.** Mac portable and signed feed; registered-device iOS OTA 125.
- **Verified.** Stamp, ancestry, notarization, staple, Gatekeeper and feed
  passed; the IPA matches the manifest. 14 files matched.
- **Open.** No physical iPhone check of the corrected rows.
- **Record.** Archived [0180](adr/archive/0180-compact-ios-catalog-status.md)
  (filed under mobile-apps).

## 1.1.34 (2026-11-10)

- **Ships.** One session row across Claude, Codex and DeepSeek ([ADR 0009]).
- **Built.** `3408c935`, Apple build 124.
- **Published.** Mac portable and signed feed; registered-device iOS OTA 124.
- **Verified.** Stamp, ancestry, notarization, staple and Gatekeeper passed;
  the full update and portable carry identical signed executables. The IPA
  covers three devices. 14 files matched; 12 superseded files were removed
  and six retired URLs return 410.
- **Open.** The published portable launched on a physical Mac, but its
  screen was locked and the rows were not exposed. No iPhone was present.
  Row alignment on an unlocked device is pending.
- **Record.** Archived [0179](adr/archive/0179-publish-unified-apple-catalog.md).

## 1.1.29 (2026-11-10) — targeted installation, not published

- **Ships.** Coalesced live session list updates ([ADR 0009]).
- **Built.** `75210e10`, one notarized Developer ID portable.
- **Verified.** Stamp, ancestry, Presence, notarization, staple and
  Gatekeeper passed. Three Macs installed the same portable with the update
  lease and kept their identities, Accessibility, relay and Vnet. On a
  98-row list the new build kept the scroll position over three 40-second
  observations, and daemon CPU fell on all three Macs (for example from 76.9%
  to 30.5% of a core).
- **Open.** Long-running list stability. No feed or mobile publication.
- **Record.** Archived [0169](adr/archive/0169-package-quieter-session-list.md).

## 1.1.28 (2026-11-09)

- **Ships.** Queued message actions, a growing history window and turn pages
  ([ADR 0010]); Multica task sessions and scoped browsing ([ADR 0014]);
  task sessions in the DSH App ([ADR 0012]); the daemon's main-thread event
  loop ([ADR 0018]); a locked permission-card read that reserves no provider
  queue ([ADR 0004]). Also a CLI build fix: `muster agent-watch` prints
  `unavailable` events ([ADR 0008]). Main had not built the CLI since the
  event was added, and no CI ran to catch it.
- **Built.** `26e1c01b`, Apple build 118.
- **Published.** Mac portable, full package and signed feed;
  registered-device iOS OTA 118.
- **Verified.** Stamp, ancestry, Presence, notarization, staple and
  Gatekeeper passed; the full package has the portable's CDHash. The profile
  covers three devices. 14 files matched; the feed verified; the 1.1.27
  manifest resolves to 118. Three Macs installed through one-shot jobs in
  their GUI launchd domains and kept their identities, Accessibility, relay
  and Vnet; one was locked during its installation.
- **Open.** No iPhone installation (left to the operator from the page). No
  feature acceptance, unattended update or TestFlight.
- **Record.** Archived [0166](adr/archive/0166-release-apple-1-1-28.md).

## 1.1.27 (2026-11-07)

- **Ships.** Waiting for slow Codex windows during desktop session creation,
  and the session history improvements ([ADR 0007]).
- **Built.** `7b489084`, Apple build 117. The operator's Mac installed it
  first (archived [0154](adr/archive/0154-wait-for-slow-codex-windows.md)).
- **Published.** The existing notarized portable, its signed feed and a
  registered-device iOS archive from the same commit, packages before
  aliases, feed and pages.
- **Verified.** Portable and full package have matching CDHashes. All 14
  files and 20 URLs matched staging with the required cache directives; the
  feed signature verified.
- **Open.** Physical iPhone installation and two-way Mac session-load
  acceptance.
- **Record.** Archived [0157](adr/archive/0157-publish-apple-1-1-27.md).

## 1.1.26 (2026-11-06) — targeted installation, not published

- **Ships.** Desktop app sessions created from another device ([ADR 0007])
  and content-aware session reconciliation ([ADR 0009]). The two 1.1.25
  candidates built earlier were never installed or published and are
  superseded.
- **Built.** `fe94b0c7`, Apple build 116, notarized.
- **Verified.** Stamp, Presence, notarization, staple and Gatekeeper passed.
  The operator's Mac installed it through a one-shot job, kept its identity,
  and its daemon advertises `agent.native_create.v1`.
- **Acceptance.** Neither local creation was submitted. Codex was rejected
  because a new ChatGPT window took about 60 s to render; Claude was refused
  because its new-session form held an unsent draft, which was kept. 1.1.27
  fixes both.
- **Open.** Creation from another Mac and on a locked Mac; the remote Macs
  were unreachable.
- **Record.** Archived [0152](adr/archive/0152-install-1-1-26-for-desktop-session-acceptance.md).

## 1.1.24 (2026-11-06)

- **Ships.** One service stream per request over the pooled QUIC peer
  connection, bounded subscription queues, a 50-message entry history and
  same-watch snapshot reconciliation ([ADR 0002], [ADR 0009]).
- **Built.** `c4f379b7`, Apple build 114.
- **Published.** Notarized portable, signed feed and registered-device iOS
  OTA 114. No external TestFlight submission.
- **Verified.**
  - Source: 35 RPC and protocol tests, 158 app-core unit tests, 8 chat-watch
    integration tests and the real QUIC regression passed.
  - Publication: 14 files matched; the feed verified. After that, exactly the
    four approved superseded 1.1.23 files were deleted.
  - Installation: three Macs report 1.1.24 with their identities,
    Accessibility, relay and Vnet.
  - Acceptance: on one cross-Mac link the median first watch event fell from
    1183.5 ms to 572 ms while a 500-message history load ran.
- **Open.** iPhone installation of build 114. Relay outages seen earlier
  remain unresolved.
- **Record.** Archived [0146](adr/archive/0146-request-streams-over-the-quic-peer-pool.md)
  (filed under network).

## 1.1.23 (2026-11-06)

- **Ships.** Session history and live pushes independent of catalog work
  ([ADR 0009]) and reused macOS transcript row measurements ([ADR 0010]).
- **Built.** `f0f7f083` on main, Apple build 113, with Xcode 27.2.
- **Published.** Notarized portable, full package, signed feed and
  registered-device iOS OTA 113.
- **Verified.** Stamp, ancestry, fingerprints, Presence, notarization, staple
  and Gatekeeper passed. 14 files, the install link and the feed signature
  were read back. Three Macs installed under update leases and kept their
  identities, Accessibility, relay and Vnet.
- **Retention.** An automatic approval review first refused the cleanup
  because explicit approval was missing. The operator then approved 45
  superseded files; the publisher recomputed the list, required an exact
  match, removed them and rechecked the current files. Old packages return
  410; old manifests resolve to build 113.
- **Open.** iPhone installation failed to start (no trusted device
  connection) and was deferred by the operator. No TestFlight, GitHub
  release, unattended update or latency acceptance.
- **Record.** Archived [0143](adr/archive/0143-paired-release-1-1-23.md).

## 1.1.22 (2026-11-05)

- **Ships.** The 58 pull requests merged since 1.1.11, ending with Claude
  Next and Back by keyboard focus ([ADR 0006]), the session-watch forwarding
  budget ([ADR 0009]), relay carrier settling ([ADR 0002]) and the app's log
  file ([ADR 0022]). The bundle now also carries the panel helper
  ([ADR 0018]) and `l4forwarder` ([ADR 0024]).
- **Built.** `b272743a` (PR 143), Apple build 112. The first build, from
  `d39ccabb`, was refused by `verify-release.sh`: a reworded question-submit
  message no longer matched its fingerprint line. The line now holds the
  fixed tail `changed; no key sent`, and the release was rebuilt.
- **Published.** Notarized portable, full package, signed feed and
  registered-device iOS OTA 112.
- **Verified.** Stamp, ancestry, fingerprints, Presence, notarization, staple
  and Gatekeeper passed. 14 files matched; the feed verified. The three
  Macs, which ran plain Xcode bundles without Velopack metadata, were each
  installed with the guarded installer run detached on the Mac. They now
  report 1.1.22 and can take later releases from the feed. Identities,
  Accessibility, relay and Vnet held; peers were on relay at the check and
  53 of 56 pings arrived. The app log file and the carrier switch lines with
  both RTTs appear on the installed build.
- **Open.** An unattended feed update, iPhone installation, the server prune,
  GitHub and TestFlight. Live checks of the question card and the watch
  banner.
- **Record.** Archived [0138](adr/archive/0138-paired-release-1-1-22.md).

## 1.1.11 (2026-11-02)

- **Ships.** Conversation views pruned only in apps that expose them apart,
  which fixes refused Codex sends from 1.1.10 ([ADR 0009]).
- **Built.** `d2246e48` (PR 95), Apple build 101.
- **Published.** Notarized portable, full package, signed feed and
  registered-device iOS OTA 101; package before feed and signature.
- **Verified.** Stamp, ancestry, Presence, notarization, staple and
  Gatekeeper passed. 14 files matched; the feed verified against the
  compiled key. The Macs were offline at publication; two were later
  installed with the guarded installer and kept their identities.
- **Open.** The third Mac's update through the feed is unconfirmed. Live
  send acceptance of the fix, iPhone installation and the prune. The ledger
  line for 1.1.11 was added later, with 1.1.22.
- **Record.** Archived [0092](adr/archive/0092-paired-release-1-1-11.md).

## 1.1.10 (2026-11-02)

- **Ships.** Unattended desktop updates through the signed feed, with a new
  feed signing key ([ADR 0021]). Older builds trust only the retired key, so
  this was the last release installed by hand.
- **Built.** `18d542f4` (PR 91), tag `v1.1.10`, Apple build 100.
- **Published.** Notarized portable, full package, the first feed signed with
  the new key, registered-device iOS OTA 100, and GitHub release `v1.1.10`
  marked latest. The package went up before the feed and its signature.
- **Verified.** Stamp, ancestry, Presence, notarization, staple and
  Gatekeeper passed; the packaged app has the portable's code directory hash.
  14 files matched; the public feed signature verified with `openssl` against
  the committed public key. Three Macs installed by hand and kept their
  identities; the installer now waits between scheduler polls.
- **Open.** The first scheduled feed check's result, an unattended update to a
  later release, a provider send, iPhone, TestFlight and the prune.
- **Record.** Archived [0089](adr/archive/0089-paired-release-1-1-10.md).

## 1.1.9 (2026-11-02)

- **Ships.** Keep Awake and Keep Screen On in the Mac app menu ([ADR 0018])
  and opt-in compaction of idle Claude Code conversations ([ADR 0007]).
- **Built.** `c8e6e117` (PR 86), Apple build 99.
- **Published.** Notarized portable and registered-device iOS OTA 99. No
  signed feed: no feed key was on the publisher Mac.
- **Verified.** Stamp, ancestry, Presence, notarization, staple and
  Gatekeeper passed. 11 files matched. Three Macs installed one at a time
  over routes independent of Vnet; one Mac ran the installer detached on
  itself because its SSH server listens only on loopback. A managed scheduler
  recovered late but recovered. `caffeinate` runs on each Mac.
- **Open.** A provider send, the menu switches on the installed release,
  iPhone, GitHub, TestFlight and the prune.
- **Record.** Archived [0085](adr/archive/0085-paired-release-1-1-9.md).

## 1.1.8 (2026-11-02)

- **Ships.** The session-list scan prunes conversation views ([ADR 0009]).
  Macs on older lines also gain the Claude registry navigation fix
  ([ADR 0009]) and Multica daemon detection ([ADR 0014]).
- **Built.** `8c79329d` (PR 81), Apple build 98.
- **Published.** Notarized portable and registered-device iOS OTA 98. No
  signed feed.
- **Verified.** Stamp, ancestry, Presence, notarization, staple and
  Gatekeeper passed. 11 files matched. Three Macs installed the same
  portable, kept their identities, and passed six RPC directions and 24 of 24
  pings. A log review before the release found no data loss, duplicate
  delivery or permanent send block on current versions.
- **Open.** Send acceptance to a session that is not the open one, iPhone,
  GitHub, TestFlight and the prune.
- **Record.** Archived [0081](adr/archive/0081-paired-release-1-1-8.md).

## 1.1.7 (2026-11-02) — targeted installation, not published

- **Ships.** Guest Multica daemon detection without a pid file, and the
  version and migration projection ([ADR 0014]).
- **Built.** From `071e54de` plus the version bump; Developer ID signed and
  checked locally, not notarized.
- **Verified.** One acceptance Mac installed it and kept its identity and
  Accessibility. Read-only `MulticaStatus` reported running, and the
  workbench listed workspaces, issues, agents and runtimes. The container's
  guest DNS resolver was changed by the operator; Muster does not manage it.
- **Open.** Publication, notarization, reboot and upgrade recovery, a real
  task and a real provider turn. The build has no `sq.version`, so its daemon
  reported 0.1.0; 1.1.8 replaced it.
- **Record.** Archived [0079](adr/archive/0079-install-multica-daemon-detection-fix.md).

## 1.1.6 (2026-10-31)

- **Ships.** DeepSeek Harness sessions viewed and driven through Muster's
  plugin ([ADR 0012]), and phone sends to Claude Code sessions that no longer
  fail when Claude's registry holds a conversation without a CLI session
  ([ADR 0009]).
- **Built.** `0da52647` (PR 74), Apple build 96. The release Rust build now
  includes the browser host, whose absence stopped the first app build.
- **Published.** Notarized portable, registered-device iOS OTA 96 and the
  unified page. No signed feed, GitHub release or TestFlight.
- **Verified.** Ancestry, fingerprints, Presence, notarization, staple and
  Gatekeeper passed. 11 files matched with `no-store`. One Mac installed it
  and lists both DeepSeek Harness sessions under the plugin controller.
- **Open.** A phone send to a Claude session, the other Macs, iPhone and the
  prune.
- **Record.** Archived [0076](adr/archive/0076-paired-release-1-1-6.md).

## 1.1.5 (2026-10-30)

- **Ships.** Retry and Ignore for unconfirmed-send notices ([ADR 0005]) and
  Enter sends, Shift+Enter inserts a newline in the Mac composer
  ([ADR 0010]).
- **Built.** `3ae46a2f` (PR 68), tag `v1.1.5`, Apple build 95.
- **Published.** GitHub release and the site, registered-device iOS OTA 95,
  and TestFlight build 95 selected for public review. No signed feed.
- **Verified.** 388 Rust tests and strict Clippy (PR 66); three native editor
  tests and an App event-path test (PR 67). Ancestry, fingerprints, Presence,
  notarization, staple and Gatekeeper passed. Public downloads and GitHub
  digests matched. Three Macs installed, kept their identities, passed six
  RPC directions and 24 of 24 pings; a scheduler missed the installer's
  first window and then recovered. Build 95 was internal `IN_BETA_TESTING`
  and waiting for external review.
- **Open.** Installed Retry, Ignore and keyboard interaction, native Codex
  creation and iPhone acceptance.
- **Record.** Archived [0070](adr/archive/0070-paired-release-1-1-5.md).

## 1.1.4 (2026-10-30)

- **Ships.** Native runtime recovery across upgrades ([ADR 0014]) with the
  receipt, composer and queued-message fixes ([ADR 0005]). Installed native
  creation keeps request field 72; manual send confirmation takes field 73.
- **Built.** `6a7ea5fd` (PR 64), tag `v1.1.4`, Apple build 94.
- **Published.** GitHub release and the site, registered-device iOS OTA 94,
  and TestFlight build 94 selected for public review. No signed feed.
- **Verified.** 520 library tests passed with seven ignored; strict Clippy,
  the layer map and release ancestry tests passed. Signing, notarization,
  staple and Gatekeeper passed. Public downloads matched. Three Macs
  installed, kept their identities, passed six RPC directions and 24 of 24
  pings. Build 94 was VALID and waiting for external review.
- **Open.** Native Codex creation, repeated-directory routing, a provider
  send, iPhone installation and in-app update acceptance.
- **Record.** Archived [0067](adr/archive/0067-paired-release-1-1-4.md).

## 1.1.2 (2026-10-28)

- **Ships.** The first public release: the repository became public and main
  accepts changes only through pull requests ([ADR 0001]).
- **Built.** `02718a54` (PR #56), tag `v1.1.2`, Apple build 92.
- **Published.** Public GitHub release with the notarized portable and
  checksum; the site's download page with registered-device iOS OTA 92;
  TestFlight build 92 in the public beta group. No signed feed.
- **Verified.** Public-content scan and seven release ancestry tests passed;
  hosted Actions were disabled. Signing, Presence, stamp, ancestry,
  fingerprints, notarization, staple and Gatekeeper passed. App Store Connect
  reports build 92 VALID internally and waiting for external review. The site
  accepted 11 files; public reads match the staged hashes.
- **Open.** No installation, signed feed or end-to-end acceptance. Old site
  files stayed: an automatic approval review refused the deletion without
  specific authorization.
- **Record.** Archived [0059](adr/archive/0059-first-public-apple-release.md)
  (filed under repo-process).

## 1.1.0 (2026-10-27) — targeted installation, not published

- **Ships.** Every input cleared before a submission ([ADR 0005]) and
  bounded session and control scans ([ADR 0009]).
- **Built.** `7c02cea1`, Apple build 90, notarized. Build 90 is above every
  build on the fleet, including another branch's 1.0.98 (89).
- **Verified.** Stamp, ancestry, fingerprints and Presence passed. Three Macs
  installed it under the update lease and kept their identities; one
  replaced a branch build with the owner's consent. A Codex send applied
  with an exact echo and a provider receipt. A session scan with nine views
  completed in 848 nodes. Two Locked Use sends from the phone unlocked and
  relocked but were refused because more than one view showed the session;
  1.1.1 fixed that.
- **Open.** A send into a composer that holds a draft, an answer while a
  field holds text, and a cover reporting gap. No feed or OTA publication.
- **Record.** Archived [0057](adr/archive/0057-targeted-deployment-1-1-0.md).

## 1.0.94 (2026-10-26)

- **Ships.** The web window onto one origin ([ADR 0024]), one reading-anchor
  policy for both Apple transcripts ([ADR 0010]) and send acknowledgement
  against the conversation ([ADR 0005]). Installed field numbers do not move:
  `agent_send_status` keeps request field 68 and `forward_open` takes 69.
  1.0.93 is not reused because its number was recorded against other bytes.
- **Built.** `fdb9c024`, Apple build 85.
- **Published.** iOS OTA 85 first. The macOS half followed the same day once
  a user-local .NET runtime let `vpk` run: notarized portable, full package
  and a signed feed again, after the feed had been missing since 1.0.91.
  `package-macos.sh` was fixed to pass an `.entitlements` path to `vpk`.
- **Verified.**
  - Source: `cargo test --workspace` passed 564 tests with 7 ignored; layer,
    public-content and extension adapter checks passed; the Swift protobuf
    was regenerated, not hand-merged.
  - Signing: notarization accepted twice (bundle, then Velopack re-sign);
    staple, Gatekeeper and Presence passed.
  - Publication: all files matched; the feed signature verified, and a
    tampered feed was rejected. 36 superseded iOS files were pruned on the
    owner's authorization.
  - Installation: all three Macs run the published daemon, replacing two
    different 1.0.92 builds, with identities, relay and Vnet intact and six
    ping directions passing.
  - Acceptance: one Codex send on one Mac returned the exact requested reply,
    once.
- **Open.** The web window has no acceptance of its own. No Claude send,
  question card or cross-device send; no physical iPhone or TestFlight.
- **Record.** Archived [0050](adr/archive/0050-paired-release-1-0-94.md),
  and the 1.0.94 section of
  [DESKTOP-RELEASES-2026-09-29-TO-10-26.md](validation/DESKTOP-RELEASES-2026-09-29-TO-10-26.md).

## Records it replaces

These are the 45 archived release records. The other archived records
that a section above cites hold release evidence too, but they belong to a
domain and are replaced by that domain's ADR.

| Archived | Title | Release | Outcome |
| --- | --- | --- | --- |
| [0050](adr/archive/0050-paired-release-1-0-94.md) | Land the outstanding branches and release them as 1.0.94 (85) | 1.0.94 | Published |
| [0057](adr/archive/0057-targeted-deployment-1-1-0.md) | Targeted deployment of 1.1.0 (90) and device acceptance | 1.1.0 | Targeted installation |
| [0067](adr/archive/0067-paired-release-1-1-4.md) | Integrate runtime recovery and publish Apple 1.1.4 | 1.1.4 | Published |
| [0070](adr/archive/0070-paired-release-1-1-5.md) | Publish paired Apple 1.1.5 | 1.1.5 | Published |
| [0076](adr/archive/0076-paired-release-1-1-6.md) | Publish Apple 1.1.6 to the OTA page and this Mac | 1.1.6 | Published |
| [0079](adr/archive/0079-install-multica-daemon-detection-fix.md) | Install the Multica daemon-detection fix as desktop 1.1.7 (97) | 1.1.7 | Targeted installation |
| [0081](adr/archive/0081-paired-release-1-1-8.md) | Publish Apple 1.1.8 (98) and install it on the three Macs | 1.1.8 | Published |
| [0085](adr/archive/0085-paired-release-1-1-9.md) | Publish Apple 1.1.9 (99) and install it on the three Macs | 1.1.9 | Published |
| [0089](adr/archive/0089-paired-release-1-1-10.md) | Publish Apple 1.1.10 (100) and install it on the three Macs | 1.1.10 | Published |
| [0092](adr/archive/0092-paired-release-1-1-11.md) | Publish Apple 1.1.11 (101) and install it on the three Macs | 1.1.11 | Published |
| [0138](adr/archive/0138-paired-release-1-1-22.md) | Publish Apple 1.1.22 (112) and install it on the three Macs | 1.1.22 | Published |
| [0143](adr/archive/0143-paired-release-1-1-23.md) | Publish Apple 1.1.23 (113) from main and install the fleet | 1.1.23 | Published |
| [0152](adr/archive/0152-install-1-1-26-for-desktop-session-acceptance.md) | Install Apple 1.1.26 (116) for desktop session acceptance | 1.1.26 | Targeted installation |
| [0157](adr/archive/0157-publish-apple-1-1-27.md) | Publish Apple 1.1.27 (117) on the OTA page | 1.1.27 | Published |
| [0166](adr/archive/0166-release-apple-1-1-28.md) | Release Apple 1.1.28 (118) to every Mac and iPhone | 1.1.28 | Published |
| [0169](adr/archive/0169-package-quieter-session-list.md) | Package the session list refresh change for desktop acceptance | 1.1.29 | Targeted installation |
| [0179](adr/archive/0179-publish-unified-apple-catalog.md) | Publish the unified Apple session catalog | 1.1.34 | Published |
| [0182](adr/archive/0182-publish-native-create-options.md) | Publish native create options as Apple 1.1.36 (126) | 1.1.36 | Published |
| [0188](adr/archive/0188-publish-macos-trusted-dispatch.md) | Publish trusted dispatch in Muster for macOS 1.1.37 | 1.1.37 | Published |
| [0195](adr/archive/0195-publish-browser-terminal.md) | Publish the Chrome terminal identity probe in Apple 1.1.38 | 1.1.38 | Published |
| [0198](adr/archive/0198-publish-apple-1-1-39.md) | Publish Apple 1.1.39 and select build 129 for external testing | 1.1.39 | Published |
| [0202](adr/archive/0202-publish-apple-1-1-40.md) | Publish Apple 1.1.40 (130) | 1.1.40 | Plan only |
| [0204](adr/archive/0204-release-apple-1-1-41.md) | Publish Apple 1.1.41 (131) with native session restoration | 1.1.41 | Plan only |
| [0206](adr/archive/0206-publish-apple-1-1-42.md) | Publish Apple 1.1.42 (132) with background session selection | 1.1.42 | Plan only |
| [0207](adr/archive/0207-apple-143-retest.md) | Identify the macOS retest with Apple build 133 | Apple build 133 | Plan only |
| [0209](adr/archive/0209-release-apple-1-1-44.md) | Release Apple 1.1.44 (134) with single-window session selection | 1.1.44 | Plan only |
| [0211](adr/archive/0211-release-apple-1-1-45.md) | Release Apple 1.1.45 (135) with the refreshed pricing catalog | 1.1.45 | Published |
| [0219](adr/archive/0219-release-apple-1-1-46.md) | Publish Apple 1.1.46 (136) | 1.1.46 | Plan only |
| [0231](adr/archive/0231-release-apple-1-1-47.md) | Publish Apple 1.1.47 (137) | 1.1.47 | Prepared, not published |
| [0335](adr/archive/0335-harmony-device-version-47.md) | Package HarmonyOS device build 47 | HarmonyOS build 47 | Built, not published |
| [0344](adr/archive/0344-version-1-2-0.md) | Release Muster 1.2.0 | 1.2.0 | Published |
| [0368](adr/archive/0368-apple-release-1-3-5.md) | Publish the paired Apple 1.3.5 release | 1.3.5 | Published |
| [0402](adr/archive/0402-product-version-1-5-0.md) | Set the native product version to 1.5.0 | 1.5.0 | Published |
| [0403](adr/archive/0403-product-version-1-6-0-on-main.md) | Release 1.6.0 from main with the 1.5.0 line merged in | 1.6.0 | Published |
| [0407](adr/archive/0407-product-version-1-6-1.md) | Release 1.6.1 from main | 1.6.1 | Published |
| [0453](adr/archive/0453-release-1-7-0-beta1.md) | Release 1.7.0-beta1 from main | 1.7.0-beta1 | Published (prerelease) |
| [0464](adr/archive/0464-release-1-7-1.md) | Publish Muster 1.7.1 from main | 1.7.1 | Published |
| [0466](adr/archive/0466-release-1-7-2.md) | Publish 1.7.2 with Windows and Android downloads | 1.7.2 | Published |
| [0487](adr/archive/0487-release-1-8-0.md) | Publish 1.8.0 for six platforms | 1.8.0 | Published |
| [0490](adr/archive/0490-release-1-8-1.md) | Release Muster 1.8.1 from the Dots integration | 1.8.1 | Published |
| [0499](adr/archive/0499-release-1-8-2.md) | Release Muster 1.8.2 | 1.8.2 | Published |
| [0512](adr/archive/0512-release-1-9-0.md) | Muster 1.9.0 | 1.9.0 | Published |
| [0518](adr/archive/0518-release-1-9-1.md) | Muster 1.9.1 | 1.9.1 | Published |
| [0523](adr/archive/0523-release-1-9-2.md) | Muster 1.9.2 | 1.9.2 | Published |
| [0541](adr/archive/0541-release-1-9-3.md) | Muster 1.9.3 | 1.9.3 | Published |

[ADR 0001]: adr/0001-repository-process.md
[ADR 0002]: adr/0002-network.md
[ADR 0003]: adr/0003-identity-and-access.md
[ADR 0004]: adr/0004-locked-use.md
[ADR 0005]: adr/0005-desktop-writers.md
[ADR 0006]: adr/0006-accessibility-control.md
[ADR 0007]: adr/0007-native-desktop-sessions.md
[ADR 0008]: adr/0008-native-cli-sessions.md
[ADR 0009]: adr/0009-session-catalog.md
[ADR 0010]: adr/0010-conversation-view.md
[ADR 0011]: adr/0011-orca.md
[ADR 0012]: adr/0012-deepseek-harness.md
[ADR 0013]: adr/0013-agent-providers.md
[ADR 0014]: adr/0014-multica.md
[ADR 0015]: adr/0015-terminals.md
[ADR 0016]: adr/0016-remote-desktop.md
[ADR 0018]: adr/0018-mac-app.md
[ADR 0019]: adr/0019-windows-app.md
[ADR 0020]: adr/0020-mobile-apps.md
[ADR 0021]: adr/0021-updates-and-distribution.md
[ADR 0022]: adr/0022-diagnostics.md
[ADR 0023]: adr/0023-file-protection.md
[ADR 0024]: adr/0024-add-ons.md
