//! The desktop apps Muster drives (ARCHITECTURE §3.6.4): what identifies
//! each one and what people call it, in one table. How an app's sessions are
//! read and its controls found lives in muster-agent and muster-platform;
//! this is only who the app is.

/// One desktop app whose sessions Muster views and controls.
#[derive(Debug, PartialEq, Eq)]
pub struct DesktopApp {
    /// The agent provider: session providers, `agents:<provider>` scopes and
    /// Locked Use provider queues.
    pub provider: &'static str,
    /// How access settings name its agent.
    pub agent_label: &'static str,
    /// How a catalog names the app as the source of a session.
    pub source_label: &'static str,
    /// Its ordinary Chat mode, if the app has one.
    pub chat: Option<ChatMode>,
    /// The macOS bundle identifier, also the local Accessibility allowlist entry.
    pub bundle_id: &'static str,
    /// The Apple Developer team that signs the app.
    pub team_id: &'static str,
}

/// An app's ordinary (non-agent) chats.
#[derive(Debug, PartialEq, Eq)]
pub struct ChatMode {
    /// `chats:<provider>`.
    pub provider: &'static str,
    /// The app as people know it in Chat mode.
    pub label: &'static str,
}

/// Codex, inside the ChatGPT desktop app, whose ChatGPT mode has chats.
pub const CODEX: DesktopApp = DesktopApp {
    provider: "codex",
    agent_label: "Codex",
    source_label: "Codex",
    chat: Some(ChatMode {
        provider: "chatgpt",
        label: "ChatGPT",
    }),
    bundle_id: "com.openai.codex",
    team_id: "2DC432GLL2",
};

/// Claude Code in the Claude desktop app, whose Claude mode has chats.
pub const CLAUDE: DesktopApp = DesktopApp {
    provider: "claude",
    agent_label: "Claude Code",
    source_label: "Claude",
    chat: Some(ChatMode {
        provider: "claude",
        label: "Claude",
    }),
    bundle_id: "com.anthropic.claudefordesktop",
    team_id: "Q6L2SF6YDW",
};

/// CatDesk; it has no separate Chat mode.
pub const CATDESK: DesktopApp = DesktopApp {
    provider: "catdesk",
    agent_label: "CatDesk",
    source_label: "Catdesk",
    chat: None,
    bundle_id: "com.catpaw.cowork",
    team_id: "BHWTW6L8X6",
};

/// DeepSeek Harness; it has no separate Chat mode.
pub const DEEPSEEK: DesktopApp = DesktopApp {
    provider: "deepseek",
    agent_label: "DeepSeek Harness",
    source_label: "DeepSeek",
    chat: None,
    bundle_id: "com.deepseek.dsh",
    team_id: "NAN929V4UM",
};

/// Orca.app (ADR 0340); it has no separate Chat mode. Its provider is not
/// [`CLI_GROUP`]: that older name stands for Muster's own CLI sessions.
pub const ORCA_IDE: DesktopApp = DesktopApp {
    provider: "orca-ide",
    agent_label: "Orca",
    source_label: "Orca",
    chat: None,
    bundle_id: "com.stablyai.orca",
    team_id: "6CX3WHS9HZ",
};

/// Every app, in the order lists show them.
pub static APPS: [&DesktopApp; 5] = [&CODEX, &CLAUDE, &CATDESK, &DEEPSEEK, &ORCA_IDE];

/// The app whose agent provider is `provider`.
pub fn app(provider: &str) -> Option<&'static DesktopApp> {
    APPS.iter().copied().find(|a| a.provider == provider)
}

/// The app with a Chat mode by either of its names (`claude`; `chatgpt` or
/// `codex`), ignoring case: what a person types in a diagnostic.
pub fn chat_app(name: &str) -> Option<&'static DesktopApp> {
    let name = name.to_ascii_lowercase();
    APPS.iter().copied().find(|a| {
        a.chat
            .as_ref()
            .is_some_and(|c| c.provider == name || a.provider == name)
    })
}

/// The label of a chat provider (`chatgpt` → ChatGPT).
pub fn chat_label(provider: &str) -> Option<&'static str> {
    APPS.iter()
        .find_map(|a| a.chat.as_ref().filter(|c| c.provider == provider))
        .map(|c| c.label)
}

