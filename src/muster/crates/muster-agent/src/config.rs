//! The agent service's configuration.

use crate::*;

#[derive(Clone)]
pub struct AgentConfig {
    /// Private, disposable history projections; no source files are modified.
    pub history_cache: Option<PathBuf>,
    pub side_chat_db: Option<PathBuf>,
    pub codex_home: Option<PathBuf>,
    pub claude_home: Option<PathBuf>,
    /// Claude.app's registry of desktop conversations, read for the
    /// sessions it has archived.
    pub claude_desktop: Option<PathBuf>,
    /// CatDesk's data directory (its SQLite store lives there).
    pub catdesk_home: Option<PathBuf>,
    /// DeepSeek Harness's state directory (`~/.dsh`, its session logs).
    pub deepseek_home: Option<PathBuf>,
    /// Orca.app: its data directory and the switch of its control route.
    /// Nothing of Orca is read unless the home is given.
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
    /// (the composer's ghost text, ADR 0413); `None` suggests nothing.
    pub predictor: Option<Arc<dyn prediction::Predictor>>,
    /// Muster's own archive of CLI-started sessions (ADR 0212); `None` keeps
    /// it in memory.
    pub muster_archive: Option<PathBuf>,
}

impl AgentConfig {
    /// Where `provider` keeps its sessions on this machine, if configured.
    pub fn home(&self, provider: Provider) -> Option<&PathBuf> {
        provider.driver().home(self)
    }
}

impl std::fmt::Debug for AgentConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentConfig")
            .field("codex_home", &self.codex_home)
            .field("claude_home", &self.claude_home)
            .field("claude_desktop", &self.claude_desktop)
            .field("catdesk_home", &self.catdesk_home)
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
            history_cache: None,
            side_chat_db: None,
            codex_home: codex::home(),
            claude_home: claude::home(),
            claude_desktop: claude::desktop_registry(),
            catdesk_home: catdesk::home(),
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
