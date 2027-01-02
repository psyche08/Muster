fn main() {
    #[cfg(target_os = "macos")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/live/voice/apple.m");
        println!("cargo:rerun-if-changed=src/live/status/apple.m");
        println!("cargo:rerun-if-changed=src/live/protection/program.m");
        println!("cargo:rerun-if-changed=src/live/locked_use/verify.m");
        cc::Build::new()
            .file("src/live/voice/apple.m")
            .file("src/live/status/apple.m")
            .file("src/live/protection/program.m")
            .file("src/live/locked_use/verify.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("muster_gpui_speech");
        for framework in [
            "AppKit",
            "Foundation",
            "AVFoundation",
            "Speech",
            "Security",
            "LocalAuthentication",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        println!("cargo:rustc-link-lib=objc");
        apple_adapters();
    }
}

#[cfg(target_os = "macos")]
fn apple_adapters() {
    use std::{path::PathBuf, process::Command};
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        _ => panic!("Unsupported macOS architecture"),
    };
    let sources = [
        "../apple/MusterApp/Sources/MusterCore/Keys.swift",
        "src/live/presence/Presence.swift",
        "../apple/MusterApp/Sources/MusterCore/RemoteVideo.swift",
        "../apple/MusterApp/Sources/MusterCore/Input/RemoteKeys.swift",
        "../apple/MusterApp/Sources/MusterUI/MacRemoteSurface.swift",
        "src/live/remote/apple.swift",
        "src/live/device_translation/DeviceTranslation.swift",
    ];
    for path in sources {
        println!("cargo:rerun-if-changed={path}");
    }
    let xcrun = |args: &[&str]| {
        let output = Command::new("xcrun").args(args).output().unwrap();
        assert!(output.status.success());
        PathBuf::from(String::from_utf8(output.stdout).unwrap().trim())
    };
    let swift = xcrun(&["--find", "swiftc"]);
    let sdk = xcrun(&["--sdk", "macosx", "--show-sdk-path"]);
    let status = Command::new(&swift)
        .args([
            "-parse-as-library",
            "-O",
            "-whole-module-optimization",
            "-swift-version",
            "5",
            "-D",
            "MUSTER_GPUI",
            "-target",
            &format!("{arch}-apple-macosx14.0"),
            "-sdk",
        ])
        .arg(&sdk)
        .args([
            "-module-name",
            "MusterGPUIRemote",
            "-emit-library",
            "-static",
            "-o",
        ])
        .arg(out.join("libmuster_gpui_remote.a"))
        .args(sources)
        .status()
        .expect("building macOS Swift adapters");
    assert!(status.success(), "macOS Swift adapter build failed");
    for path in [
        out,
        sdk.join("usr/lib/swift"),
        swift.ancestors().nth(2).unwrap().join("lib/swift/macosx"),
    ] {
        println!("cargo:rustc-link-search=native={}", path.display());
    }
    println!("cargo:rustc-link-lib=static=muster_gpui_remote");
    println!("cargo:rustc-link-arg=-Wl,-weak_framework,Translation");
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}
