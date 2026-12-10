//! Creating an Orca chat from a remote request: which workspace, which
//! agent, and what the launch answered. Pure readings of RPC results; the
//! requests themselves are [`super::rpc::Request`]s.
//!
//! The creation request names a directory and no agent. The directory must
//! already be an Orca workspace. The agent is the one Orca itself would
//! start for a new chat with no agent chosen: the owner's saved default, or
//! the first installed agent in Orca's catalog order.
//!
//! Every shape read here comes from Orca 1.4.278's installed code. None has
//! been checked against a running instance (ADR 0340, "To confirm on a
//! running instance"), so each reader refuses what it does not recognise
//! instead of guessing.

use serde_json::Value;

use crate::Error;

/// Orca's fallback order when no default is saved, as its catalog lists it.
const AUTO_PICK_ORDER: [&str; 44] = [
    "claude",
    "claude-agent-teams",
    "openclaude",
    "codex",
    "grok",
    "copilot",
    "opencode2",
    "opencode",
    "mimo-code",
    "ante",
    "trae",
    "muse",
    "dsh",
    "qoder",
    "qoder-cn",
    "zcode",
    "pi",
    "omp",
    "prime-agent",
    "antigravity",
    "aider",
    "goose",
    "amp",
    "kilo",
    "kiro",
    "crush",
    "aug",
    "autohand",
    "cline",
    "codebuff",
    "freebuff",
    "command-code",
    "continue",
    "cursor",
    "droid",
    "kimi",
    "mistral-vibe",
    "qwen-code",
    "rovo",
    "hermes",
    "devin",
    "openclaw",
    "codebuddy",
    "jcode",
];

/// The workspace a `worktree.show` result names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    pub id: String,
    /// The execution host Orca runs the workspace on, when it says.
    pub host: Option<String>,
}

/// Reads a `worktree.show` result.
pub fn workspace(result: &Value) -> Result<Workspace, Error> {
    let worktree = &result["worktree"];
    let id = worktree["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| {
            Error::Invalid(crate::display!(
                agent_errors::ORCA_NAMED_NO_WORKSPACE_DIRECTORY
            ))
        })?;
    Ok(Workspace {
        id: id.to_owned(),
        host: worktree["hostId"]
            .as_str()
            .filter(|host| !host.is_empty())
            .map(str::to_owned),
    })
}

/// What `preflight.installedAgents` says: the agents found for a workspace
/// and the owner's launch settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Installed {
    pub agents: Vec<String>,
    /// The saved default: an agent id, `blank` for "start no agent", or
    /// nothing.
    pub preferred: Option<String>,
    /// Agents the owner turned off; Orca refuses to launch them.
    pub disabled: Vec<String>,
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Reads a `preflight.installedAgents` result.
pub fn installed(result: &Value) -> Result<Installed, Error> {
    if !result["agents"].is_array() {
        return Err(Error::Invalid(crate::display!(
            agent_errors::ORCA_LIST_INSTALLED_AGENTS_CANNOT_READ
        )));
    }
    let settings = &result["settings"];
    Ok(Installed {
        agents: strings(&result["agents"]),
        preferred: settings["defaultTuiAgent"].as_str().map(str::to_owned),
        disabled: strings(&settings["disabledTuiAgents"]),
    })
}

/// An agent a chat can be started under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offered {
    pub id: String,
    /// What a creation that names no agent starts.
    pub default: bool,
}

impl Installed {
    /// The agents a creation may name, as Orca listed them: installed and
    /// not turned off. None is the default where a creation that names no
    /// agent would be refused.
    pub fn offered(&self) -> Vec<Offered> {
        let default = self.default_agent().ok();
        let mut offered: Vec<Offered> = Vec::new();
        for agent in self.agents.iter().filter(|agent| self.usable(agent)) {
            if !offered.iter().any(|known| known.id == *agent) {
                offered.push(Offered {
                    id: agent.clone(),
                    default: default == Some(agent.as_str()),
                });
            }
        }
        offered
    }

    /// The agent a creation starts: the one it names, which must be
    /// installed and enabled, or Orca's default when it names none.
    /// Another agent is never started in place of the one asked for.
    pub fn chosen(&self, agent: Option<&str>) -> Result<&str, Error> {
        let Some(agent) = agent else {
            return self.default_agent();
        };
        self.agents
            .iter()
            .find(|found| *found == agent && self.usable(agent))
            .map(String::as_str)
            .ok_or_else(|| {
                Error::Unavailable(crate::display!(
                    agent_errors::ORCA_DOES_NOT_OFFER_AGENT_WORKSPACE
                ))
            })
    }

    fn usable(&self, agent: &str) -> bool {
        self.agents.iter().any(|found| found == agent)
            && !self.disabled.iter().any(|off| off == agent)
    }