/// Recovery when the native probe cannot identify a usable provider window.
pub fn chat_window_unavailable(provider: &str) -> String {
    let label = chat_app(provider)
        .and_then(|app| app.chat.as_ref())
        .map_or("the chat app", |chat| chat.label);
    format!("Show one main window for {label} on this desktop, then try again.")
}

/// A native process owned by the CLI journal. The agent name is the deployed
/// wire/storage value. Provider keys identify access grants and catalog rows.
#[derive(Debug, PartialEq, Eq)]
pub struct NativeCli {
    pub agent: &'static str,
    pub provider: &'static str,
    pub label: &'static str,
}

pub const NATIVE_CLIS: [NativeCli; 2] = [
    NativeCli {
        agent: "codex",
        provider: "codex-cli",
        label: "Codex CLI",
    },
    NativeCli {
        agent: "claude",
        provider: "claude-cli",
        label: "Claude Code CLI",
    },
];

pub fn native_cli_for_agent(agent: &str) -> Option<&'static NativeCli> {
    NATIVE_CLIS.iter().find(|c| c.agent == agent)
}

pub fn native_cli(provider: &str) -> Option<&'static NativeCli> {
    NATIVE_CLIS.iter().find(|c| c.provider == provider)
}

/// The creation RPC originally accepted executable names. Both spellings map
/// to the same provider and the same canonical operation fingerprint.
pub fn native_cli_request(value: &str) -> Option<&'static NativeCli> {
    native_cli(value).or_else(|| native_cli_for_agent(value))
}

/// The provider name that stands for every native CLI at once: the
/// historical catalog filter and scope suffix (`agents:orca`, ADR 0322).
/// Orca.app is a different provider with its own name.
pub const CLI_GROUP: &str = "orca";

/// How a catalog names [`CLI_GROUP`].
pub const CLI_GROUP_LABEL: &str = "CLI";

/// What kind of thing runs a provider's sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderKind {
    DesktopApp(&'static DesktopApp),
    NativeCli(&'static NativeCli),
}

/// One agent provider, whichever kind it is: the row every list of
/// providers is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProviderEntry {
    /// `AgentSession.provider` and the `agents:<provider>` scope suffix.
    pub provider: &'static str,
    /// How access settings name it.
    pub label: &'static str,
    /// How a catalog names it as the source of a session.
    pub source_label: &'static str,
    pub kind: ProviderKind,
}

impl From<&'static DesktopApp> for ProviderEntry {
    fn from(app: &'static DesktopApp) -> Self {
        Self {
            provider: app.provider,
            label: app.agent_label,
            source_label: app.source_label,
            kind: ProviderKind::DesktopApp(app),
        }
    }
}

impl From<&'static NativeCli> for ProviderEntry {
    fn from(cli: &'static NativeCli) -> Self {
        Self {
            provider: cli.provider,
            label: cli.label,
            source_label: cli.label,
            kind: ProviderKind::NativeCli(cli),
        }
    }
}

/// Every agent provider, in list order: the apps, then the native CLIs.
pub fn providers() -> impl Iterator<Item = ProviderEntry> {
    APPS.iter()
        .copied()
        .map(ProviderEntry::from)
        .chain(NATIVE_CLIS.iter().map(ProviderEntry::from))
}

/// The agent provider named `provider`.
pub fn provider(provider: &str) -> Option<ProviderEntry> {
    providers().find(|p| p.provider == provider)
}

/// The providers a group name stands for; only [`CLI_GROUP`] is a group.
pub fn provider_group(name: &str) -> Option<&'static [NativeCli]> {
    const CLIS: &[NativeCli] = &NATIVE_CLIS;
    (name == CLI_GROUP).then_some(CLIS)
}

/// How a catalog names `provider` as the source of a session; a group has
/// a name too.
pub fn source_label(provider: &str) -> Option<&'static str> {
    if provider == CLI_GROUP {
        return Some(CLI_GROUP_LABEL);
    }
    self::provider(provider).map(|p| p.source_label)
}

/// Agent providers, in list order.
pub fn agent_providers() -> Vec<&'static str> {
    APPS.iter()
        .map(|a| a.provider)
        .chain(NATIVE_CLIS.iter().map(|c| c.provider))
        .collect()
}

