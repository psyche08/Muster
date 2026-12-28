//! Orca.app (bundle `com.stablyai.orca`), ADR 0011. Not the `orca` CLI
//! session namespace: that name is Muster's own CLI runtime (ADR 0008), and
//! nothing in this module emits or accepts an `orca:` session id.
//!
//! Desktop sessions use the verified runtime for catalog, history, state
//! and control (ADR 0011). The store readers support compatibility tests.
//! The native Codex and Claude Code CLIs have independent providers.

use std::path::PathBuf;

use crate::discovery::{Changes, store_changed};
use crate::model::Provider;
use crate::provider::{ScanState, WatchRoot};
use crate::viewer::Discovered;

pub mod ax_fallback;
pub mod create;
pub mod identity;
pub mod journal;
pub mod launch_env;
pub mod live;
pub mod options;
pub mod rpc;
pub mod source;
pub mod start;
pub mod store;

/// Orca.app, as the provider of its sessions.
pub const PROVIDER: Provider = Provider::of(&crate::profile::ORCA_IDE_APP);

/// Where Orca is. The default is nothing: no home, so neither its store
/// nor its runtime is read. With a home, Orca's sessions are controlled
/// whenever its runtime answers: there is no owner's switch (ADR 0011).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// Orca's data directory ([`store::home`]); `None` reads nothing.
    pub home: Option<PathBuf>,
}

/// Orca's code: its store, its history reader and its route.
pub struct Driver;

pub static DRIVER: Driver = Driver;

impl crate::provider::AppDriver for Driver {
    /// Offered after Claude and Codex, and by clients only on a Mac that
    /// says Orca keeps its data there (ADR 0011).
    fn creation_rank(&self) -> Option<u8> {
        Some(2)
    }

    fn home<'a>(&self, config: &'a crate::AgentConfig) -> Option<&'a PathBuf> {
        config.orca.home.as_ref()
    }

    /// Watch local binding metadata and its WAL, separately from the chat catalog.
    fn watch_roots(&self, config: &crate::AgentConfig) -> Vec<WatchRoot> {
        let Some(home) = &config.orca.home else {
            return Vec::new();
        };
        let mut roots = vec![WatchRoot::flat(home.join("agent-hooks"))];
        if config.offline_app_fixtures {
            roots.push(WatchRoot::flat(home.clone()));
        }
        roots
    }

    fn sessions_changed(&self, config: &crate::AgentConfig, changes: &Changes) -> bool {
        config.orca.home.as_ref().is_some_and(|home| {
            store_changed(changes, home, identity::DB)
                || (config.offline_app_fixtures && store_changed(changes, home, store::DB))
        })
    }

    fn scan(
        &self,
        config: &crate::AgentConfig,
        changes: &Changes,
        rows: &mut Vec<Discovered>,
        _state: &mut ScanState,
    ) {
        if !config.offline_app_fixtures {
            return;
        }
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
    /// store. Their actions go through the runtime interface.
    fn queued(
        &self,
        _config: &crate::AgentConfig,
        _reader: &mut crate::queue::Reader,
        session: &Discovered,
        _pass: &mut crate::queue::Poll,
    ) -> Result<Vec<crate::queue::QueuedMessage>, crate::Error> {
        let rows = source::queued(&session.path, &session.id)?;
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

    /// The live link, where Orca's data directory is known.
    fn link(
        &self,
        config: &crate::AgentConfig,
    ) -> Option<std::sync::Arc<dyn crate::app_link::AppLink>> {
        let home = config.orca.home.clone()?;
        Some(live::Bridge::configured(
            home,
            config.offline_app_fixtures,
            config
                .side_chat_db
                .as_ref()
                .and_then(|path| path.parent())
                .map(|root| root.join("orca-operations")),
        ))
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
    fn the_link_exists_where_orca_has_a_home() {
        let mut config = crate::AgentConfig::default();
        assert!(DRIVER.link(&config).is_none());
        config.orca.home = Some(PathBuf::from("/data/orca"));
        assert!(DRIVER.link(&config).is_some());
    }
}
