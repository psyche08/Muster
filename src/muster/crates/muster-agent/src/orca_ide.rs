//! Orca.app (bundle `com.stablyai.orca`), ADR 0340. Not the `orca` CLI
//! session namespace: that name is Muster's own CLI runtime (ADR 0322), and
//! nothing in this module emits or accepts an `orca:` session id.
//!
//! Orca keeps its chat sessions in a SQLite store and offers a local
//! runtime RPC. [`store`] and [`journal`] read the store, read-only, and
//! work while the app is closed. [`rpc`] is the control route: the request
//! grammar, the method allowlist, the version gate and a verified
//! connection. The RPC stays off until its switch is on; the readers do not
//! depend on it. [`create`] reads the answers a session creation needs.
//! [`source`] turns the store into the service's catalog rows and history.
//! [`live`] is the link the daemon reads while the app runs and the
//! controller of each chat; the driver builds it only while the switch is
//! on.

use std::path::PathBuf;

use crate::discovery::{Changes, store_changed};
use crate::model::Provider;
use crate::provider::{ScanState, WatchRoot};
use crate::viewer::Discovered;

pub mod create;
pub mod journal;
pub mod live;
pub mod options;
pub mod rpc;
pub mod source;
pub mod store;

/// Orca.app, as the provider of its sessions.
pub const PROVIDER: Provider = Provider::of(&crate::profile::ORCA_IDE_APP);

/// Where Orca is and what Muster may do with it. The default is nothing:
/// no home, so its store is not read, and the runtime interface off.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// Orca's data directory ([`store::home`]); `None` reads nothing.
    pub home: Option<PathBuf>,
    /// The switch of the control route. Turning it on is the owner's
    /// decision to let Muster use Orca's local credential (ADR 0340); the
    /// read-only source does not depend on it.
    pub rpc: bool,
}

/// Orca's code: its store, its history reader and its route.
pub struct Driver;

pub static DRIVER: Driver = Driver;

impl crate::provider::AppDriver for Driver {
    fn home<'a>(&self, config: &'a crate::AgentConfig) -> Option<&'a PathBuf> {
        config.orca.home.as_ref()
    }

    /// The store and its WAL sit directly in the data directory; nothing
    /// below it is read.
    fn watch_roots(&self, config: &crate::AgentConfig) -> Vec<WatchRoot> {
        config
            .orca
            .home
            .iter()
            .map(|home| WatchRoot::flat(home.clone()))
            .collect()
    }

    fn sessions_changed(&self, config: &crate::AgentConfig, changes: &Changes) -> bool {
        config
            .orca
            .home
            .as_ref()
            .is_some_and(|home| store_changed(changes, home, store::DB))
    }

    fn scan(
        &self,
        config: &crate::AgentConfig,
        changes: &Changes,
        rows: &mut Vec<Discovered>,
        _state: &mut ScanState,
    ) {
        let Some(home) = &config.orca.home else {
            return;
        };
        if !store_changed(changes, home, store::DB) {
            return;
        }
        let db = home.join(store::DB);
        match source::scan(&db) {
            Ok(found) => {
                rows.retain(|row| row.provider != PROVIDER);
                rows.extend(found);
            }
            // A store that is gone lists nothing; one that could not be
            // read this time keeps the rows of the last read.
            Err(_) if !db.exists() => rows.retain(|row| row.provider != PROVIDER),
            Err(error) => {
                log::warn!(target: "agent", "Orca's session store is not read: {error}");
            }
        }
    }

    fn viewer(&self, session: &Discovered) -> Option<Box<dyn crate::viewer::Viewer>> {
        Some(Box::new(source::OrcaViewer::open(session)))
    }

    /// The messages Orca holds in the session's queue, read from its
    /// store. Their actions go through the runtime interface, so a row
    /// offers them only while that route's switch is on.
    fn queued(
        &self,
        config: &crate::AgentConfig,
        _reader: &mut crate::queue::Reader,
        session: &Discovered,
    ) -> Result<Vec<crate::queue::QueuedMessage>, crate::Error> {
        let rows = source::queued(&session.path, &session.id, config.orca.rpc)?;
        Ok(rows.into_iter().map(|(_, row)| row).collect())
    }

    /// Nothing is typed into Orca's window, so no transcript is tailed for
    /// a prompt: a message sent through the runtime interface is confirmed
    /// by the interface.
    fn receipt(
        &self,
        _session: &Discovered,
        _text: &str,
    ) -> Option<std::io::Result<crate::receipt::Receipt>> {
        Some(Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "Orca sessions take no prompts typed into its window",
        )))
    }

    /// The live link, only where Orca's data directory is known and the
    /// owner turned the control route on.
    fn link(
        &self,
        config: &crate::AgentConfig,
    ) -> Option<std::sync::Arc<dyn crate::app_link::AppLink>> {
        let home = config.orca.home.clone()?;
        config
            .orca
            .rpc
            .then(|| live::Bridge::new(home) as std::sync::Arc<dyn crate::app_link::AppLink>)
    }

    fn route(&self) -> crate::route::Route {
        // Orca's own runtime interface serves its sessions; its windows
        // are never driven.
        crate::route::Route::Plugin
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::AppDriver;

    #[test]
    fn the_link_exists_only_with_a_home_and_the_switch_on() {
        let mut config = crate::AgentConfig::default();
        assert!(DRIVER.link(&config).is_none());
        config.orca.home = Some(PathBuf::from("/data/orca"));
        assert!(DRIVER.link(&config).is_none());
        config.orca.rpc = true;
        assert!(DRIVER.link(&config).is_some());
        config.orca.home = None;
        assert!(DRIVER.link(&config).is_none());
    }
}
