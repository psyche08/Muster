# ADR 0420: Android 16 KB page-size compatibility and arm64-only packages

- Date: 2026-12-09
- Status: Superseded by [ADR 0020](../0020-mobile-apps.md) on 2026-12-18 (was: Accepted; build, alignment and Pixel launch verified, 16 KB-kernel boot and release build pending)
- Domain: mobile-apps
- Renumbered from 0419: that number went to "Android and HarmonyOS packages
  on GitHub releases" in the same integration round.
- Related: [ADR 0140](0140-resolve-cargo-output-through-cargo-target-dir.md),
  ARCHITECTURE §3.7, `src/native/android/muster/README.md`

## Context

A debug build of main `b9f876c4`, installed on a Pixel 10 Pro running
Android 16, opened the system dialog "Android App Compatibility": "This app
isn't 16 KB compatible. ELF alignment check failed." It listed two
libraries:

- `lib/arm64-v8a/libmuster_jni.so`: "LOAD segment not aligned";
- `lib/arm64-v8a/libandroidx.graphics.path.so`: "Unknown error".

Android shows the dialog for a debuggable app whose native libraries would
not load on a 16 KB-page kernel. Google Play requires 16 KB support for apps
that target Android 15 and later, and a phone booted with 16 KB pages
cannot load a library whose LOAD segments are only 4 KB aligned.

What the APK pulled from the phone contained:

- `libmuster_jni.so` (the JNI shell in `core/src/main/cpp`, linking the Rust
  `libmuster_ffi.a` that `scripts/build-ffi.sh` builds with `cargo ndk`) had
  LOAD `Align` `0x1000` for both ABIs. The project pinned NDK
  `27.2.12479018`, whose CMake toolchain still links 4 KB pages by default.
- `libandroidx.graphics.path.so` comes from `androidx.graphics:graphics-path`
  1.0.1, which every Compose BOM up to `2026.09.00` resolves (the project
  declares `2024.12.01`). Its LOAD segments are already `0x4000` in all four
  ABIs; the AAR is built with NDK r25c.
- Every stored `.so` was already at a 16 KB offset in the zip (`zipalign -c
  -P 16` passed; AGP 8.7.3 aligns uncompressed native libraries).

So only the JNI library was really unaligned. Whether the graphics-path entry
was a real failure could only be settled on the device.

The same APK also carried native code for ABIs no supported phone uses:
an x86_64 `libmuster_jni.so` (about 330 MB, only for x86_64 emulators) and
graphics-path for `armeabi-v7a`, `x86` and `x86_64`. The owner then asked to
publish arm64 only. The HarmonyOS shell already ships `arm64-v8a` only.

## Decision

1. `core/build.gradle.kts` pins `ndkVersion = "30.0.16248370"` (NDK r30), and
   the README's build steps point `ANDROID_NDK_HOME` at it. Since NDK r28 the
   CMake toolchain links arm64-v8a and x86_64 with 16 KB pages unless
   `ANDROID_SUPPORT_FLEXIBLE_PAGE_SIZES` is turned off (r30's
   `build/cmake/flags.cmake`).
2. `core/src/main/cpp/CMakeLists.txt` also passes
   `-Wl,-z,max-page-size=16384` to the `muster_jni` link, so the alignment
   does not depend on the NDK default.
3. The Rust side needs no flag. `libmuster_ffi.a` is a static archive; page
   alignment is decided when CMake links it into `libmuster_jni.so`. Built
   with `ANDROID_NDK_HOME` set to r30, its C objects come from r30's clang 21;
   the remaining objects are Rust's prebuilt standard library.
4. The Compose BOM stays at `2024.12.01`. Its graphics-path 1.0.1 is 16 KB
   aligned, and the phone accepts it once `libmuster_jni.so` is fixed (see
   Verification). `app/build.gradle.kts` records why it was not bumped.
5. The APK ships `arm64-v8a` only. `core/build.gradle.kts` builds the JNI
   library for `arm64-v8a` alone, `app/build.gradle.kts` sets the same
   `ndk.abiFilters` so the other ABIs that dependencies bring are not
   packaged, and `scripts/build-ffi.sh` builds only `aarch64-linux-android`.
   `CMakeLists.txt` keeps its ABI-to-triple table, so a developer can still
   widen the filters locally for another ABI.
6. Invariant: every `.so` in the APK is under `lib/arm64-v8a/`, has LOAD
   `Align` `0x4000` or larger, and sits at a 16 KB zip offset. The README
   describes the check.

## Alternatives

- **Bump the Compose BOM to the current stable `2026.12.00`** (or
  `2026.11.01`), the first to bring graphics-path 1.1.0. Tried: the build
  fails AAR-metadata checks because Compose 1.13, Material 3 1.5 and core
  1.19 require Android Gradle plugin 9.1 and compileSdk 37 (the project uses
  AGP 8.7.3 and compileSdk 35, and SDK platform 37 is not installed here).
  That migration (AGP 9, Gradle 9, Kotlin, compileSdk) is a separate change
  with its own risk and gives no alignment benefit, so it is left for later.
