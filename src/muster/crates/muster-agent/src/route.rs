//! What a session offers and how an operation reaches it (archived ADR 0341 §6).
//!
//! The daemon refuses what a session does not offer before any queue, lock
//! or ledger entry, and the shells show the same operation unavailable.
//! Both ask here, so the rule is written once: a session's domain and its
//! provider's profile decide, and nothing compares a provider to a known
//! app.

use crate::model::Provider;
use crate::profile;
use crate::session_ref::Domain;

/// One thing a client may ask of a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Capability {
    /// Send a prompt.
    Send,
    /// Answer a permission prompt.
    Respond,
    /// Interrupt a running turn.
    Interrupt,
    /// Answer a question card.
    Questions,
    /// Send now or delete a prompt the app queued.
    Queue,
    /// Browse the working tree, its files and git history.
    Files,
    /// Choose the model and effort.
    ModelOptions,
    /// Pin, move, archive and manage sections in the app's sidebar.
    Organize,
    /// Inspect or complete what the app's window shows.
    Inspect,
    /// End the idle process serving the session; the conversation is kept
    /// and the next prompt starts it again (ADR 0008).
    EndProcess,
}

impl Capability {
    pub const ALL: [Capability; 10] = [
        Capability::Send,
        Capability::Respond,
        Capability::Interrupt,
        Capability::Questions,
        Capability::Queue,
        Capability::Files,
        Capability::ModelOptions,
        Capability::Organize,
        Capability::Inspect,
        Capability::EndProcess,
    ];

    /// The words a refusal names the capability with ("Codex does not
    /// offer sending prompts").
    pub fn what(self) -> &'static str {
        match self {
            Capability::Send => "sending prompts",
            Capability::Respond => "answering prompts",
            Capability::Interrupt => "interrupting a turn",
            Capability::Questions => "question cards",
            Capability::Queue => "queued messages",
            Capability::Files => "browsing files",
            Capability::ModelOptions => "model or effort choices",
            Capability::Organize => "native organization",
            Capability::Inspect => "inspection",
            Capability::EndProcess => "ending its process",
        }
    }

    const fn bit(self) -> u16 {
        1 << self as u16
    }
}

/// Whether a session offers a capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Available,
    /// Not offered; the words name what is missing.
    Unsupported(&'static str),
}

/// The capabilities a session offers. Offering one admits the request; the
/// engine that carries it out still makes every check of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapabilitySet(u16);

impl CapabilitySet {
    pub const NONE: CapabilitySet = CapabilitySet(0);
    pub const ALL: CapabilitySet = CapabilitySet((1 << Capability::ALL.len()) - 1);

    /// The set with `capability` offered or withheld.
    pub const fn with(self, capability: Capability, offered: bool) -> CapabilitySet {
        if offered {
            CapabilitySet(self.0 | capability.bit())
        } else {
            CapabilitySet(self.0 & !capability.bit())
        }
    }

    /// What an app's profile declares, with the inspection every app whose
    /// window is read offers.
    pub const fn declared(declared: &profile::Capabilities) -> CapabilitySet {
        CapabilitySet::NONE
            .with(Capability::Send, declared.send)
            .with(Capability::Respond, declared.respond)
            .with(Capability::Interrupt, declared.interrupt)
            .with(Capability::Questions, declared.questions)
            .with(Capability::Queue, declared.queue)
            .with(Capability::Files, declared.files)
            .with(Capability::ModelOptions, declared.model_options)
            .with(Capability::Organize, declared.organization)
            .with(Capability::Inspect, true)
            .with(Capability::EndProcess, declared.end_process)
    }

    /// What both sets offer.
    pub const fn both(self, other: CapabilitySet) -> CapabilitySet {
        CapabilitySet(self.0 & other.0)
    }

    pub const fn offers(self, capability: Capability) -> bool {
        self.0 & capability.bit() != 0
    }

    pub fn availability(self, capability: Capability) -> Availability {
        if self.offers(capability) {
            Availability::Available
        } else {
            Availability::Unsupported(capability.what())
        }
    }
}

/// What a child process Muster owns takes: text, answers, an interrupt,
/// and End process, which stops the idle child until the next prompt
/// (ADR 0008). It has no window to inspect and no sidebar.
const CLI: CapabilitySet = CapabilitySet::NONE
    .with(Capability::Send, true)
    .with(Capability::Respond, true)
    .with(Capability::Questions, true)
    .with(Capability::Interrupt, true)
    .with(Capability::EndProcess, true);

/// The owning runtime resolves a native CLI session's directory for the
/// daemon's file and Git reads (ADR 0008). It also journals model choices.
const NATIVE_CLI: CapabilitySet = CLI
    .with(Capability::Files, true)
    .with(Capability::ModelOptions, true);

/// What never goes through an app's own control route, whatever the app:
/// the working tree, its files and its Git history are read by the daemon
/// from the session's directory.
pub const APART_FROM_CONTROL: CapabilitySet = CapabilitySet::NONE.with(Capability::Files, true);

