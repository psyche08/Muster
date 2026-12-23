//! The agent service's configuration.

use crate::*;

#[derive(Clone)]
pub struct AgentConfig {
    /// Compatibility tests only. Desktop hosts always use the verified app links.
    #[doc(hidden)]
    pub offline_app_fixtures: bool,
    /// Private, disposable history projections; no source files are modified.
    pub history_cache: Option<PathBuf>,
    /// Host-owned upload root, separate from provider project roots.
    pub attachment_root: Option<PathBuf>,
    pub side_chat_db: Option<PathBuf>,
    pub codex_home: Option<PathBuf>,
    /// Independent Codex CLI storage used by Orca terminals (ADR 0011).
    pub orca_codex_home: Option<PathBuf>,
    /// Shared runtime. Only locally linked Codex sessions enter the catalog.
    pub orca_runtime_codex_home: Option<PathBuf>,
    pub claude_home: Option<PathBuf>,
    /// The Claude Code config folder Orca starts its terminal agents with,
    /// when it is not `claude_home` (ADR 0011): its conversations are listed
    /// beside the others, but run on Orca's model route, so Muster never
    /// forks one with this host's own Claude Code login.
    pub orca_claude_home: Option<PathBuf>,
    /// Claude.app's registry of desktop conversations, read for the
    /// sessions it has archived.
    pub claude_desktop: Option<PathBuf>,
    /// DeepSeek Harness's state directory (`~/.dsh`, its session logs).
    pub deepseek_home: Option<PathBuf>,
    /// Orca.app: its data directory. Nothing of Orca is read unless the
    /// home is given; with it, Orca's control is always on (ADR 0011).
    pub orca: orca_ide::Settings,
    pub poll: Duration,
    pub rescan: Duration,
    /// Parsed sessions nobody asked about for this long are dropped.
    pub idle_evict: Duration,
    /// The HTTPS transport for the providers' cloud sessions (`cloud`);
    /// `None` keeps the service to local sessions.
    pub cloud_http: Option<Arc<dyn cloud::Http>>,
    /// Owned native CLI runtime, separate from desktop controls.
    pub cli_runtime: Option<Arc<cli::runtime::NativeRuntime>>,
    /// Suggests the next message after a watched session's completed turn
    /// (the composer's ghost text, ADR 0010); `None` suggests nothing.
    pub predictor: Option<Arc<dyn prediction::Predictor>>,
    /// Muster's own archive of CLI-started sessions (ADR 0004); `None` keeps
    /// it in memory.
    pub muster_archive: Option<PathBuf>,
}

impl AgentConfig {
    /// Where `provider` keeps its sessions on this machine, if configured.
    pub fn home(&self, provider: Provider) -> Option<&PathBuf> {
        provider.driver().home(self)
    }

    pub(crate) fn in_orca_codex_home(&self, path: &std::path::Path) -> bool {
        self.orca_codex_source(path).is_some()
    }

    pub(crate) fn orca_codex_source(&self, path: &std::path::Path) -> Option<&std::path::Path> {
        self.orca_codex_home
            .iter()
            .chain(&self.orca_runtime_codex_home)
            .find(|h| Some(*h) != self.codex_home.as_ref() && path.starts_with(h))
            .map(PathBuf::as_path)
    }

    pub(crate) fn in_orca_agent_home(&self, path: &std::path::Path) -> bool {
        self.in_orca_codex_home(path) || self.in_orca_claude_home(path)
    }

    /// Whether `transcript` is a conversation in Orca's own Claude Code
    /// config folder ([`Self::orca_claude_home`]).
    pub fn in_orca_claude_home(&self, transcript: &std::path::Path) -> bool {
        self.orca_claude_home
            .as_ref()
            .is_some_and(|home| transcript.starts_with(home))
    }
}

impl std::fmt::Debug for AgentConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentConfig")
            .field("codex_home", &self.codex_home)
            .field("orca_codex_home", &self.orca_codex_home)
            .field("orca_runtime_codex_home", &self.orca_runtime_codex_home)
            .field("claude_home", &self.claude_home)
            .field("orca_claude_home", &self.orca_claude_home)
            .field("claude_desktop", &self.claude_desktop)
            .field("deepseek_home", &self.deepseek_home)
            .field("orca", &self.orca)
            .field("poll", &self.poll)
            .field("rescan", &self.rescan)
            .field("idle_evict", &self.idle_evict)
            .field("cloud", &self.cloud_http.is_some())
            .field("predictor", &self.predictor.is_some())
            .finish()
    }
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            offline_app_fixtures: false,
            history_cache: None,
            attachment_root: None,
            side_chat_db: None,
            codex_home: codex::home(),
            orca_codex_home: None,
            orca_runtime_codex_home: None,
            claude_home: claude::home(),
            // Off unless the daemon reads it from Orca's settings.
            orca_claude_home: None,
            claude_desktop: claude::desktop_registry(),
            deepseek_home: deepseek::home(),
            // Off unless the daemon says where Orca is: a test that takes
            // the defaults must not read this machine's Orca store.
            orca: orca_ide::Settings::default(),
            poll: Duration::from_millis(500),
            rescan: Duration::from_secs(5),
            idle_evict: Duration::from_secs(30 * 60),
            cloud_http: None,
            cli_runtime: None,
            predictor: None,
            muster_archive: None,
        }
    }
}
