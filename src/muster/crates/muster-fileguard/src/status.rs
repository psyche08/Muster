//! What the extension reports about itself. Produced by Shared Rust inside
//! the extension, carried as opaque bytes by the extension's XPC service and
//! the app's adapter, and read again by muster-app-core.

use serde::{Deserialize, Serialize};

use crate::engine::{Decision, MuteTarget};
use crate::rules::{DroppedRule, Operation, RuleSet};

pub const STATUS_FORMAT: &str = "muster.fileguard.status";
/// Recent deny and audit records the extension keeps in memory.
pub const MAX_EVENTS: usize = 64;

/// The extension's Endpoint Security client, as `es_new_client` left it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientState {
    #[default]
    Starting,
    Running,
    /// Full Disk Access has not been granted to the extension.
    NotPermitted,
    /// The signature lacks the Endpoint Security entitlement.
    NotEntitled,
    /// Not running as root.
    NotPrivileged,
    Failed,
}

impl ClientState {
    /// The C ABI's numbering.
    pub fn from_raw(raw: u32) -> ClientState {
        match raw {
            1 => ClientState::Running,
            2 => ClientState::NotPermitted,
            3 => ClientState::NotEntitled,
            4 => ClientState::NotPrivileged,
            5 => ClientState::Failed,
            _ => ClientState::Starting,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stats {
    pub denied: u64,
    pub audited: u64,
    /// Events answered "allow" because the kernel's deadline was too close.
    pub deadline_allows: u64,
    /// Events answered "allow" because of an internal error, and answers
    /// the kernel refused.
    pub errors: u64,
}

/// One denied or audited event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventRecord {
    pub unix_ms: u64,
    pub decision: Decision,
    pub operation: Operation,
    pub path: String,
    pub process: String,
    #[serde(default)]
    pub signing_id: String,
    #[serde(default)]
    pub team_id: String,
    #[serde(default)]
    pub pid: i32,
    pub rule: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionStatus {
    pub format: String,
    pub client: ClientState,
    #[serde(default)]
    pub client_detail: String,
    /// The active, stored rule set.
    pub rules: RuleSet,
    /// Why the stored set could not be read; the extension then enforces
    /// nothing until a valid set is applied.
    #[serde(default)]
    pub load_error: String,
    #[serde(default)]
    pub stats: Stats,
    /// Oldest first. Only for an account that may manage the rules.
    #[serde(default)]
    pub events: Vec<EventRecord>,
    /// The asking account may manage the rules ([`crate::Caller`]): replace
    /// them, or, while a profile forces them, draft the next profile.
    #[serde(default)]
    pub editable: bool,
    /// A configuration profile forces the rules in force
    /// ([`crate::POLICY_DOMAIN`]) and nobody can replace them from the app:
    /// it carries them itself (a profile of an earlier build), or names a
    /// policy file other than the extension's own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub managed: bool,
    /// The policy file a configuration profile names
    /// ([`crate::POLICY_FILE_KEY`]), which the rules in force come from.
    /// While it is the extension's own ([`crate::POLICY_FILE`]) and
    /// `managed` is false, the app's applies are written to it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub policy_file: String,
    /// Why the policy a profile forces is not in force; the rules shown
    /// are the ones that stayed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub policy_error: String,
    /// The account that manages the rules, when one does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<u32>,
    /// The rules changed but the kernel's cache of earlier answers has not
    /// been cleared yet (Endpoint Security throttles clearing); the
    /// extension keeps retrying and caches nothing new meanwhile.
    #[serde(default)]
    pub cache_pending: bool,
    /// A process whose root directory is a block rule's path, inside it or
    /// above it, found after the rules were applied, or why the extension
    /// could not look: the mounts that process makes are not seen where
    /// they land. Empty when nothing was found. Only for an account that
    /// may manage the rules.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub roots_notice: String,
    /// The stored rules this build refuses, as they were stored and with
    /// why: left out when the set was loaded, and gone from the set the
    /// next apply stores. The others are in force. Only for an account that
    /// may manage the rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped_rules: Vec<DroppedRule>,
}

impl ExtensionStatus {
    pub fn new(client: ClientState, rules: RuleSet) -> ExtensionStatus {
        ExtensionStatus {
            format: STATUS_FORMAT.into(),
            client,
            client_detail: String::new(),
            rules,
            load_error: String::new(),
            stats: Stats::default(),
            events: Vec::new(),
            editable: false,
            managed: false,
            policy_file: String::new(),
            policy_error: String::new(),
            owner: None,
            cache_pending: false,
            roots_notice: String::new(),
            dropped_rules: Vec::new(),
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<ExtensionStatus, String> {
        let status: ExtensionStatus = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if status.format != STATUS_FORMAT {
            return Err(format!("unknown status format {:?}", status.format));
        }
        Ok(status)
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }
}

/// The extension's watch list, for its own Endpoint Security client.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetList {
    pub revision: u64,
    pub targets: Vec<MuteTarget>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_round_trips_and_names_its_format() {
        let mut status =
            ExtensionStatus::new(ClientState::NotPermitted, RuleSet::new(4, Vec::new()));
        status.events.push(EventRecord {
            unix_ms: 1_700_000_000_000,
            decision: Decision::Deny,
            operation: Operation::Delete,
            path: "/Users/example/Contracts/a.pdf".into(),
            process: "/bin/rm".into(),
            signing_id: "com.apple.rm".into(),
            team_id: String::new(),
            pid: 4242,
            rule: "r1".into(),
        });
        let bytes = status.to_json();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains("\"client\":\"not_permitted\""));
        assert!(text.contains("\"decision\":\"deny\""));
        assert_eq!(ExtensionStatus::parse(&bytes).unwrap(), status);
        assert!(ExtensionStatus::parse(b"{}").is_err());
        let mut other = status;
        other.format = "x".into();
        assert!(ExtensionStatus::parse(&other.to_json()).is_err());
    }

    #[test]
    fn client_states_follow_the_c_numbering() {
        let states: Vec<_> = (0..7).map(ClientState::from_raw).collect();
        assert_eq!(
            states,
            [
                ClientState::Starting,
                ClientState::Running,
                ClientState::NotPermitted,
                ClientState::NotEntitled,
                ClientState::NotPrivileged,
                ClientState::Failed,
                ClientState::Starting,
            ]
        );
    }
}