/// What a session of `provider` in `domain` offers; `None` when this build
/// has no profile to consult, which refuses nothing here.
pub fn capabilities(provider: &str, domain: Domain) -> Option<CapabilitySet> {
    match domain {
        Domain::Cli if muster_core::apps::native_cli(provider).is_some() => Some(NATIVE_CLI),
        Domain::Cli => Some(CLI),
        // Everything but a prompt stays with the provider's web app.
        Domain::Cloud => profile::cloud(provider)
            .map(|cloud| CapabilitySet::NONE.with(Capability::Send, cloud.capabilities.send)),
        Domain::App | Domain::Chat | Domain::SideChat => {
            profile::app(provider).map(|app| CapabilitySet::declared(&app.capabilities))
        }
    }
}

/// What a desktop app's agent session (`Domain::App`) reached through
/// Accessibility offers on a host whose adapter for those sessions only
/// sends (ADR 0005): the prompt, and what never goes through the app.
pub const SEND_ONLY: CapabilitySet = APART_FROM_CONTROL.with(Capability::Send, true);

/// What a Codex desktop thread offers on a host whose adapter sends and
/// answers question cards, and does nothing else (ADR 0005): a Windows host
/// that advertises [`muster_proto::APP_QUESTIONS`].
pub const SEND_AND_QUESTIONS: CapabilitySet = SEND_ONLY.with(Capability::Questions, true);

/// Whether the Accessibility adapter of a host of `platform` that
/// advertises `services` controls a desktop app's agent sessions
/// (`Domain::App`) beyond a prompt. On a Windows host the adapter for a
/// Codex desktop thread sends and answers question cards and does nothing
/// else (ADR 0005 §8), so a Windows host does only when it advertises
/// [`muster_proto::APP_CONTROL`], which no Windows build does yet. This is
/// about those threads alone: a ChatGPT Chat-mode conversation on Windows
/// goes through Chat mode's own adapter, which also stops a turn, and
/// [`host_limit`] does not limit it. Every other host does, advertised or
/// not: a Mac's adapter did before the service existed, and an older host
/// predates it.
pub fn app_control<S: AsRef<str>>(platform: &str, services: &[S]) -> bool {
    platform != "windows"
        || services
            .iter()
            .any(|service| service.as_ref() == muster_proto::APP_CONTROL)
}

/// The most a session of `provider` in `domain` offers on a host of
/// `platform` that advertises `services`, apart from what its profile
/// declares: [`SEND_ONLY`] for a desktop app's agent session (`Domain::App`)
/// reached through Accessibility on a host without [`app_control`] (a
/// Codex thread also takes answers to its question cards where the host
/// advertises [`muster_proto::APP_QUESTIONS`]: [`SEND_AND_QUESTIONS`]), and
/// everything otherwise. A chat, side chat, CLI or cloud session, and an
/// app served by its own runtime, are not limited here.
pub fn host_limit<S: AsRef<str>>(
    provider: &str,
    domain: Domain,
    platform: &str,
    services: &[S],
) -> CapabilitySet {
    if domain != Domain::App
        || Route::of_app(provider) != Route::Accessibility
        || app_control(platform, services)
    {
        CapabilitySet::ALL
    } else if provider == "codex"
        && services
            .iter()
            .any(|service| service.as_ref() == muster_proto::APP_QUESTIONS)
    {
        SEND_AND_QUESTIONS
    } else {
        SEND_ONLY
    }
}

/// The channel an operation takes to its session. The set grows with the
/// channels apps offer; nothing may assume these are all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Route {
    /// The app's window, through Accessibility.
    Accessibility,
    /// A local interface the app serves: Muster's plugin inside it, or
    /// the app's own runtime.
    Plugin,
    /// The provider's API.
    Cloud,
    /// The child process Muster owns.
    Cli,
}

impl Route {
    /// The channel to the agent sessions of the desktop app `provider`.
    pub fn of_app(provider: &str) -> Route {
        Provider::parse(provider).map_or(Route::Accessibility, |provider| provider.driver().route())
    }

    /// No desktop app is involved: no desktop turn, console lock or Locked
    /// Use.
    pub fn independent(self) -> bool {
        matches!(self, Route::Cloud | Route::Cli)
    }

    /// Whether the daemon must hold the Accessibility permission.
    pub fn needs_accessibility(self) -> bool {
        self == Route::Accessibility
    }
}

/// Everything a request needs to know about its session before it is
/// carried out: resolved once, with no detail projection.
#[derive(Clone, Debug)]
pub struct SessionRoute {
    pub domain: Domain,
    /// The provider the session is authorized under (`agents:<provider>`).
    pub provider: String,
    /// The desktop app behind the session; `None` for a CLI session and
    /// for a provider this build has no profile of.
    pub app: Option<&'static profile::App>,
    /// `None` when there is no profile to consult.
    pub capabilities: Option<CapabilitySet>,
    route: Route,
}

