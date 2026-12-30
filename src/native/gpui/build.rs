fn main() {
    #[cfg(target_os = "macos")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/live/voice/apple.m");
        println!("cargo:rerun-if-changed=src/live/status/apple.m");
        cc::Build::new()
            .file("src/live/voice/apple.m")
            .file("src/live/status/apple.m")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("muster_gpui_speech");
        for framework in ["AppKit", "Foundation", "AVFoundation", "Speech"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        println!("cargo:rustc-link-lib=objc");
    }
}
