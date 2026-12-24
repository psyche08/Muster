fn main() {
    // In unoptimized builds the async dispatcher can exhaust the default
    // Windows stack before clap gets to handle even --version.
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
        && std::env::var("PROFILE").as_deref() == Ok("debug")
    {
        println!("cargo:rustc-link-arg-bin=muster=/STACK:8388608");
    }
}