    /// The agent Orca would start with none chosen. A saved default that is
    /// installed and enabled wins; otherwise the first installed, enabled
    /// agent in Orca's catalog order. The owner's "start no agent" setting
    /// and a Mac with no usable agent are refusals: Muster does not choose
    /// an agent Orca would not.
    pub fn default_agent(&self) -> Result<&str, Error> {
        if self.preferred.as_deref() == Some("blank") {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::ORCA_SET_START_NEW_WORKSPACES_WITHOUT
            )));
        }
        if let Some(preferred) = self.preferred.as_deref().filter(|id| self.usable(id)) {
            return Ok(preferred);
        }
        AUTO_PICK_ORDER
            .into_iter()
            .find(|agent| self.usable(agent))
            .ok_or_else(|| {
                Error::Unavailable(crate::display!(
                    agent_errors::ORCA_FOUND_NO_INSTALLED_AGENT_START
                ))
            })
    }
}

/// What became of the first message of a launch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FirstMessage {
    /// In the chat's journal, under this message id.
    Journaled(String),
    /// Orca says it was not delivered: the chat exists and is empty.
    NotDelivered,
    /// Orca stopped while delivering it, or reported a state this build
    /// does not know. The chat exists; whether the message is in it is
    /// answered by reading its journal, never by sending again.
    Unconfirmed,
}

/// A chat Orca created.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launched {
    pub session_id: String,
    pub workspace_id: String,
    pub first_message: FirstMessage,
    /// Orca's own warning about the launch, for the person who asked.
    pub warning: String,
}

