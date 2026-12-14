//! Orca.app (bundle `com.stablyai.orca`), ADR 0340. Not the `orca` CLI
//! session namespace: that name is Muster's own CLI runtime (ADR 0322), and
//! nothing in this module emits or accepts an `orca:` session id.
//!
//! Desktop sessions use the verified runtime for catalog, history, state
//! and control (ADR 0468). The store readers support compatibility tests.
//! The native Codex and Claude Code CLIs have independent providers.

use std::path::PathBuf;

use crate::discovery::{Changes, store_changed};
use crate::model::Provider;
use crate::provider::{ScanState, WatchRoot};
use crate::viewer::Discovered;

pub mod create;
pub mod identity;
pub mod journal;
pub mod launch_env;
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
    /// decision to let Muster use Orca's local credential (ADR 0340,
    /// section 14). The same switch now covers the app's reads.
    pub control: Switch,
}

/// Whether this machine's owner lets Muster use Orca's control route:
/// asked each time something is about to use it, so that the owner's
/// change holds from then on. The default answers no.
#[derive(Clone, Default)]
pub struct Switch(Option<std::sync::Arc<dyn Fn() -> bool + Send + Sync>>);

impl Switch {
    /// The switch whose state `ask` reads.
    pub fn by(ask: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self(Some(std::sync::Arc::new(ask)))
    }

    /// A switch that is on, for a caller that has no owner to ask: tests.
    pub fn on() -> Self {
        Self::by(|| true)
    }

    pub fn is_on(&self) -> bool {
        self.0.as_ref().is_some_and(|ask| ask())
    }
}

impl std::fmt::Debug for Switch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.is_on() { "on" } else { "off" })
    }
}

/// Two switches are equal while they answer the same.
impl PartialEq for Switch {
    fn eq(&self, other: &Self) -> bool {
        self.is_on() == other.is_on()
    }
}

impl Eq for Switch {}

/// Orca's code: its store, its history reader and its route.
pub struct Driver;

pub static DRIVER: Driver = Driver;

impl crate::provider::AppDriver for Driver {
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
    /// store. Their actions go through the runtime interface, so a row
    /// offers them only while that route's switch is on.
    fn queued(
        &self,
        config: &crate::AgentConfig,
        _reader: &mut crate::queue::Reader,
        session: &Discovered,
    ) -> Result<Vec<crate::queue::QueuedMessage>, crate::Error> {
        let rows = source::queued(&session.path, &session.id, config.orca.control.is_on())?;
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

    /// The live link, where Orca's data directory is known. It carries
    /// the owner's switch and reads nothing while that is off.
    fn link(
        &self,
        config: &crate::AgentConfig,
    ) -> Option<std::sync::Arc<dyn crate::app_link::AppLink>> {
        let home = config.orca.home.clone()?;
        Some(live::Bridge::configured(
            home,
            config.orca.control.clone(),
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
        assert!(!config.orca.control.is_on());
        config.orca.home = Some(PathBuf::from("/data/orca"));
        assert!(DRIVER.link(&config).is_some());
    }

    #[test]
    fn a_switch_answers_what_its_owner_says_now() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        assert!(!Switch::default().is_on());
        let allowed = Arc::new(AtomicBool::new(false));
        let switch = Switch::by({
            let allowed = allowed.clone();
            move || allowed.load(Ordering::SeqCst)
        });
        assert!(!switch.is_on());
        allowed.store(true, Ordering::SeqCst);
        assert!(switch.clone().is_on());
        assert_eq!(switch, Switch::on());
    }
}