impl SessionRoute {
    /// The route of a session of `provider` in `domain`.
    pub fn of(domain: Domain, provider: String) -> SessionRoute {
        let app = match domain {
            Domain::Cli => None,
            _ => profile::app(&provider),
        };
        let route = match domain {
            Domain::Cli => Route::Cli,
            Domain::Cloud => Route::Cloud,
            Domain::App | Domain::Chat | Domain::SideChat => Route::of_app(&provider),
        };
        SessionRoute {
            domain,
            capabilities: capabilities(&provider, domain),
            provider,
            app,
            route,
        }
    }

    /// The same session while an app's own interface drives it although
    /// its provider's app is driven otherwise: a Codex or Claude Code CLI
    /// that runs in an Orca terminal (ADR 0011).
    pub fn through_plugin(mut self) -> SessionRoute {
        self.route = Route::Plugin;
        self
    }

    /// The channel most operations on the session take.
    pub fn route(&self) -> Route {
        self.route
    }

    /// The channel `capability` takes. One app may send through one
    /// channel and choose a model through another; today every capability
    /// of a session takes the same one.
    pub fn route_for(&self, _capability: Capability) -> Route {
        self.route
    }

    /// Whether the session offers `capability`. A session with no profile
    /// to consult is refused nothing here: the engine's own checks decide.
    pub fn availability(&self, capability: Capability) -> Availability {
        self.capabilities
            .map_or(Availability::Available, |set| set.availability(capability))
    }

    /// The name a refusal gives the session's provider.
    pub fn label(&self) -> &str {
        match (self.domain, self.app) {
            (Domain::Cloud, Some(app)) => app.cloud.map_or(app.app.agent_label, |c| c.label),
            (_, Some(app)) => app.app.agent_label,
            (_, None) => &self.provider,
        }
    }
}

/// The apps a client offers for a new session on a Mac, in the order they
/// are offered. Clients filter plugin apps by device capabilities (ADR 0027).
pub fn creatable() -> Vec<&'static str> {
    let mut offered: Vec<_> = Provider::all()
        .filter_map(|p| Some((p.driver().creation_rank()?, p.as_str())))
        .collect();
    offered.sort();
    offered.into_iter().map(|(_, provider)| provider).collect()
}

/// Why an operation on a session of the desktop app `provider` stopped
/// before anything was typed: the app that carries it has no running
/// process on this Mac (ADR 0007). `None` when `provider` names no desktop
/// app. Only a Mac's daemon asks, so its words name a Mac.
///
/// `launch` is the session's launch origin ([`crate::launch`]). It shapes
/// the words only and routes nothing (ADR 0004). The person may be
/// watching that session live in a terminal, so its words say where
/// Muster can reach such a session instead of asking only for an app the
/// person never opened: an Orca terminal, through Orca (ADR 0011), and no
/// other.
pub fn app_not_running(provider: &str, launch: &str) -> Option<String> {
    let app = muster_core::apps::app(provider)?;
    let (agent, source) = (app.agent_label, app.source_label);
    Some(if launch == "cli" {
        format!(
            "This {agent} session was started from the command line, and Muster reaches it through the {source} app, which is not running on this Mac. Of the terminals a {agent} CLI runs in, Muster reaches only Orca's, while Orca runs it: otherwise continue in the terminal, or open the session in the {source} app and try again. Nothing was changed."
        )
    } else {
        format!(
            "The {source} app is not running on this Mac, and Muster reaches {agent} sessions only through it. Open the session in the {source} app, then try again. Nothing was changed."
        )
    })
}

/// Why a new desktop session of `provider` was not started: its app is not
/// running on this Mac, and Muster does not open the Codex (ChatGPT) app
/// for anyone (ADR 0005). `None` for an app Muster may still open to
/// create a session. Only a Mac creates desktop sessions, so its words name
/// a Mac.
pub fn creation_needs_running_app(provider: &str) -> Option<String> {
    if provider != crate::codex::PROVIDER.as_str() {
        return None;
    }
    let app = muster_core::apps::app(provider)?;
    Some(format!(
        "The {} app is not running on this Mac, and Muster does not open it. Open the app, then try again. Nothing was created.",
        app.source_label
    ))
}

/// Only Codex desktop has a non-AX prompt writer. A Claude peer message
/// would change the speaker and cannot stand in for composer input.
pub fn allows_desktop_ipc(provider: &str) -> bool {
    provider == "codex"
}

/// Running desktop apps use AX first (ADR 0005).
pub fn send_takes_accessibility_first(accessibility: Option<bool>, app_running: bool) -> bool {
    accessibility == Some(true) && app_running
}

/// How an Accessibility send that did not go through failed, as far as the
/// order of ADR 0005 needs to know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessibilityFailure {
    /// Accessibility could not reach or prepare the conversation before
    /// typing: the window, its navigation or a quiet moment were not there,
    /// or a person was using the app.
    Unreachable,
    /// Anything else: an earlier write is unconfirmed, the outcome is
    /// unknown, the request is invalid or not authorized.
    Other,
}

