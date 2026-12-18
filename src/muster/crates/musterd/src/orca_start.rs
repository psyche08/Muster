//! Starting Orca hidden when it is not running (ADR 0011): the local
//! owner's switch. On unless turned off (`muster debug orca-start off`).
//! Shared Rust decides when Orca is started
//! (`muster_agent::orca_ide::start`); this keeps the switch across daemon
//! runs and hands it to the Orca link.

use std::sync::Arc;

use crate::{Daemon, Error};

/// Local setting; absent means on.
const KEY: &str = "agent.orca_start";

fn enabled(daemon: &Daemon) -> bool {
    !matches!(daemon.store().kv_get(KEY), Ok(Some(value)) if value == b"off")
}

/// The Orca link of this daemon's agent service, if Orca has a home here.
fn bridge(daemon: &Daemon) -> Option<Arc<muster_agent::orca_ide::live::Bridge>> {
    daemon
        .agent()?
        .app_links()
        .into_iter()
        .find(|(provider, _)| *provider == muster_agent::orca_ide::PROVIDER)?
        .1
        .as_any()
        .downcast()
        .ok()
}

/// Hands the stored switch to the Orca link, at the daemon's start.
pub(crate) fn apply(daemon: &Daemon) {
    if let Some(bridge) = bridge(daemon) {
        bridge.starter().set_enabled(enabled(daemon));
    }
}

/// `muster debug orca-start [on|off|status]` (local only).
pub(crate) fn debug(daemon: &Daemon, arg: &str) -> Result<String, Error> {
    match arg.trim() {
        "" | "status" => {}
        "on" => daemon.store().kv_set(KEY, b"on")?,
        "off" => daemon.store().kv_set(KEY, b"off")?,
        _ => {
            // i18n: command-line usage
            return Err(Error::Invalid("usage: orca-start [on|off|status]".into()));
        }
    }
    apply(daemon);
    Ok(match bridge(daemon) {
        Some(bridge) => bridge.starter().describe().to_owned(),
        // i18n: command-line diagnostic
        None => "Orca has no data directory on this Mac: Muster does not read or start it".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_switch_is_kept_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = crate::DaemonConfig::new(dir.path());
        config.listen = false;
        config.agent = None;
        config.cloud = false;
        config.bind = "127.0.0.1:0".parse().unwrap();
        let daemon = Daemon::start_with(config, Arc::new(crate::DefaultPlatform), None)
            .await
            .unwrap();
        assert!(enabled(&daemon));
        assert!(
            debug(&daemon, "status")
                .unwrap()
                .contains("no data directory")
        );
        debug(&daemon, "off").unwrap();
        assert!(!enabled(&daemon));
        debug(&daemon, "on").unwrap();
        assert!(enabled(&daemon));
        assert!(debug(&daemon, "sometimes").is_err());
    }
}