/// Chat providers, in list order.
pub fn chat_providers() -> Vec<&'static str> {
    APPS.iter()
        .filter_map(|a| a.chat.as_ref().map(|c| c.provider))
        .collect()
}

impl DesktopApp {
    /// The code signing requirement a process must satisfy to be this app.
    pub fn requirement(&self) -> String {
        format!(
            "identifier \"{}\" and anchor apple generic and certificate leaf[subject.OU] = \"{}\"",
            self.bundle_id, self.team_id
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_resolve_to_one_app() {
        assert_eq!(app("codex").unwrap().bundle_id, "com.openai.codex");
        assert!(app("chatgpt").is_none(), "a chat provider is not an agent");
        assert_eq!(chat_app("ChatGPT").unwrap().provider, "codex");
        assert_eq!(chat_app("codex").unwrap().provider, "codex");
        assert_eq!(chat_app("Claude").unwrap().provider, "claude");
        assert!(chat_app("catdesk").is_none(), "CatDesk has no Chat mode");
        assert!(
            chat_app("deepseek").is_none(),
            "DeepSeek Harness has no Chat mode"
        );
        assert_eq!(
            agent_providers(),
            [
                "codex",
                "claude",
                "catdesk",
                "deepseek",
                "orca-ide",
                "codex-cli",
                "claude-cli"
            ]
        );
        assert_eq!(chat_providers(), ["chatgpt", "claude"]);
        assert_eq!(chat_label("chatgpt"), Some("ChatGPT"));
        assert_eq!(chat_label("codex"), None);
    }

    /// One list covers both kinds of provider, in the order the two tables
    /// give, and the CLI group is a name beside them, not a provider.
    #[test]
    fn providers_join_both_tables() {
        assert_eq!(
            providers().map(|p| p.provider).collect::<Vec<_>>(),
            agent_providers()
        );
        assert_eq!(provider("claude").unwrap().label, "Claude Code");
        assert_eq!(provider("claude").unwrap().source_label, "Claude");
        assert!(matches!(
            provider("codex-cli").unwrap().kind,
            ProviderKind::NativeCli(cli) if cli.agent == "codex"
        ));
        assert!(provider(CLI_GROUP).is_none());
        assert_eq!(provider_group(CLI_GROUP).unwrap().len(), NATIVE_CLIS.len());
        assert!(provider_group("codex-cli").is_none());
        // What catalogs showed before the table held these names.
        for (name, label) in [
            ("codex", "Codex"),
            ("claude", "Claude"),
            ("catdesk", "Catdesk"),
            ("deepseek", "DeepSeek"),
            ("orca-ide", "Orca"),
            ("codex-cli", "Codex CLI"),
            ("claude-cli", "Claude Code CLI"),
            ("orca", "CLI"),
        ] {
            assert_eq!(source_label(name), Some(label));
        }
        assert_eq!(source_label("unknown"), None);
    }

    /// The requirements the controllers enforced before the table existed.
    #[test]
    fn requirements_are_unchanged() {
        assert_eq!(
            app("claude").unwrap().requirement(),
            "identifier \"com.anthropic.claudefordesktop\" and anchor apple generic and certificate leaf[subject.OU] = \"Q6L2SF6YDW\""
        );
        assert_eq!(
            app("codex").unwrap().requirement(),
            "identifier \"com.openai.codex\" and anchor apple generic and certificate leaf[subject.OU] = \"2DC432GLL2\""
        );
        assert_eq!(
            app("catdesk").unwrap().requirement(),
            "identifier \"com.catpaw.cowork\" and anchor apple generic and certificate leaf[subject.OU] = \"BHWTW6L8X6\""
        );
        // The installed DeepSeek Harness 0.2.1-rc.5's signature (codesign -dv).
        assert_eq!(
            app("deepseek").unwrap().requirement(),
            "identifier \"com.deepseek.dsh\" and anchor apple generic and certificate leaf[subject.OU] = \"NAN929V4UM\""
        );
        // The installed Orca 1.4.278's signature (codesign -dv).
        assert_eq!(
            app("orca-ide").unwrap().requirement(),
            "identifier \"com.stablyai.orca\" and anchor apple generic and certificate leaf[subject.OU] = \"6CX3WHS9HZ\""
        );
    }
}