/// Whether a prompt Accessibility could not deliver goes on through the
/// app's own channels: only when nothing was submitted and Accessibility
/// could not reach the conversation. A refused target, an unconfirmed
/// earlier write or a possibly submitted prompt stays an error, so a prompt
/// is never written twice.
pub fn accessibility_send_falls_back(failure: AccessibilityFailure, not_started: bool) -> bool {
    not_started && failure == AccessibilityFailure::Unreachable
}

/// Who has a Codex thread open on this Mac: a process that holds the
/// thread's writer lock (`<CODEX_HOME>/thread-writer-locks/<id>.lock`) or
/// its rollout open, other than Muster's daemon (ADR 0005).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holders {
    /// These processes; none when the list is empty.
    Processes(Vec<u32>),
    /// The open files could not be read.
    Unknown,
}

/// What decides where a prompt to a desktop app's session goes once the
/// app's own writers (app-server IPC, a peer) are ruled out (ADR 0005).
#[derive(Clone, Debug)]
pub struct ClosedApp<'a> {
    pub provider: &'a str,
    /// A process of the provider's desktop app runs on this Mac.
    pub app_running: bool,
    /// The session goes through Orca: an Orca terminal's controller drives
    /// it, only Orca can reach it, or it lives in Orca's Codex home.
    pub orca: bool,
    /// A turn Muster continued in this thread is still running.
    pub resumed_turn: bool,
    pub holders: Holders,
}

/// Where such a prompt goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClosedAppRoute {
    /// As before: the app's window, or the refusal of ADR 0007.
    Unchanged,
    /// Muster continues the thread in its own `codex app-server` child.
    Resume,
    /// Muster's own child still runs a turn of this thread.
    Busy,
    /// Another process has the thread open: refused, with
    /// [`thread_held`]'s words.
    Held,
}

/// The owner's rule (ADR 0005): a Codex thread whose app is not running
/// and that no other process has open is continued in Muster's own
/// `codex app-server` child. A session Orca routes keeps Orca's route,
/// a running app keeps the app's, and a thread another process has open,
/// such as a Codex CLI in a terminal, is refused as before. Open files that
/// cannot be read leave everything as it was.
pub fn closed_app_route(facts: &ClosedApp) -> ClosedAppRoute {
    if facts.provider != crate::codex::PROVIDER.as_str() || facts.orca {
        return ClosedAppRoute::Unchanged;
    }
    // Muster's own child holds the thread until its turn ends; no other
    // route may write the thread meanwhile.
    if facts.resumed_turn {
        return ClosedAppRoute::Busy;
    }
    if facts.app_running {
        return ClosedAppRoute::Unchanged;
    }
    match &facts.holders {
        Holders::Processes(pids) if pids.is_empty() => ClosedAppRoute::Resume,
        Holders::Processes(_) => ClosedAppRoute::Held,
        Holders::Unknown => ClosedAppRoute::Unchanged,
    }
}

/// Why a prompt to a session of `provider` stopped: its desktop app is not
/// running and another process on this Mac has the thread open, so Muster
/// does not continue it on its own (ADR 0005). The words keep ADR 0007's
/// shape: they name the terminal Muster reaches for a session started from
/// the command line. `None` for a provider whose threads Muster does not
/// continue.
pub fn thread_held(provider: &str, launch: &str) -> Option<String> {
    if provider != crate::codex::PROVIDER.as_str() {
        return None;
    }
    let app = muster_core::apps::app(provider)?;
    let (agent, source) = (app.agent_label, app.source_label);
    Some(if launch == "cli" {
        format!(
            "This {agent} session was started from the command line, and another process on this Mac still has its thread open, such as the {agent} CLI in a terminal. The {source} app is not running, and Muster continues a thread itself only when no other process has it open. Of the terminals a {agent} CLI runs in, Muster reaches only Orca's, while Orca runs it: otherwise continue in the terminal, or quit the CLI there and try again. Nothing was changed."
        )
    } else {
        format!(
            "The {source} app is not running on this Mac, and another process still has this thread open, such as the {agent} CLI in a terminal. Muster continues a thread itself only when no other process has it open: continue where it is open, or quit that process and try again. Nothing was changed."
        )
    })
}

/// Why a prompt waits: Muster's own child still runs the turn it continued
/// in this thread while the desktop app is closed (ADR 0005).
pub const RESUMED_TURN_RUNNING: &str = "Muster is still running the turn it continued in this Codex thread while the Codex app is closed. Wait for it to finish, then try again. Nothing was sent.";

#[cfg(test)]
mod tests {
    use super::*;

