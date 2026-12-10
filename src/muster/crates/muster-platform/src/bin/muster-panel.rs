//! The app bundle's helper for nonactivating AppKit panels on its main thread.
//!
//! The daemon uses this for mobile blackout, the idle-compaction banner,
//! the Locked Use console cover and, as long-lived processes, the display
//! monitors helper (ADR 0432) and the desk's pasteboard helper (ADR 0431).
//! The banner and the cover used to run as `musterd` subcommands, spawned
//! from `Contents/MacOS/musterd`, where each one registered with Launch
//! Services as a second running application named "Muster" under the app's own bundle
//! id and hid the app from the Accessibility API. This helper ships in
//! `Contents/Helpers` instead, so no `Info.plist` sits above it and the app's
//! identity stays the app's (ADR 0128, ADR 0127).

#[cfg(target_os = "macos")]
fn main() -> anyhow::Result<()> {
    use muster_platform::macos::{blackout, locked_use, monitors_helper, notice, pasteboard};
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some(locked_use::WATCHDOG_FLAG) => {
            locked_use::watchdog(&args[2..]).map_err(anyhow::Error::msg)
        }
        Some(blackout::FLAG) => blackout::run(),
        Some(monitors_helper::FLAG) => monitors_helper::run(),
        Some(notice::FLAG) => notice::run().map_err(anyhow::Error::msg),
        Some(pasteboard::FLAG) => pasteboard::run(&args[2..]),
        _ => anyhow::bail!(
            "musterd spawns this helper: muster-panel {} | {} | {} | {} | {} <dir> <nonce> <deadline> <locked|unlocked>",
            blackout::FLAG,
            monitors_helper::FLAG,
            notice::FLAG,
            pasteboard::FLAG,
            locked_use::WATCHDOG_FLAG
        ),
    }
}

#[cfg(not(target_os = "macos"))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("muster-panel draws AppKit panels; it has no non-macOS build")
}
