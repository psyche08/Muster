//! What removed features left behind, deleted at start.
//!
//! The failure screenshot analysis (removed from ADR 0022 on 2026-12-21)
//! kept its settings in the store under `vision.config` and the owner's
//! API key in musterd's own login-keychain item. Nothing reads either any
//! more, and a key should not outlive the feature it was given to.

use std::sync::Arc;

use crate::Daemon;

const VISION_CONFIG: &str = "vision.config";
#[cfg(target_os = "macos")]
const VISION_KEY_SERVICE: &str = "dev.linsheng.musterd.vision";
#[cfg(target_os = "macos")]
const VISION_KEY_ACCOUNT: &str = "api-key";

/// Deletes the stored settings now, and on macOS the keychain item on a
/// blocking thread when `keychain` is set (a daemon that serves the owner;
/// a test daemon leaves the keychain alone). A failure is logged and tried
/// again at the next start.
pub fn forget(daemon: &Arc<Daemon>, keychain: bool) {
    match daemon.store().kv_delete(VISION_CONFIG) {
        Ok(true) => log::info!("retired: deleted the failure screenshot analysis settings"),
        Ok(false) => {}
        Err(error) => log::warn!("retired: the screenshot analysis settings stay: {error}"),
    }
    #[cfg(target_os = "macos")]
    if keychain {
        tokio::task::spawn_blocking(forget_vision_key);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = keychain;
}

/// Reading an item's attributes never prompts, so a Mac that never saved a
/// key is never asked anything.
#[cfg(target_os = "macos")]
fn forget_vision_key() {
    let secret = muster_platform::macos::keychain::Secret::new(
        VISION_KEY_SERVICE,
        VISION_KEY_ACCOUNT,
        "Muster vision API key",
    );
    if !secret.exists() {
        return;
    }
    match secret.delete() {
        Ok(()) => log::info!("retired: deleted the failure screenshot analysis API key"),
        Err(error) => log::warn!("retired: the screenshot analysis API key stays: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_screenshot_analysis_settings_are_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = crate::DaemonConfig::new(dir.path());
        config.listen = false;
        config.agent = None;
        config.cloud = false;
        config.bind = "127.0.0.1:0".parse().unwrap();
        let daemon = Daemon::start_with(config, Arc::new(crate::DefaultPlatform), None)
            .await
            .unwrap();
        daemon
            .store()
            .kv_set(VISION_CONFIG, br#"{"enabled":true}"#)
            .unwrap();
        forget(&daemon, false);
        assert_eq!(daemon.store().kv_get(VISION_CONFIG).unwrap(), None);
        // A second start finds nothing and changes nothing.
        forget(&daemon, false);
    }
}
