//! Which code the AX agent reads and acts through (ADR 0024 §4): the local
//! owner's switch. `auto` unless set (`muster debug ax-backend`). Shared
//! Rust decides what each setting means (`muster_agent::ax_agent`); this
//! keeps the switch across daemon runs and picks the platform's adapter.

use std::sync::Arc;

use muster_agent::ax_agent::{BackendSetting, Os};

use crate::{Daemon, Error};

/// Local setting; absent or unreadable means `auto`.
const KEY: &str = "ax_agent.backend";

fn stored(daemon: &Daemon) -> BackendSetting {
    match daemon.store().kv_get(KEY) {
        Ok(Some(value)) => {
            let setting = std::str::from_utf8(&value)
                .ok()
                .and_then(BackendSetting::parse);
            if setting.is_none() {
                log::warn!("AX backend: the stored setting is not one Muster knows; using auto");
            }
            setting.unwrap_or_default()
        }
        Ok(None) => BackendSetting::default(),
        Err(error) => {
            log::warn!("AX backend: the stored setting cannot be read ({error}); using auto");
            BackendSetting::default()
        }
    }
}

/// The adapter requests use now: the stored switch's, or the platform's only
/// one. Read per request, so a switch needs no restart.
pub(crate) fn os(daemon: &Daemon) -> Option<Arc<dyn Os>> {
    let platform = daemon.platform();
    platform
        .ax_backend(stored(daemon).backend())
        .or_else(|| platform.ax_agent())
}

/// `muster debug ax-backend [auto|native|cua|status]` (local only). It
/// takes effect at the next request, with no restart; elements read before a
/// switch are stale after it.
pub(crate) fn debug(daemon: &Daemon, arg: &str) -> Result<String, Error> {
    match arg.trim() {
        "" | "status" => {}
        other => {
            let setting = BackendSetting::parse(other).ok_or_else(|| {
                // i18n: command-line usage
                Error::Invalid("usage: ax-backend [auto|native|cua|status]".into())
            })?;
            daemon.store().kv_set(KEY, setting.name().as_bytes())?;
        }
    }
    Ok(stored(daemon).describe(os(daemon).as_deref()))
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use muster_agent::ax_agent::{Act, Acted, Backend, Capture, Handle, Node, RunningApp};

    use super::*;

    /// An adapter that only says which one it is.
    struct Named(Backend);

    impl Os for Named {
        fn backend(&self) -> Backend {
            self.0
        }
        fn backend_note(&self) -> Option<String> {
            (self.0 == Backend::Cua).then(|| "1 snapshot(s) fell back".into())
        }
        fn apps(&self) -> Vec<RunningApp> {
            Vec::new()
        }
        fn signed(&self, _pid: u32, _requirement: &str) -> bool {
            false
        }
        fn trusted(&self) -> bool {
            false
        }
        fn capture(&self, _pid: u32, _max: usize, _budget: Duration) -> Result<Capture, String> {
            Err("none".into())
        }
        fn read(&self, _element: &Handle) -> Result<Node, String> {
            Err("none".into())
        }
        fn focused(&self, _pid: u32, _element: &Handle) -> bool {
            false
        }
        fn act(&self, _pid: u32, _element: &Handle, _act: &Act) -> Acted {
            Acted::NotDone("none".into())
        }
        fn input_generation(&self, _pid: u32) -> u64 {
            0
        }
        fn watch_input(&self, _pid: u32, _period: Duration) {}
        fn input_idle(&self, _pid: u32) -> Duration {
            Duration::ZERO
        }
        fn frontmost(&self) -> Option<u32> {
            None
        }
    }

    struct Mac {
        has_cua: bool,
    }

    impl crate::Platform for Mac {
        fn ax_agent(&self) -> Option<Arc<dyn Os>> {
            Some(Arc::new(Named(Backend::Native)))
        }
        fn ax_backend(&self, backend: Backend) -> Option<Arc<dyn Os>> {
            (self.has_cua || backend == Backend::Native)
                .then(|| Arc::new(Named(backend)) as Arc<dyn Os>)
        }
    }

    async fn daemon(dir: &Path, platform: impl crate::Platform + 'static) -> Arc<Daemon> {
        let mut config = crate::DaemonConfig::new(dir);
        config.listen = false;
        config.agent = None;
        config.cloud = false;
        config.bind = "127.0.0.1:0".parse().unwrap();
        Daemon::start_with(config, Arc::new(platform), None)
            .await
            .unwrap()
    }

    fn used(daemon: &Daemon) -> Backend {
        os(daemon).unwrap().backend()
    }

    #[tokio::test]
    async fn the_switch_picks_the_adapter_at_once_and_outlives_the_daemon() {
        let dir = tempfile::tempdir().unwrap();
        {
            let first = daemon(dir.path(), Mac { has_cua: true }).await;
            assert_eq!(stored(&first), BackendSetting::Auto);
            assert_eq!(used(&first), BackendSetting::Auto.backend());
            let status = debug(&first, " cua ").unwrap();
            assert!(status.starts_with("cua: ") && status.ends_with("fell back"));
            assert_eq!(used(&first), Backend::Cua);
            assert!(debug(&first, "both").is_err());
            assert_eq!(used(&first), Backend::Cua, "a bad word changes nothing");
            assert!(debug(&first, "native").unwrap().starts_with("native: "));
            assert_eq!(used(&first), Backend::Native);
            first.shutdown().await;
        }
        let second = daemon(dir.path(), Mac { has_cua: true }).await;
        assert_eq!(used(&second), Backend::Native);
        for bad in [&b"swift"[..], &[0xff, 0xfe][..], &b""[..]] {
            second.store().kv_set(KEY, bad).unwrap();
            assert_eq!(stored(&second), BackendSetting::Auto, "{bad:?}");
        }
    }

    #[tokio::test]
    async fn a_platform_without_cua_keeps_its_own_adapter() {
        let dir = tempfile::tempdir().unwrap();
        let native = daemon(dir.path(), Mac { has_cua: false }).await;
        let status = debug(&native, "cua").unwrap();
        assert!(status.contains("uses the native backend"), "{status}");
        native.shutdown().await;
        let dir = tempfile::tempdir().unwrap();
        let none = daemon(dir.path(), crate::DefaultPlatform).await;
        assert!(os(&none).is_none());
        assert!(debug(&none, "status").unwrap().contains("no AX agent"));
    }
}
