//! What one desktop app needs code for (ADR 0341): the per-app half of a
//! provider, beside the data half its profile carries. The service asks a
//! provider's driver instead of comparing the provider to a known app, so
//! an app whose profile says everything needs no driver at all.

use std::any::{Any, TypeId};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crate::AgentConfig;
use crate::discovery::Changes;
use crate::jsonl::Hooks;
use crate::model::Provider;
use crate::receipt::Receipt;
use crate::viewer::Discovered;

mod drivers;

/// A directory the service watches for an app.
pub(crate) struct WatchRoot {
    pub path: PathBuf,
    /// Whether everything below it is watched too.
    pub recursive: bool,
}

impl WatchRoot {
    /// The directory's own entries.
    pub fn flat(path: PathBuf) -> Self {
        Self {
            path,
            recursive: false,
        }
    }

    /// The directory and everything below it.
    pub fn tree(path: PathBuf) -> Self {
        Self {
            path,
            recursive: true,
        }
    }
}

/// What the drivers keep between scans: one value per type, made when a
/// driver first asks for it. The service holds it and never looks inside.
#[derive(Default)]
pub(crate) struct ScanState(HashMap<TypeId, Box<dyn Any + Send>>);

impl ScanState {
    pub fn of<T: Default + Send + 'static>(&mut self) -> &mut T {
        self.0
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(T::default()))
            .downcast_mut()
            .expect("a value is stored under its own type")
    }
}

/// One app's code. Every method has the answer of an app that needs none.
pub(crate) trait AppDriver: Send + Sync {
    /// What the record grammar of a JSONL source cannot say; `None` for a
    /// source that is not JSONL.
    fn hooks(&self) -> Option<&'static dyn Hooks> {
        None
    }

    /// Where the app keeps its sessions on this machine, as configured.
    fn home<'a>(&self, _config: &'a AgentConfig) -> Option<&'a PathBuf> {
        None
    }

    /// The directories whose changes may change the app's sessions.
    fn watch_roots(&self, _config: &AgentConfig) -> Vec<WatchRoot> {
        Vec::new()
    }

    /// Whether `changes` touch the files the app's sessions are read from.
    fn sessions_changed(&self, _config: &AgentConfig, _changes: &Changes) -> bool {
        false
    }

    /// Whether `changes` touch what the app says about its sessions beside
    /// their transcripts: names, order, the archive.
    fn metadata_changed(&self, _config: &AgentConfig, _changes: &Changes) -> bool {
        false
    }

    /// Bring the app's rows among `rows` up to date after `changes`.
    fn scan(
        &self,
        _config: &AgentConfig,
        _changes: &Changes,
        _rows: &mut Vec<Discovered>,
        _state: &mut ScanState,
    ) {
    }

    /// Forget what was kept about files that are no row's any more.
    fn retain(&self, _state: &mut ScanState, _paths: &HashSet<PathBuf>) {}

    /// Leave among `rows` the ones to list: a scan may keep several
    /// candidates for one session.
    fn listed(&self, _rows: &mut Vec<Discovered>) {}

    /// A path to treat as changed now, because the last scan asked to look
    /// again at this time.
    fn due(&self, _config: &AgentConfig, _state: &mut ScanState) -> Option<PathBuf> {
        None
    }

    /// Whether a slash command typed into the app's composer runs when
    /// sent, instead of reaching the model as text.
    fn typed_commands(&self) -> bool {
        false
    }

    /// The delivery receipt for a prompt sent to `session`, when the app
    /// keeps its sessions as something other than a transcript to tail.
    fn receipt(&self, _session: &Discovered, _text: &str) -> Option<std::io::Result<Receipt>> {
        None
    }

    /// A prompt as the app's composer shows it, when that differs from the
    /// text the transcript records.
    fn display_prompt<'a>(&self, text: &'a str) -> Cow<'a, str> {
        Cow::Borrowed(text)
    }
}

/// The driver of an app whose profile says everything.
struct Profiled;

impl AppDriver for Profiled {}

static PROFILED: Profiled = Profiled;

impl Provider {
    /// The app's code.
    pub(crate) fn driver(self) -> &'static dyn AppDriver {
        match drivers::DRIVERS.iter().find(|(named, _)| *named == self) {
            Some((_, driver)) => *driver,
            None => &PROFILED,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every registered driver belongs to a profiled app, once, and a JSONL
    /// source has hooks exactly when its profile has a record grammar.
    #[test]
    fn drivers_match_the_profiles() {
        for (i, (provider, _)) in drivers::DRIVERS.iter().enumerate() {
            assert!(Provider::all().any(|p| p == *provider));
            assert!(
                drivers::DRIVERS[..i].iter().all(|(p, _)| p != provider),
                "{provider:?} is registered twice"
            );
        }
        for provider in Provider::all() {
            assert_eq!(
                provider.driver().hooks().is_some(),
                provider.profile().records.is_some(),
                "{provider:?}"
            );
        }
    }
}