    /// The 2026-12-10 report: a phone's prompt for a Codex thread that a
    /// Codex CLI in an Orca terminal pane held, on a Mac where the Codex
    /// app was not running, failed with "not visible in its native app".
    /// The refusal names the app that is missing and, for a session
    /// started from the command line, the one terminal Muster reaches
    /// (ADR 0007, ADR 0011).
    #[test]
    fn a_closed_app_is_named_and_a_terminal_session_is_told_which_terminal_muster_reaches() {
        let terminal = app_not_running("codex", "cli").unwrap();
        for words in [
            "started from the command line",
            "the Codex app, which is not running on this Mac",
            "Muster reaches only Orca's",
            "while Orca runs it: otherwise",
            "Nothing was changed.",
        ] {
            assert!(terminal.contains(words), "{words:?} in {terminal:?}");
        }
        for launch in ["desktop", "", "ide", "exec", "sdk"] {
            let closed = app_not_running("codex", launch).unwrap();
            assert!(
                closed.starts_with("The Codex app is not running on this Mac"),
                "{launch:?}: {closed:?}"
            );
            assert!(!closed.contains("terminal"), "{launch:?}: {closed:?}");
            assert!(closed.ends_with("Nothing was changed."), "{closed:?}");
        }
        let claude = app_not_running("claude", "desktop").unwrap();
        assert!(
            claude.starts_with("The Claude app is not running")
                && claude.contains("Claude Code sessions"),
            "{claude:?}"
        );
        // Not a desktop app: the caller keeps its own words.
        assert_eq!(app_not_running("codex-cli", "cli"), None);
        assert_eq!(app_not_running("nobody", "desktop"), None);
    }

    /// ADR 0005: a prompt to a running desktop app takes Accessibility first;
    /// the app's own channels follow only when Accessibility is missing, the
    /// app is closed, or Accessibility provably submitted nothing because it
    /// could not reach the conversation.
    #[test]
    fn a_prompt_takes_accessibility_first_and_falls_back_only_unsubmitted() {
        assert!(allows_desktop_ipc("codex"));
        assert!(!allows_desktop_ipc("claude"));
        assert!(!allows_desktop_ipc("claude-cli"));
        assert!(send_takes_accessibility_first(Some(true), true));
        assert!(!send_takes_accessibility_first(Some(true), false));
        assert!(!send_takes_accessibility_first(Some(false), true));
        assert!(!send_takes_accessibility_first(None, true));
        use AccessibilityFailure::*;
        assert!(accessibility_send_falls_back(Unreachable, true));
        assert!(!accessibility_send_falls_back(Unreachable, false));
        assert!(!accessibility_send_falls_back(Other, true));
        assert!(!accessibility_send_falls_back(Other, false));
    }

    /// ADR 0005: Muster never opens the Codex app to create a session;
    /// Claude's app may still be opened for one.
    #[test]
    fn only_a_running_codex_app_takes_a_new_session() {
        let refused = creation_needs_running_app("codex").unwrap();
        assert!(refused.contains("not running"), "{refused}");
        assert!(refused.contains("does not open it"), "{refused}");
        assert!(refused.ends_with("Nothing was created."), "{refused}");
        assert_eq!(creation_needs_running_app("claude"), None);
        assert_eq!(creation_needs_running_app("nobody"), None);
    }

