//! Builds the macOS-only console OS shim, notice panel and keychain helpers
//! (Screen Recording permission, keychain), and (with `sep`) the Secure Enclave Swift
//! adapter. Other hosts and targets never link these adapters.
//! Module caches live under Cargo OUT_DIR, keeping builds sandbox-compatible.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=SDKROOT");
    // Linux devices sign only with the TPM (ADR 0003); a test build with
    // `linux-soft-key` keeps the software key. OpenHarmony is target_os
    // "linux" too, but its phones sign through HUKS in the app.
    println!("cargo::rustc-check-cfg=cfg(tpm_only)");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux")
        && env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("ohos")
        && env::var_os("CARGO_FEATURE_LINUX_SOFT_KEY").is_none()
    {
        println!("cargo::rustc-cfg=tpm_only");
    }
    // So do Windows devices, except in tests (`windows-soft-key`).
    println!("cargo::rustc-check-cfg=cfg(windows_tpm)");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && env::var_os("CARGO_FEATURE_WINDOWS_SOFT_KEY").is_none()
    {
        println!("cargo::rustc-cfg=windows_tpm");
    }
    let target_macos = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos");
    let host_macos = env::var("HOST").is_ok_and(|h| h.contains("apple-darwin"));
    if !(target_macos && host_macos) {
        // `cargo check` from Linux never links; the extern block still type-checks.
        return;
    }
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let sources = manifest.join("../../../native/apple/MusterMacShim/Sources");
    // The local headers those files import: a change to one must rebuild
    // the objects too (ADR 0017).
    for header in ["Input/DeskInput.h", "LockedUse/ConsoleSession.h"] {
        println!("cargo:rerun-if-changed={}", sources.join(header).display());
    }
    let mut objects = Vec::new();
    for (source, object) in [
        ("LockedUse/Console.m", "console.o"),
        ("LockedUse/Gamma.m", "gamma.o"),
        ("Display/Blackout.m", "blackout.o"),
        ("Display/Monitors.m", "monitors.o"),
        ("Display/Remote.m", "remote.o"),
        ("Notice/Notice.m", "notice.o"),
        ("Keychain/Keychain.m", "keychain.o"),
        ("Process/AppHost.m", "apphost.o"),
        ("Process/Discovery.m", "discovery.o"),
        ("Input/DeskInput.m", "desk_input.o"),
        ("Desk/Pasteboard.m", "pasteboard.o"),
    ] {
        let shim = sources.join(source);
        println!("cargo:rerun-if-changed={}", shim.display());
        assert!(
            Command::new("xcrun")
                .args([
                    "clang",
                    "-mmacosx-version-min=14.0",
                    "-fobjc-arc",
                    "-O2",
                    "-c"
                ])
                .arg(&shim)
                .arg("-o")
                .arg(out.join(object))
                .status()
                .unwrap()
                .success()
        );
        objects.push(out.join(object));
    }
    let _ = std::fs::remove_file(out.join("libmuster_console.a"));
    assert!(
        Command::new("ar")
            .arg("rcs")
            .arg(out.join("libmuster_console.a"))
            .args(&objects)
            .status()
            .unwrap()
            .success()
    );
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=muster_console");
    for framework in [
        "AppKit",
        "ApplicationServices",
        "Security",
        "IOKit",
        "ScreenCaptureKit",
        "ImageIO",
        "CoreGraphics",
        "QuartzCore",
        "Carbon",
    ] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    println!("cargo:rustc-link-lib=bsm");
    if env::var_os("CARGO_FEATURE_SEP").is_none() {
        return;
    }
    let source = manifest.join("../../../native/apple/MusterMacShim/Sources/SepSign/SepSign.swift");
    println!("cargo:rerun-if-changed={}", source.display());
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let status = Command::new("swiftc")
        .args([
            "-parse-as-library",
            "-module-name",
            "SepSign",
            "-emit-library",
            "-static",
            "-O",
        ])
        .arg("-module-cache-path")
        .arg(out.join("swift-module-cache"))
        .arg("-o")
        .arg(out.join("libsepsign.a"))
        .arg(&source)
        .status()
        .expect("run swiftc (Xcode or the command line tools)");
    assert!(status.success(), "swiftc failed building SepSign");

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=sepsign");
    // The Swift runtime: stubs come from the SDK, the libraries from the
    // dyld shared cache at run time (rpath /usr/lib/swift).
    let sdk = match env::var("SDKROOT") {
        Ok(path) if !path.is_empty() => path,
        _ => {
            let output = Command::new("xcrun")
                .args(["--show-sdk-path"])
                .output()
                .expect("run xcrun");
            String::from_utf8(output.stdout)
                .expect("utf-8")
                .trim()
                .to_string()
        }
    };
    // musterd's own build.rs adds `-rpath /usr/lib/swift`: link arguments
    // from a library's build script do not reach a dependent's binary. They
    // do reach this crate's own `muster-panel` bin, which needs the same
    // rpath when the feature is on.
    println!("cargo:rustc-link-arg-bins=-Wl,-rpath,/usr/lib/swift");
    println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
    for lib in [
        "swiftCore",
        "swiftFoundation",
        "swiftCoreFoundation",
        "swiftDispatch",
        "swiftObjectiveC",
        "swiftDarwin",
        "swiftXPC",
        "swiftIOKit",
        "swiftos",
        "swift_Concurrency",
        "swift_StringProcessing",
    ] {
        println!("cargo:rustc-link-lib=dylib={lib}");
    }
    for framework in ["Foundation", "Security", "CryptoKit"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