/// Reads an `agent.launch` or `agent.launchReplay` result. Anything but a
/// chat is an error that names what Orca did, because something was
/// created and the caller must not try again.
pub fn launched(result: &Value) -> Result<Launched, Error> {
    let outcome = &result["outcome"];
    match outcome["kind"].as_str() {
        Some("structured") => {}
        Some("terminal") => {
            return Err(Error::UnknownOutcome(crate::display!(
                agent_errors::ORCA_OPENED_TERMINAL_AGENT_INSTEAD_CHAT
            )));
        }
        _ => {
            return Err(Error::UnknownOutcome(crate::display!(
                agent_errors::ORCA_ANSWER_LAUNCH_CANNOT_READ
            )));
        }
    }
    let session_id = outcome["sessionId"]
        .as_str()
        .filter(|id| super::rpc::valid_session_id(id))
        .ok_or_else(|| {
            Error::UnknownOutcome(crate::display!(
                agent_errors::ORCA_CREATED_CHAT_WITHOUT_NAMING
            ))
        })?;
    let prompt = &result["prompt"];
    let first_message = match (prompt["outcome"].as_str(), prompt["messageId"].as_str()) {
        (Some("journaled"), Some(id)) if !id.is_empty() => FirstMessage::Journaled(id.to_owned()),
        (Some("not-delivered"), _) => FirstMessage::NotDelivered,
        _ => FirstMessage::Unconfirmed,
    };
    Ok(Launched {
        session_id: session_id.to_owned(),
        workspace_id: result["worktreeId"].as_str().unwrap_or_default().to_owned(),
        first_message,
        warning: crate::text::clip(result["warning"].as_str().unwrap_or_default(), 1024),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SESSION: &str = "0f3c9a52-6d0e-4f6e-9a55-3f0c1a2b3c4d";

    #[test]
    fn a_workspace_needs_an_id() {
        assert_eq!(
            workspace(&json!({"worktree": {"id": "ws-1", "hostId": "local"}})).unwrap(),
            Workspace {
                id: "ws-1".into(),
                host: Some("local".into())
            }
        );
        assert_eq!(
            workspace(&json!({"worktree": {"id": "ws-2"}}))
                .unwrap()
                .host,
            None
        );
        assert!(workspace(&json!({"worktree": null})).is_err());
        assert!(workspace(&json!({})).is_err());
    }

    fn found(agents: &[&str], preferred: Option<&str>, disabled: &[&str]) -> Installed {
        installed(&json!({"agents": agents,
            "settings": {"defaultTuiAgent": preferred, "disabledTuiAgents": disabled}}))
        .unwrap()
    }

    #[test]
    fn the_saved_default_wins_when_it_can_run() {
        assert_eq!(
            found(&["claude", "codex"], Some("codex"), &[])
                .default_agent()
                .unwrap(),
            "codex"
        );
    }

    #[test]
    fn without_a_usable_default_the_catalog_order_decides() {
        // No saved default.
        assert_eq!(
            found(&["codex", "claude"], None, &[])
                .default_agent()
                .unwrap(),
            "claude"
        );
        // The saved default is not installed.
        assert_eq!(
            found(&["codex", "aider"], Some("claude"), &[])
                .default_agent()
                .unwrap(),
            "codex"
        );
        // The saved default is turned off, and so is the first in order.
        assert_eq!(
            found(
                &["claude", "codex", "goose"],
                Some("claude"),
                &["claude", "codex"]
            )
            .default_agent()
            .unwrap(),
            "goose"
        );
        // An agent this build's order does not list is never picked by it.
        assert!(found(&["brand-new"], None, &[]).default_agent().is_err());
        // But the owner may have chosen it.
        assert_eq!(
            found(&["brand-new"], Some("brand-new"), &[])
                .default_agent()
                .unwrap(),
            "brand-new"
        );
    }

    #[test]
    fn a_named_agent_is_started_only_if_orca_offers_it() {
        let found = found(&["claude", "codex", "goose"], Some("codex"), &["goose"]);
        assert_eq!(found.chosen(None).unwrap(), "codex");
        assert_eq!(found.chosen(Some("claude")).unwrap(), "claude");
        // Turned off, not installed, and the "no agent" setting's name.
        for agent in ["goose", "aider", "blank", ""] {
            assert!(matches!(
                found.chosen(Some(agent)),
                Err(Error::Unavailable(_))
            ));
        }
        let offered: Vec<_> = found
            .offered()
            .into_iter()
            .map(|agent| (agent.id, agent.default))
            .collect();
        assert_eq!(
            offered,
            [("claude".to_owned(), false), ("codex".to_owned(), true)]
        );
    }

    #[test]
    fn an_agent_can_be_named_where_orca_starts_none_by_default() {
        let found = found(&["claude", "claude"], Some("blank"), &[]);
        assert!(found.chosen(None).is_err());
        assert_eq!(found.chosen(Some("claude")).unwrap(), "claude");
        let offered = found.offered();
        assert_eq!(offered.len(), 1);
        assert!(!offered[0].default);
    }

    #[test]
    fn no_agent_is_a_refusal_not_a_guess() {
        assert!(
            found(&["claude"], Some("blank"), &[])
                .default_agent()
                .is_err()
        );
        assert!(found(&[], None, &[]).default_agent().is_err());
        assert!(
            found(&["claude"], None, &["claude"])
                .default_agent()
                .is_err()
        );
        assert!(installed(&json!({"settings": {}})).is_err());
        // A host that sends no settings still lists its agents.
        assert_eq!(
            installed(&json!({"agents": ["codex"]}))
                .unwrap()
                .default_agent()
                .unwrap(),
            "codex"
        );
    }

    fn launch(outcome: Value, prompt: Value) -> Value {
        json!({"outcome": outcome, "worktreeId": "ws-1", "prompt": prompt,
            "receipt": {"mode": "structured", "preferred": "structured",
                "reason": "requested", "detail": ""}})
    }

    #[test]
    fn a_created_chat_names_its_session_and_first_message() {
        let chat = json!({"kind": "structured", "handle": "structworker_1", "sessionId": SESSION});
        let result = launch(
            chat.clone(),
            json!({"delivery": "submit", "outcome": "journaled", "messageId": "m-1"}),
        );
        assert_eq!(
            launched(&result).unwrap(),
            Launched {
                session_id: SESSION.into(),
                workspace_id: "ws-1".into(),
                first_message: FirstMessage::Journaled("m-1".into()),
                warning: String::new(),
            }
        );
        let undelivered = launch(
            chat.clone(),
            json!({"delivery": "submit", "outcome": "not-delivered"}),
        );
        assert_eq!(
            launched(&undelivered).unwrap().first_message,
            FirstMessage::NotDelivered
        );
        for prompt in [
            json!({"delivery": "submit", "outcome": "unconfirmed"}),
            json!({"delivery": "submit", "outcome": "journaled"}),
            json!({"delivery": "submit", "outcome": "something-new"}),
            Value::Null,
        ] {
            assert_eq!(
                launched(&launch(chat.clone(), prompt))
                    .unwrap()
                    .first_message,
                FirstMessage::Unconfirmed
            );
        }
    }

    #[test]
    fn anything_but_a_chat_is_an_unknown_outcome() {
        let terminal = launch(
            json!({"kind": "terminal", "handle": "term_1", "paneKey": "tab:1"}),
            json!({"delivery": "submit", "outcome": "handed-to-terminal"}),
        );
        assert!(matches!(launched(&terminal), Err(Error::UnknownOutcome(_))));
        let unnamed = launch(
            json!({"kind": "structured", "handle": "structworker_1"}),
            Value::Null,
        );
        assert!(matches!(launched(&unnamed), Err(Error::UnknownOutcome(_))));
        assert!(matches!(
            launched(&json!({})),
            Err(Error::UnknownOutcome(_))
        ));
    }
}
