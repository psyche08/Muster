//! The route of application-directed keys (ADR 0006): the local owner's
//! switch. `auto` unless set (`muster debug key-route`). Shared Rust decides
//! each key's route (`muster_agent::native_key`); this keeps the switch
//! across daemon runs and hands it to that policy.

use muster_agent::native_key::{self, Setting};

use crate::{Daemon, Error};

/// Local setting; absent or unreadable means `auto`.
const KEY: &str = "agent.key_route";

fn stored(daemon: &Daemon) -> Setting {
    match daemon.store().kv_get(KEY) {
        Ok(Some(value)) => {
            let setting = std::str::from_utf8(&value).ok().and_then(Setting::parse);
            if setting.is_none() {
                log::warn!("Key route: the stored setting is not one Muster knows; using auto");
            }
            setting.unwrap_or_default()
        }
        Ok(None) => Setting::default(),
        Err(error) => {
            log::warn!("Key route: the stored setting cannot be read ({error}); using auto");
            Setting::default()
        }
    }
}

/// Hands the stored switch to the key policy, at the daemon's start.
pub(crate) fn apply(daemon: &Daemon) {
    native_key::set_setting(stored(daemon));
}

/// `muster debug key-route [auto|accessibility|process|status]`
/// (local only).
pub(crate) fn debug(daemon: &Daemon, arg: &str) -> Result<String, Error> {
    match arg.trim() {
        "" | "status" => {}
        other => {
            let setting = Setting::parse(other).ok_or_else(|| {
                // i18n: command-line usage
                Error::Invalid("usage: key-route [auto|accessibility|process|status]".into())
            })?;
            daemon.store().kv_set(KEY, setting.name().as_bytes())?;
        }
    }
    let setting = stored(daemon);
    native_key::set_setting(setting);
    #[cfg(target_os = "macos")]
    let access = Some(muster_platform::macos::app_keys::post_access());
    #[cfg(not(target_os = "macos"))]
    let access = None;
    Ok(native_key::describe(setting, access))
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use super::*;

    async fn daemon(dir: &Path) -> Arc<Daemon> {
        let mut config = crate::DaemonConfig::new(dir);
        config.listen = false;
        config.agent = None;
        config.cloud = false;
        config.bind = "127.0.0.1:0".parse().unwrap();
        Daemon::start_with(config, Arc::new(crate::DefaultPlatform), None)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn the_switch_is_kept_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path()).await;
        assert_eq!(stored(&daemon), Setting::Auto);
        assert!(debug(&daemon, "status").unwrap().starts_with("auto: "));
        assert!(debug(&daemon, "").unwrap().starts_with("auto: "));
        assert!(
            debug(&daemon, "accessibility")
                .unwrap()
                .starts_with("accessibility: ")
        );
        assert_eq!(stored(&daemon), Setting::Accessibility);
        for wrong in ["sometimes", "key-window"] {
            assert!(debug(&daemon, wrong).is_err(), "{wrong}");
            assert_eq!(stored(&daemon), Setting::Accessibility);
        }
        // The policy is process-wide, and other tests' daemons apply their
        // own stored switch at start, so only the store is asserted here;
        // `native_key` tests the switch itself.
        assert!(
            debug(&daemon, " process ")
                .unwrap()
                .starts_with("process: ")
        );
        assert_eq!(stored(&daemon), Setting::Process);
    }

    #[tokio::test]
    async fn the_switch_outlives_the_daemon_and_bad_values_read_as_auto() {
        let dir = tempfile::tempdir().unwrap();
        {
            let first = daemon(dir.path()).await;
            debug(&first, "process").unwrap();
            first.shutdown().await;
        }
        let second = daemon(dir.path()).await;
        assert_eq!(stored(&second), Setting::Process);
        for bad in [&b"sometimes"[..], &[0xff, 0xfe][..], &b""[..]] {
            second.store().kv_set(KEY, bad).unwrap();
            assert_eq!(stored(&second), Setting::Auto, "{bad:?}");
        }
    }
}