    fn closed(app_running: bool, orca: bool, holders: Holders) -> ClosedApp<'static> {
        ClosedApp {
            provider: "codex",
            app_running,
            orca,
            resumed_turn: false,
            holders,
        }
    }

    /// ADR 0005: Muster continues a Codex thread in its own app-server
    /// child only while the Codex app is not running, Orca does not route
    /// the session and no other process has the thread open.
    #[test]
    fn a_closed_apps_thread_that_nothing_holds_is_continued_by_muster() {
        let nobody = || Holders::Processes(Vec::new());
        assert_eq!(
            closed_app_route(&closed(false, false, nobody())),
            ClosedAppRoute::Resume
        );
        // The app is running: its own writers, or its window, as before.
        assert_eq!(
            closed_app_route(&closed(true, false, nobody())),
            ClosedAppRoute::Unchanged
        );
        assert_eq!(
            closed_app_route(&closed(true, false, Holders::Processes(vec![42]))),
            ClosedAppRoute::Unchanged
        );
        // Another process, such as a Codex CLI in a terminal, has it open.
        assert_eq!(
            closed_app_route(&closed(false, false, Holders::Processes(vec![42]))),
            ClosedAppRoute::Held
        );
        // Orca routes the session: Orca's route, held or not.
        for holders in [nobody(), Holders::Processes(vec![42]), Holders::Unknown] {
            assert_eq!(
                closed_app_route(&closed(false, true, holders)),
                ClosedAppRoute::Unchanged
            );
        }
        // Open files that cannot be read change nothing: today's refusal.
        assert_eq!(
            closed_app_route(&closed(false, false, Holders::Unknown)),
            ClosedAppRoute::Unchanged
        );
        // Muster's own child still runs a turn of this thread: it waits,
        // whatever else holds the thread.
        let mut running = closed(false, false, Holders::Processes(vec![42]));
        running.resumed_turn = true;
        assert_eq!(closed_app_route(&running), ClosedAppRoute::Busy);
        running.app_running = true;
        assert_eq!(closed_app_route(&running), ClosedAppRoute::Busy);
        // Other providers keep their routes.
        for provider in ["claude", "deepseek", "orca-ide", "codex-cli"] {
            let mut other = closed(false, false, nobody());
            other.provider = provider;
            assert_eq!(closed_app_route(&other), ClosedAppRoute::Unchanged);
        }
    }

    /// The refusal for a thread another process has open says so, names
    /// the app that is closed and, for a session started from the command
    /// line, the one terminal Muster reaches, as ADR 0007's words do.
    #[test]
    fn a_held_thread_is_refused_with_words_that_say_who_holds_it() {
        let terminal = thread_held("codex", "cli").unwrap();
        for words in [
            "started from the command line",
            "another process on this Mac still has its thread open",
            "such as the Codex CLI in a terminal",
            "The Codex app is not running",
            "Muster continues a thread itself only when no other process has it open",
            "Muster reaches only Orca's, while Orca runs it",
            "Nothing was changed.",
        ] {
            assert!(terminal.contains(words), "{words:?} in {terminal:?}");
        }
        for launch in ["desktop", "", "ide", "exec"] {
            let held = thread_held("codex", launch).unwrap();
            assert!(
                held.starts_with(
                    "The Codex app is not running on this Mac, and another process still has this thread open"
                ),
                "{launch:?}: {held:?}"
            );
            assert!(held.contains("such as the Codex CLI in a terminal"));
            assert!(held.ends_with("Nothing was changed."), "{held:?}");
            assert_ne!(Some(held), app_not_running("codex", launch));
        }
        // Muster continues no other provider's threads.
        assert_eq!(thread_held("claude", "desktop"), None);
        assert_eq!(thread_held("codex-cli", "cli"), None);
        assert!(RESUMED_TURN_RUNNING.ends_with("Nothing was sent."));
    }

    /// Orca's control route needs no owner's switch (ADR 0011): its
    /// sessions offer what the profile declares on every machine.
    #[test]
    fn orca_offers_its_declared_control_everywhere() {
        let declared = capabilities("orca-ide", Domain::App).unwrap();
        for capability in [
            Capability::Send,
            Capability::Respond,
            Capability::Questions,
            Capability::Interrupt,
            Capability::Queue,
            Capability::ModelOptions,
            Capability::Files,
        ] {
            assert!(declared.offers(capability), "{capability:?}");
        }
        // What never uses the route is cut from a set, never added to it.
        assert_eq!(
            CapabilitySet::NONE
                .with(Capability::Send, true)
                .both(APART_FROM_CONTROL),
            CapabilitySet::NONE
        );
    }

    /// A Windows host's desktop-app agent sessions take prompts and keep
    /// their files; any other host's, and a host this client knows no
    /// platform of, are not limited; a Windows host that advertises the
    /// control service is not either. Chats, CLI and cloud sessions, and an
    /// app served by its own runtime, keep what they declare (ADR 0005).
    #[test]
    fn a_windows_host_offers_only_a_prompt_for_desktop_app_sessions() {
        let none: [&str; 0] = [];
        let limit = host_limit("codex", Domain::App, "windows", &none);
        assert_eq!(limit, SEND_ONLY);
        for capability in Capability::ALL {
            assert_eq!(
                limit.offers(capability),
                matches!(capability, Capability::Send | Capability::Files),
                "{capability:?}"
            );
        }
        assert_eq!(
            host_limit("claude", Domain::App, "windows", &["agent"]),
            SEND_ONLY
        );
        // A Windows host that answers question cards offers them for a
        // Codex thread, and only for one.
        let questions = ["agent", muster_proto::APP_QUESTIONS];
        let limit = host_limit("codex", Domain::App, "windows", &questions);
        assert_eq!(limit, SEND_AND_QUESTIONS);
        for capability in Capability::ALL {
            assert_eq!(
                limit.offers(capability),
                matches!(
                    capability,
                    Capability::Send | Capability::Files | Capability::Questions
                ),
                "{capability:?}"
            );
        }
        assert_eq!(
            host_limit("claude", Domain::App, "windows", &questions),
            SEND_ONLY
        );
        for platform in ["macos", "linux", ""] {
            assert_eq!(
                host_limit("codex", Domain::App, platform, &none),
                CapabilitySet::ALL
            );
        }
        assert_eq!(
            host_limit(
                "codex",
                Domain::App,
                "windows",
                &["agent", muster_proto::APP_CONTROL]
            ),
            CapabilitySet::ALL
        );
        for domain in [Domain::Chat, Domain::SideChat, Domain::Cli, Domain::Cloud] {
            assert_eq!(
                host_limit("codex", domain, "windows", &none),
                CapabilitySet::ALL,
                "{domain:?}"
            );
        }
        // An app driven through its own runtime does not go through the
        // host's Accessibility adapter.
        assert_eq!(
            host_limit("deepseek", Domain::App, "windows", &none),
            CapabilitySet::ALL
        );
        for capability in Capability::ALL {
            assert!(CapabilitySet::ALL.offers(capability), "{capability:?}");
        }
    }

    /// Plugin apps follow the two AX providers.
    #[test]
    fn creation_is_offered_in_claude_codex_orca_and_dsh() {
        assert_eq!(creatable(), ["claude", "codex", "orca-ide", "deepseek"]);
    }

    fn offered(provider: &str, domain: Domain) -> Vec<Capability> {
        let set = capabilities(provider, domain).unwrap();
        Capability::ALL
            .into_iter()
            .filter(|c| set.offers(*c))
            .collect()
    }

    /// Every app answers every cell from its profile, so a new app states
    /// each one in its `[capabilities]`.
    #[test]
    fn an_app_session_offers_what_its_profile_declares() {
        for provider in Provider::all() {
            let app = provider.profile();
            let declared = app.capabilities;
            for domain in [Domain::App, Domain::Chat, Domain::SideChat] {
                let set = capabilities(provider.as_str(), domain).unwrap();
                for (capability, expected) in [
                    (Capability::Send, declared.send),
                    (Capability::Respond, declared.respond),
                    (Capability::Interrupt, declared.interrupt),
                    (Capability::Questions, declared.questions),
                    (Capability::Queue, declared.queue),
                    (Capability::Files, declared.files),
                    (Capability::ModelOptions, declared.model_options),
                    (Capability::Organize, declared.organization),
                    (Capability::Inspect, true),
                    (Capability::EndProcess, declared.end_process),
                ] {
                    assert_eq!(
                        set.offers(capability),
                        expected,
                        "{} {domain:?} {capability:?}",
                        provider.as_str()
                    );
                }
            }
        }
    }

    #[test]
    fn the_cells_the_daemon_refused_before_are_still_refused() {
        let app = |provider| capabilities(provider, Domain::App).unwrap();
        assert!(!app("deepseek").offers(Capability::Queue));
        assert!(!app("deepseek").offers(Capability::ModelOptions));
        assert!(!app("deepseek").offers(Capability::Organize));
        assert!(app("codex").offers(Capability::Queue));
        assert!(app("claude").offers(Capability::Questions));
        assert!(app("claude").offers(Capability::ModelOptions));
        assert!(app("codex").offers(Capability::Organize));
        assert_eq!(
            app("deepseek").availability(Capability::Queue),
            Availability::Unsupported("queued messages")
        );
    }

    #[test]
    fn a_cloud_session_takes_a_prompt_where_its_profile_says_and_nothing_else() {
        assert_eq!(offered("claude", Domain::Cloud), [Capability::Send]);
        assert!(offered("codex", Domain::Cloud).is_empty());
        assert_eq!(capabilities("deepseek", Domain::Cloud), None);
    }

    /// CatDesk was removed (ADR 0013). A catalog row, session id or request
    /// from an older device that still names it is an unknown provider:
    /// nothing is profiled or routed for it, and each operation on it is
    /// refused on its own, never with a panic.
    #[test]
    fn a_removed_provider_is_unknown_and_refused_per_request() {
        use muster_proto::v1::{
            AgentOrganizeRequest, AgentSession, agent_organize_request::Action,
        };
        const RETIRED: &str = "catdesk";
        assert!(Provider::parse(RETIRED).is_none());
        assert!(crate::profile::app(RETIRED).is_none());
        assert!(Provider::all().all(|p| p.as_str() != RETIRED));
        assert_eq!(capabilities(RETIRED, Domain::App), None);
        assert_eq!(Route::of_app(RETIRED), Route::Accessibility);
        assert_eq!(Domain::of("cloud:catdesk:1"), Domain::App);
        const ID: &str = "0199a4e7-1d2c-7ab0-8c3d-4e5f60718293";
        let session = AgentSession {
            id: ID.into(),
            provider: RETIRED.into(),
            mode: "code".into(),
            ..Default::default()
        };
        let request = AgentOrganizeRequest {
            session: ID.into(),
            action: Action::CreateSection as i32,
            name: "Later".into(),
            ..Default::default()
        };
        assert!(matches!(
            crate::organization::prepare(&crate::AgentConfig::default(), &session, &request),
            Err(crate::Error::Unavailable(_))
        ));
        let queue: crate::queue::Source = std::sync::Arc::new(|| Ok(Vec::new()));
        assert!(matches!(
            crate::queue::Admission::new(queue, RETIRED, "hello"),
            Err(crate::Error::Invalid(_))
        ));
    }

    #[test]
    fn a_cli_session_takes_text_answers_and_an_interrupt_whatever_its_provider() {
        for provider in ["claude-cli", "codex-cli"] {
            assert_eq!(
                offered(provider, Domain::Cli),
                [
                    Capability::Send,
                    Capability::Respond,
                    Capability::Interrupt,
                    Capability::Questions,
                    Capability::Files,
                    Capability::ModelOptions,
                    Capability::EndProcess
                ]
            );
        }
        for provider in ["claude", "codex", "orca", "nobody"] {
            assert_eq!(
                offered(provider, Domain::Cli),
                [
                    Capability::Send,
                    Capability::Respond,
                    Capability::Interrupt,
                    Capability::Questions,
                    Capability::EndProcess
                ]
            );
        }
    }

    /// End process (ADR 0008): every CLI child Muster owns, a desktop app
    /// only where its profile turns it on (Claude, not Codex), never a
    /// cloud session, and never a desktop app session on a Windows host
    /// whose adapter only sends.
    #[test]
    fn end_process_is_offered_for_cli_children_and_where_a_profile_declares_it() {
        for provider in [
            "claude-cli",
            "codex-cli",
            "claude",
            "codex",
            "orca",
            "nobody",
        ] {
            assert!(
                capabilities(provider, Domain::Cli)
                    .unwrap()
                    .offers(Capability::EndProcess),
                "{provider}"
            );
        }
        let app = |provider| capabilities(provider, Domain::App).unwrap();
        assert!(app("claude").offers(Capability::EndProcess));
        assert!(!app("codex").offers(Capability::EndProcess));
        assert_eq!(
            app("codex").availability(Capability::EndProcess),
            Availability::Unsupported("ending its process")
        );
        for provider in ["claude", "codex"] {
            assert!(
                !capabilities(provider, Domain::Cloud)
                    .unwrap()
                    .offers(Capability::EndProcess),
                "{provider}"
            );
        }
        let none: [&str; 0] = [];
        assert!(
            !app("claude")
                .both(host_limit("claude", Domain::App, "windows", &none))
                .offers(Capability::EndProcess)
        );
        assert!(
            app("claude")
                .both(host_limit("claude", Domain::App, "macos", &none))
                .offers(Capability::EndProcess)
        );
        let declared = |end_process| {
            CapabilitySet::declared(&profile::Capabilities {
                end_process,
                ..profile::app("claude").unwrap().capabilities
            })
        };
        assert!(declared(true).offers(Capability::EndProcess));
        assert!(!declared(false).offers(Capability::EndProcess));
    }

    /// Each capability has its own bit, and ALL names each one once.
    #[test]
    fn every_capability_has_its_own_bit() {
        let mut seen = 0u16;
        for capability in Capability::ALL {
            assert_eq!(seen & capability.bit(), 0, "{capability:?}");
            seen |= capability.bit();
            assert_eq!(
                CapabilitySet::NONE
                    .with(capability, true)
                    .with(capability, false),
                CapabilitySet::NONE
            );
        }
        assert_eq!(CapabilitySet(seen), CapabilitySet::ALL);
    }

    #[test]
    fn a_provider_without_a_profile_is_refused_nothing_here() {
        assert_eq!(capabilities("nobody", Domain::App), None);
        let route = SessionRoute::of(Domain::App, "nobody".into());
        assert_eq!(
            route.availability(Capability::Send),
            Availability::Available
        );
        assert_eq!(route.route(), Route::Accessibility);
        assert_eq!(route.label(), "nobody");
    }

    #[test]
    fn the_domain_and_the_driver_decide_the_route() {
        let route = |domain, provider: &str| SessionRoute::of(domain, provider.into());
        assert_eq!(route(Domain::App, "claude").route(), Route::Accessibility);
        assert_eq!(route(Domain::Chat, "codex").route(), Route::Accessibility);
        assert_eq!(route(Domain::App, "deepseek").route(), Route::Plugin);
        assert_eq!(route(Domain::Cloud, "claude").route(), Route::Cloud);
        assert_eq!(route(Domain::Cli, "claude").route(), Route::Cli);
        assert!(route(Domain::Cli, "claude").app.is_none());
        assert!(route(Domain::Cloud, "claude").route().independent());
        assert!(!route(Domain::App, "deepseek").route().independent());
        assert!(!route(Domain::App, "deepseek").route().needs_accessibility());
        for capability in Capability::ALL {
            let route = route(Domain::App, "claude");
            assert_eq!(route.route_for(capability), route.route());
        }
        assert_eq!(route(Domain::App, "orca-ide").route(), Route::Plugin);
        assert!(!route(Domain::App, "orca-ide").route().needs_accessibility());
        // The plugin route is the driver's answer, and it agrees with the
        // profile that records the app's local interface.
        for provider in Provider::all() {
            assert_eq!(
                provider.driver().route() == Route::Plugin,
                provider.profile().local_interface(),
                "{}",
                provider.as_str()
            );
        }
    }

    #[test]
    fn a_refusal_names_the_provider_as_it_always_did() {
        let route = |domain, provider: &str| SessionRoute::of(domain, provider.into());
        let claude = Provider::parse("claude").unwrap().profile();
        assert_eq!(route(Domain::App, "claude").label(), claude.app.agent_label);
        assert_eq!(
            route(Domain::Cloud, "claude").label(),
            claude.cloud.unwrap().label
        );
    }
}
