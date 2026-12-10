//! What a session offers and how an operation reaches it (ADR 0341 §6).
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
}

impl Capability {
    pub const ALL: [Capability; 9] = [
        Capability::Send,
        Capability::Respond,
        Capability::Interrupt,
        Capability::Questions,
        Capability::Queue,
        Capability::Files,
        Capability::ModelOptions,
        Capability::Organize,
        Capability::Inspect,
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

/// What a child process Muster owns takes: text, answers and an
/// interrupt. It has no window to inspect and no sidebar.
const CLI: CapabilitySet = CapabilitySet::NONE
    .with(Capability::Send, true)
    .with(Capability::Respond, true)
    .with(Capability::Questions, true)
    .with(Capability::Interrupt, true);

/// A Codex or Claude Code CLI child also takes a model and an effort: the
/// runtime reads its catalog and journals the choice (ADR 0377).
const CLI_WITH_MODELS: CapabilitySet = CLI.with(Capability::ModelOptions, true);

/// What never goes through an app's own control route, whatever the app:
/// the working tree, its files and its Git history are read by the daemon
/// from the session's directory. An app whose control waits for its
/// owner's switch still offers these while the switch is off
/// ([`capabilities_on`]).
pub const APART_FROM_CONTROL: CapabilitySet = CapabilitySet::NONE.with(Capability::Files, true);

/// What a session of `provider` in `domain` offers; `None` when this build
/// has no profile to consult, which refuses nothing here.
pub fn capabilities(provider: &str, domain: Domain) -> Option<CapabilitySet> {
    match domain {
        Domain::Cli if muster_core::apps::native_cli(provider).is_some() => Some(CLI_WITH_MODELS),
        Domain::Cli => Some(CLI),
        // Everything but a prompt stays with the provider's web app.
        Domain::Cloud => profile::cloud(provider)
            .map(|cloud| CapabilitySet::NONE.with(Capability::Send, cloud.capabilities.send)),
        Domain::App | Domain::Chat | Domain::SideChat => {
            profile::app(provider).map(|app| CapabilitySet::declared(&app.capabilities))
        }
    }
}

/// The service a machine advertises while its owner lets Muster use the
/// interface `provider`'s app serves; `None` for an app whose
/// capabilities need no such consent.
pub fn owner_switch(provider: &str) -> Option<&'static str> {
    profile::app(provider)?.runtime?.switch
}

/// What a session of `provider` in `domain` offers on a machine that
/// advertises `services`: what [`capabilities`] says, cut down to
/// [`APART_FROM_CONTROL`] where the app's control waits for an
/// [`owner_switch`] the machine does not advertise (an older daemon, or
/// one whose owner has it off).
pub fn capabilities_on<S: AsRef<str>>(
    provider: &str,
    domain: Domain,
    services: &[S],
) -> Option<CapabilitySet> {
    let declared = capabilities(provider, domain)?;
    let on = match domain {
        Domain::Cli | Domain::Cloud => true,
        Domain::App | Domain::Chat | Domain::SideChat => owner_switch(provider)
            .is_none_or(|switch| services.iter().any(|service| service.as_ref() == switch)),
    };
    Some(if on {
        declared
    } else {
        declared.both(APART_FROM_CONTROL)
    })
}

/// What a desktop app's agent session reached through Accessibility offers
/// on a host whose adapter only sends (ADR 0384): the prompt, and what
/// never goes through the app.
pub const SEND_ONLY: CapabilitySet = APART_FROM_CONTROL.with(Capability::Send, true);

/// Whether the Accessibility adapter of a host of `platform` that
/// advertises `services` controls a desktop app's agent sessions beyond a
/// prompt. A Windows host's Codex adapter sends and does nothing else (ADR
/// 0281), so a Windows host does only when it advertises
/// [`muster_proto::APP_CONTROL`], which no Windows build does yet. Every
/// other host does, advertised or not: a Mac's adapter did before the
/// service existed, and an older host predates it.
pub fn app_control<S: AsRef<str>>(platform: &str, services: &[S]) -> bool {
    platform != "windows"
        || services
            .iter()
            .any(|service| service.as_ref() == muster_proto::APP_CONTROL)
}

/// The most a session of `provider` in `domain` offers on a host of
/// `platform` that advertises `services`, apart from what its profile
/// declares: [`SEND_ONLY`] for a desktop app's agent session (`Domain::App`)
/// reached through Accessibility on a host without [`app_control`], and
/// everything otherwise. A chat, side chat, CLI or cloud session, and an
/// app served by its own runtime, are not limited here.
pub fn host_limit<S: AsRef<str>>(
    provider: &str,
    domain: Domain,
    platform: &str,
    services: &[S],
) -> CapabilitySet {
    if domain == Domain::App
        && Route::of_app(provider) == Route::Accessibility
        && !app_control(platform, services)
    {
        SEND_ONLY
    } else {
        CapabilitySet::ALL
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
    /// that runs in an Orca terminal (ADR 0446).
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

/// The apps a client may ask a Mac to start a session in, in the order
/// they are offered.
pub fn creatable() -> Vec<&'static str> {
    let mut offered: Vec<_> = Provider::all()
        .filter_map(|p| Some((p.driver().creation_rank()?, p.as_str())))
        .collect();
    offered.sort();
    offered.into_iter().map(|(_, provider)| provider).collect()
}

/// Why an operation on a session of the desktop app `provider` stopped
/// before anything was typed: the app that carries it has no running
/// process on this Mac (ADR 0445). `None` when `provider` names no desktop
/// app.
///
/// `launch` is the session's launch origin ([`crate::launch`]). It shapes
/// the words only and routes nothing (ADR 0212). The person may be
/// watching that session live in a terminal, so its words say where
/// Muster can reach such a session instead of asking only for an app the
/// person never opened: an Orca terminal, through Orca (ADR 0446), and no
/// other.
pub fn app_not_running(provider: &str, launch: &str) -> Option<String> {
    let app = muster_core::apps::app(provider)?;
    let (agent, source) = (app.agent_label, app.source_label);
    Some(if launch == "cli" {
        format!(
            "This {agent} session was started from the command line, and Muster reaches it through the {source} app, which is not running on this Mac. Of the terminals a {agent} CLI runs in, Muster reaches only Orca's, while Orca runs it and Orca's control through Muster is turned on: otherwise continue in the terminal, or open the session in the {source} app and try again. Nothing was changed."
        )
    } else {
        format!(
            "The {source} app is not running on this Mac, and Muster reaches {agent} sessions only through it. Open the session in the {source} app, then try again. Nothing was changed."
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 2026-12-10 report: a phone's prompt for a Codex thread that a
    /// Codex CLI in an Orca terminal pane held, on a Mac where the Codex
    /// app was not running, failed with "not visible in its native app".
    /// The refusal names the app that is missing and, for a session
    /// started from the command line, the one terminal Muster reaches
    /// (ADR 0445, ADR 0446).
    #[test]
    fn a_closed_app_is_named_and_a_terminal_session_is_told_which_terminal_muster_reaches() {
        let terminal = app_not_running("codex", "cli").unwrap();
        for words in [
            "started from the command line",
            "the Codex app, which is not running on this Mac",
            "Muster reaches only Orca's",
            "Orca's control through Muster is turned on",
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

    /// Orca's control route is offered only by a machine that advertises
    /// its owner's switch; what never uses the route is offered either
    /// way, and an app with no switch is offered as declared.
    #[test]
    fn a_switched_app_offers_only_what_is_apart_from_control_where_its_switch_is_not_advertised() {
        let switch = owner_switch("orca-ide").unwrap();
        assert_eq!(switch, "agent.orca-ide.control.v1");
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
        let off = capabilities_on("orca-ide", Domain::App, &["agent", "agent.chat"]).unwrap();
        for capability in Capability::ALL {
            assert_eq!(
                off.offers(capability),
                capability == Capability::Files,
                "{capability:?}"
            );
        }
        assert_eq!(off, declared.both(APART_FROM_CONTROL));
        // The set is cut down, never added to: an app that declares no
        // files offers none with its switch off.
        assert_eq!(
            CapabilitySet::NONE
                .with(Capability::Send, true)
                .both(APART_FROM_CONTROL),
            CapabilitySet::NONE
        );
        assert_eq!(
            capabilities_on("orca-ide", Domain::App, &["agent", switch]),
            Some(declared)
        );
        for provider in ["claude", "codex", "deepseek"] {
            assert_eq!(owner_switch(provider), None);
            assert_eq!(
                capabilities_on::<&str>(provider, Domain::App, &[]),
                capabilities(provider, Domain::App)
            );
        }
        assert_eq!(capabilities_on::<&str>("nobody", Domain::App, &[]), None);
        assert_eq!(
            capabilities_on::<&str>("orca-ide", Domain::Cli, &[]),
            capabilities("orca-ide", Domain::Cli)
        );
    }

    /// A Windows host's desktop-app agent sessions take prompts and keep
    /// their files; any other host's, and a host this client knows no
    /// platform of, are not limited; a Windows host that advertises the
    /// control service is not either. Chats, CLI and cloud sessions, and an
    /// app served by its own runtime, keep what they declare (ADR 0384).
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

    /// Creation is offered in Claude and Codex, in that order.
    #[test]
    fn creation_is_offered_in_claude_then_codex() {
        assert_eq!(creatable(), ["claude", "codex"]);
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

    /// CatDesk was removed (ADR 0447). A catalog row, session id or request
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
        assert_eq!(capabilities_on::<&str>(RETIRED, Domain::App, &[]), None);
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
                    Capability::ModelOptions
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
                    Capability::Questions
                ]
            );
        }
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
