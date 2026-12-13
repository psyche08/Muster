//! Which apps have a Chat mode, and how a conversation on screen is
//! named as an agent session (`<provider>-chat-<key>`).

use sha2::{Digest, Sha256};

use crate::model::Provider;

/// The two desktop apps with a Chat mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChatApp {
    /// Claude.app: the "Claude" entry of its Mode switch (the other is Code).
    Claude,
    /// ChatGPT.app (bundle com.openai.codex): ChatGPT mode; the other is Codex.
    ChatGpt,
}

impl ChatApp {
    pub const ALL: [ChatApp; 2] = [ChatApp::ChatGpt, ChatApp::Claude];

    pub fn provider(self) -> Provider {
        match self {
            ChatApp::Claude => crate::claude::PROVIDER,
            ChatApp::ChatGpt => crate::codex::PROVIDER,
        }
    }

    pub fn from_provider(provider: &str) -> Option<ChatApp> {
        // The other apps have no separate Chat mode.
        let provider = Provider::parse(provider)?;
        ChatApp::ALL
            .into_iter()
            .find(|app| app.provider() == provider)
    }

    /// The app's name as the user knows it in Chat mode. Desktop locks are
    /// keyed by it, so it must not change between releases.
    pub fn name(self) -> &'static str {
        muster_core::apps::app(self.provider().as_str())
            .and_then(|app| app.chat.as_ref())
            .map_or("", |chat| chat.label)
    }

    /// The app's profile (`crate::profile`): identity, process, controls.
    pub fn profile(self) -> &'static crate::profile::App {
        self.provider().profile()
    }

    /// How its Chat-mode controls are recognized (data, see
    /// `crate::profile`).
    pub fn controls(self) -> &'static crate::profile::ChatControls {
        match self {
            ChatApp::Claude => &crate::profile::CLAUDE_CHAT,
            ChatApp::ChatGpt => &crate::profile::CHATGPT_CHAT,
        }
    }

    fn prefix(self) -> String {
        crate::session_ref::chat_prefix(self)
    }
}

/// What identifies a conversation the app shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ChatKey {
    /// The empty page a new conversation starts from.
    New,
    /// The app's own conversation id (from its URL).
    Id(String),
    /// Dots home (unbound until observed against the catalog), or a legacy route.
    Dot(String),
    /// Only a title is exposed; unique titles select, renames are followed
    /// while the conversation is watched.
    Title(String),
}

/// The agent session id of a conversation: `<provider>-chat-<key>`.
pub fn session_id(app: ChatApp, key: &ChatKey) -> String {
    match key {
        ChatKey::New => format!("{}new", app.prefix()),
        ChatKey::Dot(id) => format!("{}dot:{}", app.prefix(), id.to_ascii_lowercase()),
        ChatKey::Id(id) => {
            let clean: String = id
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .take(64)
                .collect();
            format!("{}{}", app.prefix(), clean.to_ascii_lowercase())
        }
        ChatKey::Title(title) => {
            let digest = Sha256::digest(title.as_bytes());
            format!("{}t{}", app.prefix(), &hex::encode(digest)[..16])
        }
    }
}

/// The session id that starts a new conversation on its first send.
pub fn new_session_id(app: ChatApp) -> String {
    session_id(app, &ChatKey::New)
}

/// The app a chat session id belongs to; `None` for transcript sessions.
pub fn app_of(session: &str) -> Option<ChatApp> {
    match crate::session_ref::SessionRef::parse(session) {
        crate::session_ref::SessionRef::Chat { app, .. } => Some(app),
        _ => None,
    }
}

pub fn is_new_session(session: &str) -> bool {
    app_of(session).is_some_and(|app| session == new_session_id(app))
}

pub const DOTS_PROVIDER: &str = "chatgpt-dots";

pub const DOT_HOME: &str = "home";

pub(crate) fn dots_session(account: &str) -> String {
    let digest = Sha256::digest(format!("dots:{account}"));
    session_id(ChatApp::ChatGpt, &ChatKey::Dot(format!("home-{digest:x}")))
}

pub fn is_dot_home(session: &str) -> bool {
    session
        .strip_prefix("codex-chat-dot:home-")
        .is_some_and(|digest| {
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
}

// Keep classifying old UUIDs for authorization and filtering. They must
// never be aliases for an account's home.
pub fn dot_id(session: &str) -> Option<&str> {
    session
        .strip_prefix("codex-chat-dot:")
        .filter(|id| crate::viewer::is_uuid(id) || is_dot_home(session))
}

pub fn is_dot(row: &muster_proto::v1::AgentSession) -> bool {
    row.provider == ChatApp::ChatGpt.provider().as_str()
        && row.mode == "chat"
        && dot_id(&row.id).is_some()
}
