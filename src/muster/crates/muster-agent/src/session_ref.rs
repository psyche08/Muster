//! The grammar of session ids (ADR 0013). A session id says which domain
//! owns the session; this module is the one place that reads it. It parses
//! and never guesses: an id that matches no other form is an App session,
//! whose provider only the catalog knows.

use crate::desktop_chat::ChatApp;
use crate::model::Provider;

/// The namespace of CLI session ids created before archived ADR 0322; saved
/// bindings and older peers still use it.
pub const LEGACY_CLI_NAMESPACE: &str = "orca";
/// Cloud session ids carry the provider: `cloud:claude:session_…`.
pub const CLOUD_PREFIX: &str = "cloud:";
/// A side question of an App session: `btw:<parent uuid>:<32 hex>`.
pub const SIDE_CHAT_PREFIX: &str = "btw:";

/// Who owns a session. The set is closed: each domain has its own
/// lifecycle, lock and authorization rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Domain {
    /// A desktop app's agent session.
    App,
    /// The same app's ordinary chats.
    Chat,
    /// A child process Muster owns.
    Cli,
    /// The provider's cloud.
    Cloud,
    /// A Muster-journaled side question of an App session.
    SideChat,
}

impl Domain {
    pub fn of(id: &str) -> Domain {
        SessionRef::parse(id).domain()
    }
}

/// A session id, read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionRef<'a> {
    /// The app's own session id; the catalog knows the provider.
    App { native: &'a str },
    /// `<provider>-chat-<key>`.
    Chat { app: ChatApp, key: &'a str },
    /// `<namespace>:<runtime>:<session>`; the namespace is a native CLI
    /// provider or the legacy `orca`, whose provider the journal knows.
    Cli { namespace: &'a str, rest: &'a str },
    /// `cloud:<provider>:<remote>`.
    Cloud { provider: Provider, remote: &'a str },
    /// `btw:<parent>:<child>`.
    SideChat { parent: &'a str, child: &'a str },
}

impl<'a> SessionRef<'a> {
    /// The forms are disjoint: a CLI namespace, `cloud` and `btw` end at
    /// the first colon, and none of them begins with a chat prefix.
    pub fn parse(id: &'a str) -> SessionRef<'a> {
        if let Some((parent, child)) = side_chat(id) {
            return SessionRef::SideChat { parent, child };
        }
        if let Some((namespace, rest)) = id.split_once(':')
            && (namespace == LEGACY_CLI_NAMESPACE
                || muster_core::apps::native_cli(namespace).is_some())
        {
            return SessionRef::Cli { namespace, rest };
        }
        if let Some((provider, remote)) = cloud(id) {
            return SessionRef::Cloud { provider, remote };
        }
        // As `chat_prefix`, matched without building it: every catalog
        // lookup parses its id.
        for app in ChatApp::ALL {
            if let Some(key) = id
                .strip_prefix(app.provider().as_str())
                .and_then(|rest| rest.strip_prefix(CHAT_INFIX))
                && !key.is_empty()
            {
                return SessionRef::Chat { app, key };
            }
        }
        SessionRef::App { native: id }
    }

    pub fn domain(&self) -> Domain {
        match self {
            SessionRef::App { .. } => Domain::App,
            SessionRef::Chat { .. } => Domain::Chat,
            SessionRef::Cli { .. } => Domain::Cli,
            SessionRef::Cloud { .. } => Domain::Cloud,
            SessionRef::SideChat { .. } => Domain::SideChat,
        }
    }
}

/// The prefix of an app's chat session ids.
const CHAT_INFIX: &str = "-chat-";

pub fn chat_prefix(app: ChatApp) -> String {
    format!("{}{CHAT_INFIX}", app.provider().as_str())
}

fn side_chat(id: &str) -> Option<(&str, &str)> {
    let (parent, child) = id.strip_prefix(SIDE_CHAT_PREFIX)?.split_once(':')?;
    (crate::viewer::is_uuid(parent)
        && child.len() == 32
        && child.bytes().all(|b| b.is_ascii_hexdigit()))
    .then_some((parent, child))
}

fn cloud(id: &str) -> Option<(Provider, &str)> {
    let rest = id.strip_prefix(CLOUD_PREFIX)?;
    let (provider, remote) = rest.split_once(':')?;
    let provider = Provider::parse(provider)?;
    let safe = !remote.is_empty()
        && remote
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    safe.then_some((provider, remote))
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "0199a5b4-7d2e-7c31-9a54-3f1b2c4d5e6f";

    #[test]
    fn every_id_form_has_one_domain() {
        let side = format!("btw:{UUID}:{}", "a".repeat(32));
        let cases = [
            (UUID, Domain::App),
            ("claude-subagent:parent:agent", Domain::App),
            ("session-20261127-abc", Domain::App),
            ("orca:00ff:0a0b", Domain::Cli),
            ("codex-cli:00ff:0a0b", Domain::Cli),
            ("claude-cli:00ff:0a0b", Domain::Cli),
            ("cloud:claude:session_01Abc-9", Domain::Cloud),
            ("cloud:codex:task_e_1", Domain::Cloud),
            ("claude-chat-new", Domain::Chat),
            ("codex-chat-t0123456789abcdef", Domain::Chat),
            (side.as_str(), Domain::SideChat),
        ];
        for (id, domain) in cases {
            assert_eq!(Domain::of(id), domain, "{id}");
            assert_eq!(crate::cli::is_cli(id), domain == Domain::Cli, "{id}");
            assert_eq!(crate::cloud::is_cloud(id), domain == Domain::Cloud, "{id}");
            assert_eq!(
                crate::desktop_chat::app_of(id).is_some(),
                domain == Domain::Chat,
                "{id}"
            );
            assert_eq!(
                crate::side_chat::is_child(id),
                domain == Domain::SideChat,
                "{id}"
            );
        }
    }

    #[test]
    fn malformed_ids_are_app_sessions() {
        for id in [
            "",
            "cloud:",
            "cloud:claude:",
            "cloud:claude:has space",
            "cloud:nobody-x:1",
            "claude-chat-",
            "btw:not-a-uuid:00",
            "orca-ide:1:2",
            "chatgpt-chat-new",
        ] {
            assert_eq!(Domain::of(id), Domain::App, "{id:?}");
        }
    }

    #[test]
    fn parts_are_the_ids_own_text() {
        assert_eq!(
            SessionRef::parse("cloud:claude:session_1"),
            SessionRef::Cloud {
                provider: crate::claude::PROVIDER,
                remote: "session_1"
            }
        );
        assert_eq!(
            SessionRef::parse("orca:00ff:0a0b"),
            SessionRef::Cli {
                namespace: "orca",
                rest: "00ff:0a0b"
            }
        );
        assert_eq!(
            SessionRef::parse("codex-chat-new"),
            SessionRef::Chat {
                app: ChatApp::ChatGpt,
                key: "new"
            }
        );
    }
}
