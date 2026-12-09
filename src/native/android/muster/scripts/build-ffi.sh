#!/bin/sh
# Builds libmuster_ffi.a for the only Android ABI the app ships, arm64-v8a
# (ADR 0420; needs the NDK and `cargo install cargo-ndk`).
#   ANDROID_NDK_HOME=... scripts/build-ffi.sh
set -eu
cd "$(dirname "$0")/../../../../muster"
rustup target add aarch64-linux-android >/dev/null 2>&1 || true
cargo ndk -t arm64-v8a build --release -p muster-ffi
# core/build.gradle.kts hands the same directory to CMake (ADR 0140).
out="${CARGO_TARGET_DIR:-target}"
ls -la "$out/aarch64-linux-android/release/libmuster_ffi.a"
