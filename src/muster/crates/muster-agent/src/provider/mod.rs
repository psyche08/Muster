//! What one desktop app needs code for (ADR 0013): the per-app half of a
//! provider, beside the data half its profile carries. The service asks a
//! provider's driver instead of comparing the provider to a known app, so
//! an app whose profile says everything needs no driver at all.

use std::any::{Any, TypeId};
use std::borrow::Cow;
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use crate::AgentConfig;
use crate::Error;
use crate::discovery::Changes;
use crate::jsonl::Hooks;
use crate::model::Provider;
use crate::organization::Organizer;
use crate::questions;
use crate::queue;
use crate::receipt::Receipt;
use crate::route::Route;
use crate::sections;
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

/// Reads the question cards of one session's transcript at the path it is
/// given, keeping what it learned between reads.
pub(crate) type QuestionReader = Box<dyn FnMut(&Path) -> Option<questions::Snapshot> + Send>;

/// The answer to a side question, on its way; without one, why.
pub(crate) type SideAnswer<'a> =
    Pin<Box<dyn Future<Output = Result<String, crate::side_chat::Unanswered>> + Send + 'a>>;

/// Asks an app's own CLI, at the path given, a question about a session
/// without adding to that session.
pub(crate) type SideChat = for<'a> fn(&'a Path, &'a Discovered, &'a str) -> SideAnswer<'a>;

/// One app's code. Every method has the answer of an app that needs none.
pub(crate) trait AppDriver: Send + Sync {
    /// Resolve an app-owned nested relationship for a window sidebar.
    fn nested_session(
        &self,
        _session: &str,
    ) -> Option<crate::ax_engine::sidebar::nested::NestedSession> {
        None
    }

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
    fn retain(&self, _state: &mut ScanState, _paths: &crate::discovery::LivePaths<'_>) {}

    /// Leave among `rows` the ones to list: a scan may keep several
    /// candidates for one session.
    fn listed(&self, _config: &crate::AgentConfig, _rows: &mut Vec<Discovered>) {}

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

    /// Finish the app's rows among `rows` with what its transcripts do not
    /// say: who is whose child, what the app archived, and whether the app
    /// lists the session at all (Muster archives the ones it does not).
    fn after_scan(&self, _config: &AgentConfig, _rows: &mut Vec<Discovered>) {}

    /// Settle the title of a transcript row. `cached` is the row the last
    /// scan had under this id, `known` that row when it is the same file,
    /// and `unchanged` that row when the file has not changed since.
    fn refresh_title(
        &self,
        _row: &mut Discovered,
        _cached: Option<&Discovered>,
        _known: Option<&Discovered>,
        _unchanged: Option<&Discovered>,
    ) {
    }

    /// Whether the app keeps session names in an index that every scan
    /// reads, so a scanned title is current and a viewer's is not.
    fn index_titles(&self) -> bool {
        false
    }

    /// Whether a session's title finds its row in the app's window. An app
    /// that maps its rows to session ids needs no title.
    fn navigates_by_title(&self) -> bool {
        true
    }

    /// The prompts waiting in the app's queue for `session`.
    fn queued(
        &self,
        _config: &AgentConfig,
        _reader: &mut queue::Reader,
        _session: &Discovered,
        _pass: &mut crate::queue::Poll,
    ) -> Result<Vec<queue::QueuedMessage>, Error> {
        Ok(Vec::new())
    }

    /// Whether the app shows a queued prompt's controls only in a
    /// conversation it has open, so they follow `desktop_input`.
    fn queue_follows_desktop_input(&self) -> bool {
        false
    }

    /// A reader of the question cards in `session`'s transcript, for an
    /// app whose cards need more than one pass over the file can tell.
    fn question_reader(&self, _path: &Path, _session: &str) -> Option<QuestionReader> {
        None
    }

    /// The file behind a link the app's transcript at `transcript` gave to
    /// something it delivered; `None` when the app delivers no files.
    fn delivered_file(&self, _transcript: &Path, _link: &str) -> Option<Result<PathBuf, Error>> {
        None
    }

    /// Whether a finished turn of a watched session gets a suggested
    /// next prompt (ADR 0010).
    fn predicts(&self) -> bool {
        false
    }

    /// Whether the controller attached to a session knows the state of the
    /// process behind it, when the operating system reported nothing.
    fn controller_knows_process(&self) -> bool {
        true
    }

    /// Whether the app can be typed into for `session`: an app may show
    /// only some of the sessions its transcripts hold.
    fn desktop_input(
        &self,
        _session: &str,
        _entrypoint: Option<&str>,
        _archived: bool,
    ) -> Result<(), Error> {
        Ok(())
    }

    /// How to ask the app's CLI a side question; `None` when it has no way.
    fn side_chat(&self) -> Option<SideChat> {
        None
    }

    /// The app's sidebar as its own files describe it: sections, their
    /// members, pins and names. `None` when the app has no such files here.
    fn sections(&self, _config: &AgentConfig) -> Option<sections::Read> {
        None
    }

    /// The name the app shows now for the session with this id.
    fn native_title(&self, _config: &AgentConfig, _id: &str) -> Option<String> {
        None
    }

    /// A reader of `session`'s history, for an app that keeps its sessions
    /// in a store of its own shape rather than a JSONL transcript.
    fn viewer(&self, _session: &Discovered) -> Option<Box<dyn crate::viewer::Viewer>> {
        None
    }

    /// The channel operations take to the app's sessions.
    fn route(&self) -> Route {
        Route::Accessibility
    }

    /// The app's own local interface, when its sessions are driven through
    /// one rather than its windows.
    fn link(&self, _config: &AgentConfig) -> Option<std::sync::Arc<dyn crate::app_link::AppLink>> {
        None
    }

    /// The app's place among those a client may ask a Mac to start a
    /// session in by its first message; `None` when it is not offered.
    fn creation_rank(&self) -> Option<u8> {
        None
    }

    /// What confirms a change to the app's sidebar; `None` when Muster
    /// cannot organize the app's sessions.
    fn organizer(&self) -> Option<&'static dyn Organizer> {
        None
    }
}

/// The driver of an app whose profile says everything.
struct Profiled;

impl AppDriver for Profiled {}

static PROFILED: Profiled = Profiled;

impl Provider {
    pub fn nested_session(
        self,
        session: &str,
    ) -> Option<crate::ax_engine::sidebar::nested::NestedSession> {
        self.profile().controls().in_window()?.disclosure?;
        self.driver().nested_session(session)
    }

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