- **Pin `androidx.graphics:graphics-path:1.1.0` directly.** Its AAR needs only
  compileSdk 34 and AGP 8.1.1, so it would build. Not done: 1.0.1 is already
  aligned and accepted by the device, and forcing a transitive dependency past
  the version Compose 1.7.6 was tested with adds risk for nothing.
- **Only add the linker flag and keep NDK 27.2.** It would fix the library,
  but r30 is the current stable NDK, makes 16 KB the default for anything
  else built with it, and is what `cargo ndk` now builds the archive with.
- **Package native libraries compressed (`useLegacyPackaging`).** Avoids zip
  alignment but not ELF alignment, and makes the 300 MB+ libraries extract at
  install time. Not needed.
- **Keep x86_64 for emulators.** Emulators on Apple silicon run arm64 system
  images, so x86_64 only served Intel hosts and roughly doubled the native
  payload. Dropped at the owner's request.
- **ABI splits or an App Bundle.** They would keep every ABI without
  growing each download, but releases publish one APK per version, and no
  shipped phone needs another ABI.

## Consequences

- The debug APK installs and launches on the Pixel without the compatibility
  dialog, and the JNI library can load on 16 KB-page kernels.
- Developers need NDK `30.0.16248370` installed; Gradle reports a missing NDK
  by version. NDK 27.2 is no longer used by this project.
- graphics-path stays at 1.0.1 until the toolchain moves to AGP 9.1 and
  compileSdk 37; at that point the BOM can follow.
- The app no longer installs on x86_64 or 32-bit-only devices, or on x86_64
  emulators; use an arm64 device or an arm64 emulator image. The APK and
  `build-ffi.sh` drop the x86_64 core build, about half the native payload
  and build time.

## Verification

Run on 2026-12-09 on the M1 Max with JDK 17, AGP 8.7.3, CMake 3.22.1,
cargo-ndk 4.1.2 and NDK r30 `30.0.16248370`, builds serialised by
`/usr/bin/lockf -k /tmp/muster-local-build.lock`.

- **Source/build.** `scripts/build-ffi.sh` with `ANDROID_NDK_HOME` at r30
  rebuilt `libmuster_ffi.a` for both ABIs. `./gradlew --no-daemon -q
  :app:assembleDebug :app:testDebugUnitTest` passed (6 suites, 46 tests,
  no failures or skips).
- **ELF alignment.** `llvm-readelf -lW` (r30) on every `.so` in the debug
  APK: `arm64-v8a` and `x86_64` `libmuster_jni.so` and all four ABIs of
  `libandroidx.graphics.path.so` have every LOAD `Align` `0x4000`. Before the
  change, both `libmuster_jni.so` were `0x1000`.
- **Zip alignment.** `build-tools/35.0.0/zipalign -c -P 16 -v 4` on the debug
  APK: all six `.so` entries OK, "Verification successful".
- **BOM bump attempt.** With `compose-bom:2026.12.00` the same Gradle
  command failed in `checkDebugAarMetadata` (AGP 9.1 and compileSdk 37
  required); reverted.
- **Device (Pixel 10 Pro, Android 16, debuggable build, kernel running
  4 KB pages).** Control: reinstalling the APK pulled from the phone (the
  pre-change build) and launching it showed the dialog again, logcat
  `AppWarnings: Showing PageSizeMismatchDialog`, listing both libraries as
  above. Then `adb install -r` of the new debug APK and launching
  `dev.linsheng.muster`: no dialog, no `PageSizeMismatchDialog` log line,
  `MainActivity` resumed and showed the session list. The graphics-path
  library in both APKs is byte-identical (same MD5), so its "Unknown error"
  came only from the failing JNI library in the same check.
- **arm64-only build.** The bullets above were run with both ABIs still
  enabled. After decision 5, `scripts/build-ffi.sh` built only
  `aarch64-linux-android`, and `./gradlew --no-daemon -q clean
  :app:assembleDebug :app:testDebugUnitTest` passed (6 suites, 46 tests, no
  failures or skips). The debug APK (408 MB, down from 738 MB) holds only
  `lib/arm64-v8a/libmuster_jni.so` and
  `lib/arm64-v8a/libandroidx.graphics.path.so`. Both have every LOAD
  `Align` `0x4000`, and `zipalign -c -P 16 -v 4` passes. On the Pixel,
  `adb install -r` and launching showed no dialog and no
  `PageSizeMismatchDialog` line, and `MainActivity` resumed showing the
  session list. `dumpsys package` reports `primaryCpuAbi=arm64-v8a`.
- **Not verified.** Booting the phone with the 16 KB-page kernel (developer
  option) and running the app on it; a release build; Linux and Windows
  builds of the Android shell.
