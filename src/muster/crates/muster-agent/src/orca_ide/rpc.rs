//! Orca's runtime RPC, the control route of ADR 0011: one JSON line per
//! request and one per reply over the Unix socket the running app names in
//! `orca-runtime.json`.
//!
//! Three rules hold for every request this module can send:
//!
//! - **Off by default.** [`Config::enabled`] is the route's one switch.
//!   While it is off nothing here reads the runtime file, so the app's
//!   local credential is never touched; the store readers do not depend on
//!   it.
//! - **Allowlist.** Only a [`Method`] can be sent, and a [`Request`] is
//!   built only by the constructors below. There is no way to send a method
//!   name that arrived from a peer.
//! - **Verified instance.** A request is written only after the socket's
//!   peer is the process the runtime file names and that process is the
//!   signed Orca app; a reply counts only when it carries the same runtime
//!   id. The checks that need the operating system are asked of the
//!   daemon's [`crate::app_link::Host`]; nothing here calls a system API
//!   for them.
//!
//! A mutation carries Orca's envelope: an operation id, and a fingerprint
//! of the request that Orca recomputes and compares. Orca's command ledger
//! answers a repeated operation id with the first result, so a caller that
//! lost a reply repeats the same [`Request`], never a new one.

// The transport is a Unix socket; elsewhere the route reports itself
// unavailable and the code that frames a request has no caller.
#![cfg_attr(not(unix), allow(dead_code))]

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::Error;
use crate::app_link::Host as AppHost;
use crate::controller::ProcessIdentity;

/// The file in Orca's data directory that names the running instance.
pub const RUNTIME_FILE: &str = "orca-runtime.json";

/// Orca refuses a request line longer than this, newline included.
pub const MAX_REQUEST: usize = 1024 * 1024;
const MAX_REPLY: u64 = 16 * 1024 * 1024;
/// The most keepalive lines one call waits through.
const MAX_KEEPALIVES: usize = 512;
const MAX_RUNTIME_FILE: u64 = 64 * 1024;

/// The protocol version this client speaks, and the server versions it was
/// verified against (Orca 1.4.278 reports 3).
pub const CLIENT_PROTOCOL: i64 = 3;
pub const MIN_SERVER_PROTOCOL: i64 = 2;
pub const MAX_SERVER_PROTOCOL: i64 = 3;

/// The longest prompt Orca accepts.
pub const MAX_PROMPT: usize = 256 * 1024;

const STRUCTURED: &str = "agent-session.structured.v1";
/// A host that keeps receipts of keyed terminal prompts (ADR 0011).
pub const TERMINAL_PROMPT_DELIVERY: &str = "terminal.prompt-delivery.v1";
/// A host that names the agent an Orca pane runs.
pub const TERMINAL_AGENT_ID: &str = "terminal.agent-id.v1";
/// A host that refuses a replay-only retry it has no receipt for, instead
/// of running it as a first request. Without it a lookup is not asked.
pub const REPLAY_ONLY_RETRY: &str = "orchestration.replay-only-retry.v1";
/// The contract version that admits a request only as the replay of an
/// existing receipt.
const REPLAY_ONLY_CONTRACT: i64 = 2;
/// The client Muster names itself as in a terminal prompt.
pub const CLIENT_ID: &str = "muster";
/// The longest wait for a turn Orca accepts on a prompt.
const MAX_SUBMIT_WAIT_MS: u128 = 3_600_000;
/// A host that advertises this takes a repeatable launch only as
/// `agent.launchReplay`.
pub const LAUNCH_REPLAY_REQUIRED: &str = "agent.launch.replay-required.v1";
const LAUNCH: [&str; 4] = [
    "agent.launch.v2",
    "agent.launch.replay.v1",
    "agent.launch.surface.v1",
    "agent.launch.local-presentation.v1",
];
const LAUNCH_REPLAY: [&str; 4] = [
    "agent.launch.v2",
    LAUNCH_REPLAY_REQUIRED,
    "agent.launch.surface.v1",
    "agent.launch.local-presentation.v1",
];

// ---------------------------------------------------------------------------
// Canonical JSON and the payload fingerprint

fn write_canonical(value: &Value, out: &mut String) -> Result<(), Error> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => {
            // Orca prints numbers as JavaScript does. Integers agree with
            // that; a float might not, and no request here needs one.
            if !(number.is_i64() || number.is_u64()) {
                return Err(Error::Invalid(crate::display!(
                    agent_errors::REQUEST_FIELD_HOLDS_NON_INTEGER_NUMBER
                )));
            }
            out.push_str(&number.to_string());
        }
        Value::String(text) => out.push_str(
            &serde_json::to_string(text)
                .map_err(|error| Error::Invalid(error.to_string().into()))?,
        ),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out)?;
            }
            out.push(']');
        }
        Value::Object(fields) => {
            // JavaScript compares strings by UTF-16 code unit, which is not
            // byte order above the Basic Multilingual Plane.
            let mut keys: Vec<&String> = fields.keys().collect();
            keys.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(
                    &serde_json::to_string(key)
                        .map_err(|error| Error::Invalid(error.to_string().into()))?,
                );
                out.push(':');
                write_canonical(&fields[key], out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

/// Orca's canonical JSON: keys sorted, no whitespace. Byte for byte what the
/// host hashes.
pub fn canonical(value: &Value) -> Result<String, Error> {
    let mut out = String::new();
    write_canonical(value, &mut out)?;
    Ok(out)
}

/// SHA-256, in lowercase hex, of the canonical `{method, sessionId, fields}`.
pub fn fingerprint(method: &str, session: &str, fields: &Value) -> Result<String, Error> {
    let text = canonical(&json!({"method": method, "sessionId": session, "fields": fields}))?;
    Ok(hex::encode(Sha256::digest(text.as_bytes())))
}

// ---------------------------------------------------------------------------
// Identifiers

/// Orca's operation id: thirteen digits of Unix milliseconds, a dash, and
/// thirty-two hex digits. Orca refuses one more than five minutes ahead of
/// its clock or more than a day old.
pub fn operation_id(now_ms: u64, entropy: [u8; 16]) -> Result<String, Error> {
    let id = format!("{now_ms}-{}", hex::encode(entropy));
    if valid_operation_id(&id) {
        Ok(id)
    } else {
        Err(Error::Invalid(crate::display!(
            agent_errors::CLOCK_CANNOT_FORM_OPERATION_ID
        )))
    }
}

pub fn valid_operation_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 46
        && bytes[..13].iter().all(u8::is_ascii_digit)
        && bytes[13] == b'-'
        && bytes[14..]
            .iter()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
}

/// A session id Orca's own grammar accepts.
pub fn valid_session_id(id: &str) -> bool {
    (8..=128).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn bounded<'a>(what: &str, value: &'a str, max: usize) -> Result<&'a str, Error> {
    if value.is_empty() || value.len() > max {
        Err(Error::Invalid(crate::display!(
            agent_errors::INVALID_VALUE,
            what = what
        )))
    } else {
        Ok(value)
    }
}

fn request_id() -> String {
    let mut bytes: [u8; 16] = rand::random();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = hex::encode(bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

// ---------------------------------------------------------------------------
// The method allowlist

/// Every method this build may send.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Method {
    StatusGet,
    AgentList,
    AgentShow,
    AgentRead,
    Agents,
    History,
    Item,
    Options,
    SendRecorded,
    Send,
    Cancel,
    RespondToApproval,
    RespondToQuestion,
    QueuedMessageSend,
    QueuedMessageDelete,
    QueuedMessagesResume,
    SetOption,
    Rename,
    Close,
    WorktreeShow,
    InstalledAgents,
    Launch,
    LaunchReplay,
    TerminalResolvePane,
    TerminalAgentId,
    TerminalAgentStatus,
    TerminalSend,
    /// `terminal.send` admitted only as the replay of a receipt Orca
    /// already holds: on a host that enforces that fence it cannot type
    /// anything.
    TerminalSendReplay,
}

impl Method {
    pub const ALL: [Method; 28] = [
        Method::StatusGet,
        Method::AgentList,
        Method::AgentShow,
        Method::AgentRead,
        Method::Agents,
        Method::History,
        Method::Item,
        Method::Options,
        Method::SendRecorded,
        Method::Send,
        Method::Cancel,
        Method::RespondToApproval,
        Method::RespondToQuestion,
        Method::QueuedMessageSend,
        Method::QueuedMessageDelete,
        Method::QueuedMessagesResume,
        Method::SetOption,
        Method::Rename,
        Method::Close,
        Method::WorktreeShow,
        Method::InstalledAgents,
        Method::Launch,
        Method::LaunchReplay,
        Method::TerminalResolvePane,
        Method::TerminalAgentId,
        Method::TerminalAgentStatus,
        Method::TerminalSend,
        Method::TerminalSendReplay,
    ];

    /// The method name on the wire.
    pub const fn wire(self) -> &'static str {
        match self {
            Method::StatusGet => "status.get",
            Method::AgentList => "agent.list",
            Method::AgentShow => "agent.show",
            Method::AgentRead => "agent.read",
            Method::Agents => "agentSession.agents",
            Method::History => "agentSession.history",
            Method::Item => "agentSession.item",
            Method::Options => "agentSession.options",
            Method::SendRecorded => "agentSession.sendRecorded",
            Method::Send => "agentSession.send",
            Method::Cancel => "agentSession.cancel",
            Method::RespondToApproval => "agentSession.respondToApproval",
            Method::RespondToQuestion => "agentSession.respondToQuestion",
            Method::QueuedMessageSend => "agentSession.queuedMessageSend",
            Method::QueuedMessageDelete => "agentSession.queuedMessageDelete",
            Method::QueuedMessagesResume => "agentSession.queuedMessagesResume",
            Method::SetOption => "agentSession.setOption",
            Method::Rename => "agentSession.rename",
            Method::Close => "agentSession.close",
            Method::WorktreeShow => "worktree.show",
            Method::InstalledAgents => "preflight.installedAgents",
            Method::Launch => "agent.launch",
            Method::LaunchReplay => "agent.launchReplay",
            Method::TerminalResolvePane => "terminal.resolvePane",
            Method::TerminalAgentId => "terminal.agentId",
            Method::TerminalAgentStatus => "terminal.agentStatus",
            Method::TerminalSend | Method::TerminalSendReplay => "terminal.send",
        }
    }

    /// The method string inside the fingerprint, which for the two answers
    /// is not the wire name.
    const fn fingerprinted(self) -> &'static str {
        match self {
            Method::RespondToApproval => "agentSession.respondTo:approval",
            Method::RespondToQuestion => "agentSession.respondTo:question",
            other => other.wire(),
        }
    }

    /// Whether the method changes anything in Orca. A changing method is
    /// never retried under a new operation id.
    pub const fn changes(self) -> bool {
        !matches!(
            self,
            Method::StatusGet
                | Method::AgentList
                | Method::AgentShow
                | Method::AgentRead
                | Method::Agents
                | Method::History
                | Method::Item
                | Method::Options
                | Method::SendRecorded
                | Method::WorktreeShow
                | Method::InstalledAgents
                | Method::TerminalResolvePane
                | Method::TerminalAgentId
                | Method::TerminalAgentStatus
                | Method::TerminalSendReplay
        )
    }

    /// The capability strings the host must advertise for this method.
    const fn requires(self) -> &'static [&'static str] {
        match self {
            Method::StatusGet
            | Method::AgentList
            | Method::AgentShow
            | Method::AgentRead
            | Method::WorktreeShow
            | Method::InstalledAgents
            | Method::TerminalResolvePane
            | Method::TerminalAgentStatus => &[],
            Method::TerminalAgentId => &[TERMINAL_AGENT_ID],
            // Without it a keyed prompt is typed as raw input, with no
            // receipt and no replay (ADR 0011).
            Method::TerminalSend => &[TERMINAL_PROMPT_DELIVERY],
            // Without the fence a replay of a key Orca never saw would be
            // run as a first send.
            Method::TerminalSendReplay => &[TERMINAL_PROMPT_DELIVERY, REPLAY_ONLY_RETRY],
            // The launch must be a chat, must stay in the background, and
            // must be repeatable under its operation id; a host that does
            // not read those three fields would ignore them silently.
            Method::Launch => &LAUNCH,
            Method::LaunchReplay => &LAUNCH_REPLAY,
            Method::Agents => &[STRUCTURED, "agent-session.structured.registered-agents.v1"],
            Method::SendRecorded => &[STRUCTURED, "agent-session.send-recorded.v1"],
            Method::Item => &[STRUCTURED, "agent-session.item-detail.v1"],
            Method::RespondToQuestion => &[STRUCTURED, "agent-session.question-answers.v1"],
            Method::QueuedMessageSend
            | Method::QueuedMessageDelete
            | Method::QueuedMessagesResume => &[STRUCTURED, "agent-session.queued-messages.v2"],
            Method::Rename => &[STRUCTURED, "agent-session.structured.rename.v1"],
            Method::History
            | Method::Options
            | Method::Send
            | Method::Cancel
            | Method::RespondToApproval
            | Method::SetOption
            | Method::Close => &[STRUCTURED],
        }
    }
}

// ---------------------------------------------------------------------------
// Requests

/// One answer to one question of a question item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub question_id: String,
    pub option_ids: Vec<String>,
    /// Free text, when the question allows it.
    pub other: Option<String>,
}

/// A request this build may send. Built only by the constructors here.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    method: Method,
    params: Value,
    /// Fields of the request line beside `params`: a keyed terminal
    /// prompt's `orchestrationRequestId` and contract version.
    frame: Map<String, Value>,
}

fn session_params(session: &str) -> Result<Map<String, Value>, Error> {
    if !valid_session_id(session) {
        return Err(Error::Invalid(crate::display!(
            agent_errors::INVALID_ORCA_SESSION_ID
        )));
    }
    let mut params = Map::new();
    params.insert("sessionId".into(), json!(session));
    Ok(params)
}

impl Request {
    pub fn method(&self) -> Method {
        self.method
    }

    pub fn params(&self) -> &Value {
        &self.params
    }

    /// The operation id of a changing request.
    pub fn operation(&self) -> Option<&str> {
        self.params["envelope"]["clientOperationId"].as_str()
    }

    fn read(method: Method, params: Map<String, Value>) -> Self {
        Self {
            method,
            params: Value::Object(params),
            frame: Map::new(),
        }
    }

    /// A changing request: `fields` plus the envelope that binds them to
    /// the session and the operation.
    fn change(
        method: Method,
        session: &str,
        operation: &str,
        fields: Map<String, Value>,
    ) -> Result<Self, Error> {
        if !valid_session_id(session) {
            return Err(Error::Invalid(crate::display!(
                agent_errors::INVALID_ORCA_SESSION_ID
            )));
        }
        // A group room is not an agent session; Orca refuses it as well.
        if session.starts_with("bot-group-") {
            return Err(Error::Invalid(crate::display!(
                agent_errors::ORCA_GROUP_ROOM_TAKES_NO_REQUESTS
            )));
        }
        if !valid_operation_id(operation) {
            return Err(Error::Invalid(crate::display!(
                agent_errors::INVALID_ORCA_OPERATION_ID
            )));
        }
        let fields = Value::Object(fields);
        let digest = fingerprint(method.fingerprinted(), session, &fields)?;
        let Value::Object(mut params) = fields else {
            unreachable!("fields was built as an object");
        };
        params.insert(
            "envelope".into(),
            json!({
                "sessionId": session,
                "clientOperationId": operation,
                "expectedRuntimeFence": null,
                "payloadFingerprint": digest,
            }),
        );
        Ok(Self {
            method,
            params: Value::Object(params),
            frame: Map::new(),
        })
    }

    pub fn status() -> Self {
        Self {
            method: Method::StatusGet,
            params: Value::Null,
            frame: Map::new(),
        }
    }

    /// The open agents; `worktree` narrows to one workspace.
    pub fn agent_list(worktree: Option<&str>) -> Result<Self, Error> {
        let mut params = Map::new();
        if let Some(worktree) = worktree {
            params.insert(
                "worktreeId".into(),
                json!(bounded("worktree", worktree, 4096)?),
            );
        }
        Ok(Self::read(Method::AgentList, params))
    }

    fn agent_address(method: Method, session: &str) -> Result<Map<String, Value>, Error> {
        debug_assert!(matches!(method, Method::AgentShow | Method::AgentRead));
        if !valid_session_id(session) {
            return Err(Error::Invalid(crate::display!(
                agent_errors::INVALID_ORCA_SESSION_ID
            )));
        }
        let mut params = Map::new();
        params.insert("id".into(), json!(format!("orca_session_id:{session}")));
        Ok(params)
    }

    pub fn agent_show(session: &str) -> Result<Self, Error> {
        Ok(Self::read(
            Method::AgentShow,
            Self::agent_address(Method::AgentShow, session)?,
        ))
    }

    /// The last `limit` entries (1 to 100) of an agent's transcript.
    pub fn agent_read(session: &str, limit: u32) -> Result<Self, Error> {
        let mut params = Self::agent_address(Method::AgentRead, session)?;
        params.insert("limit".into(), json!(limit.clamp(1, 100)));
        Ok(Self::read(Method::AgentRead, params))
    }

    /// The chat-capable agents and what each can do.
    pub fn agents() -> Self {
        Self::read(Method::Agents, Map::new())
    }

    /// The newest `limit` items (1 to 200) of a chat.
    pub fn history_tail(session: &str, limit: u32) -> Result<Self, Error> {
        let mut params = session_params(session)?;
        params.insert("direction".into(), json!("tail"));
        params.insert("limit".into(), json!(limit.clamp(1, 200)));
        Ok(Self::read(Method::History, params))
    }

    pub fn history_before(session: &str, cursor: &Value) -> Result<Self, Error> {
        let mut params = session_params(session)?;
        if cursor["epoch"]
            .as_str()
            .is_none_or(|v| v.is_empty() || v.len() > 512)
            || cursor["sequence"].as_u64().is_none()
            || cursor.to_string().len() > 2048
        {
            return Err(Error::Invalid(crate::display!(
                agent_errors::INVALID_ORCA_SESSION_ID
            )));
        }
        params.insert("direction".into(), json!("before"));
        params.insert("cursor".into(), cursor.clone());
        params.insert("limit".into(), json!(200));
        Ok(Self::read(Method::History, params))
    }

    /// Up to `limit` items after the cursor of an earlier page.
    pub fn history_after(
        session: &str,
        epoch: &str,
        sequence: u64,
        limit: u32,
    ) -> Result<Self, Error> {
        let mut params = session_params(session)?;
        params.insert("direction".into(), json!("after"));
        params.insert(
            "cursor".into(),
            json!({"epoch": bounded("epoch", epoch, 512)?, "sequence": sequence}),
        );
        params.insert("limit".into(), json!(limit.clamp(1, 200)));
        Ok(Self::read(Method::History, params))
    }

    /// One item in full.
    pub fn item(session: &str, item: &str) -> Result<Self, Error> {
        let mut params = session_params(session)?;
        params.insert("itemId".into(), json!(bounded("item id", item, 4096)?));
        Ok(Self::read(Method::Item, params))
    }

    pub fn options(session: &str) -> Result<Self, Error> {
        Ok(Self::read(Method::Options, session_params(session)?))
    }

    /// Whether Orca journaled the message an earlier [`Request::send`]
    /// carried under `operation`.
    pub fn send_recorded(session: &str, operation: &str) -> Result<Self, Error> {
        if !valid_operation_id(operation) {
            return Err(Error::Invalid(crate::display!(
                agent_errors::INVALID_ORCA_OPERATION_ID
            )));
        }
        let mut params = session_params(session)?;
        params.insert("clientMessageId".into(), json!(operation));
        Ok(Self::read(Method::SendRecorded, params))
    }

    /// Sends a text message. With `queue`, a message that arrives during a
    /// turn waits in Orca's queue; without it, it steers the running turn.
    /// The operation id is also the message's id in Orca's journal.
    pub fn send(session: &str, operation: &str, text: &str, queue: bool) -> Result<Self, Error> {
        if text.trim().is_empty() || text.len() > MAX_PROMPT {
            return Err(Error::Invalid(crate::display!(
                agent_errors::ORCA_MESSAGE_MUST_HOLD_TEXT_AT
            )));
        }
        let mut fields = Map::new();
        fields.insert(
            "body".into(),
            json!({"kind": "message", "role": "user",
                "blocks": [{"type": "text", "text": text}]}),
        );
        if queue {
            fields.insert("delivery".into(), json!("queue-if-active"));
        }
        Self::change(Method::Send, session, operation, fields)
    }

    /// Stops the named turn. Orca does not stop a turn that is not the one
    /// named, so an interrupt aimed at an old turn cannot hit a new one.
    pub fn cancel(session: &str, operation: &str, turn: &str) -> Result<Self, Error> {
        let mut fields = Map::new();
        fields.insert("turnId".into(), json!(bounded("turn id", turn, 4096)?));
        Self::change(Method::Cancel, session, operation, fields)
    }

    fn answer_fields(item: &str, revision: u64) -> Result<Map<String, Value>, Error> {
        if revision == 0 {
            return Err(Error::Invalid(crate::display!(
                agent_errors::ANSWER_NAMES_POSITIVE_REVISION
            )));
        }
        let mut fields = Map::new();
        fields.insert("itemId".into(), json!(bounded("item id", item, 4096)?));
        fields.insert("expectedRevision".into(), json!(revision));
        Ok(fields)
    }

    /// Chooses one of the options an approval item lists. The caller has
    /// checked that `option` is one of them.
    pub fn respond_to_approval(
        session: &str,
        operation: &str,
        item: &str,
        revision: u64,
        option: &str,
    ) -> Result<Self, Error> {
        let mut fields = Self::answer_fields(item, revision)?;
        fields.insert(
            "optionId".into(),
            json!(bounded("option id", option, 1024)?),
        );
        Self::change(Method::RespondToApproval, session, operation, fields)
    }

    /// Answers a question item: one to four answers, each naming its
    /// question.
    pub fn respond_to_question(
        session: &str,
        operation: &str,
        item: &str,
        revision: u64,
        answers: &[Answer],
    ) -> Result<Self, Error> {
        if answers.is_empty() || answers.len() > 4 {
            return Err(Error::Invalid(crate::display!(
                agent_errors::ORCA_QUESTION_TAKES_ONE_FOUR_ANSWERS
            )));
        }
        let mut list = Vec::new();
        for answer in answers {
            if answer.option_ids.len() > 64 {
                return Err(Error::Invalid(crate::display!(
                    agent_errors::TOO_MANY_OPTIONS_ONE_ANSWER
                )));
            }
            let mut entry = Map::new();
            entry.insert(
                "questionId".into(),
                json!(bounded("question id", &answer.question_id, 1024)?),
            );
            let mut ids = Vec::new();
            for id in &answer.option_ids {
                ids.push(json!(bounded("option id", id, 1024)?));
            }
            entry.insert("optionIds".into(), Value::Array(ids));
            if let Some(other) = &answer.other {
                if other.len() > 64 * 1024 {
                    return Err(Error::Invalid(crate::display!(
                        agent_errors::ANSWER_TEXT_TOO_LONG
                    )));
                }
                entry.insert("other".into(), json!(other));
            }
            list.push(Value::Object(entry));
        }
        let mut fields = Self::answer_fields(item, revision)?;
        fields.insert("answers".into(), Value::Array(list));
        Self::change(Method::RespondToQuestion, session, operation, fields)
    }

    fn queued(
        method: Method,
        session: &str,
        operation: &str,
        message: &str,
    ) -> Result<Self, Error> {
        let mut fields = Map::new();
        fields.insert(
            "messageId".into(),
            json!(bounded("queued message id", message, 4096)?),
        );
        Self::change(method, session, operation, fields)
    }

    /// Sends a queued message now.
    pub fn queued_message_send(
        session: &str,
        operation: &str,
        message: &str,
    ) -> Result<Self, Error> {
        Self::queued(Method::QueuedMessageSend, session, operation, message)
    }

    /// Removes a queued message.
    pub fn queued_message_delete(
        session: &str,
        operation: &str,
        message: &str,
    ) -> Result<Self, Error> {
        Self::queued(Method::QueuedMessageDelete, session, operation, message)
    }

    /// Lets a paused queue run again.
    pub fn queued_messages_resume(session: &str, operation: &str) -> Result<Self, Error> {
        Self::change(Method::QueuedMessagesResume, session, operation, Map::new())
    }

    /// Sets one session option. The keys and values come from an
    /// [`Request::options`] reply, never from a fixed list here.
    pub fn set_option(
        session: &str,
        operation: &str,
        key: &str,
        value: &str,
    ) -> Result<Self, Error> {
        let mut fields = Map::new();
        fields.insert("key".into(), json!(bounded("option key", key, 512)?));
        fields.insert("value".into(), json!(bounded("option value", value, 512)?));
        Self::change(Method::SetOption, session, operation, fields)
    }

    /// Renames a chat. Orca takes no envelope here: the request is its own
    /// outcome, and repeating it changes nothing.
    pub fn rename(session: &str, name: &str) -> Result<Self, Error> {
        let mut params = session_params(session)?;
        params.insert("name".into(), json!(bounded("name", name.trim(), 4096)?));
        Ok(Self::read(Method::Rename, params))
    }

    /// Stops a chat's runtime; its record and journal stay.
    pub fn close(session: &str) -> Result<Self, Error> {
        Ok(Self::read(Method::Close, session_params(session)?))
    }

    // The three requests below serve session creation. Their parameters
    // are Orca 1.4.278's own schemas, read from the installed app; none has
    // been sent to a running instance yet (ADR 0011, "To confirm on a
    // running instance").

    /// The Orca workspace at `directory`, a folder workspace included.
    pub fn worktree_show(directory: &str) -> Result<Self, Error> {
        if !directory.starts_with('/')
            || directory.len() > 4096
            || directory.chars().any(char::is_control)
        {
            return Err(Error::Invalid(crate::display!(
                agent_errors::ORCA_WORKSPACE_NAMED_ABSOLUTE_DIRECTORY
            )));
        }
        let mut params = Map::new();
        params.insert("worktree".into(), json!(format!("path:{directory}")));
        params.insert("matchFolderWorkspaces".into(), json!(true));
        Ok(Self::read(Method::WorktreeShow, params))
    }

    /// The agents installed for a workspace, with Orca's launch settings.
    pub fn installed_agents(worktree: &str, host: Option<&str>) -> Result<Self, Error> {
        let mut params = Map::new();
        params.insert(
            "worktreeId".into(),
            json!(bounded("worktree", worktree, 4096)?),
        );
        if let Some(host) = host {
            params.insert(
                "worktreeHostId".into(),
                json!(bounded("worktree host", host, 4096)?),
            );
        }
        Ok(Self::read(Method::InstalledAgents, params))
    }

    /// Starts a chat of `agent` in an existing workspace with `prompt` as
    /// its first message, without bringing Orca's window forward. Orca
    /// keeps one launch per operation id, so a lost reply is answered by
    /// repeating this same request. `replay` chooses the method a host
    /// that advertises [`LAUNCH_REPLAY_REQUIRED`] expects.
    pub fn launch(
        operation: &str,
        agent: &str,
        worktree: &str,
        prompt: &str,
        replay: bool,
    ) -> Result<Self, Error> {
        if !valid_operation_id(operation) {
            return Err(Error::Invalid(crate::display!(
                agent_errors::INVALID_ORCA_OPERATION_ID
            )));
        }
        if agent.is_empty()
            || agent.len() > 64
            || !agent
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return Err(Error::Invalid(crate::display!(
                agent_errors::INVALID_ORCA_AGENT_ID
            )));
        }
        if prompt.trim().is_empty() || prompt.len() > MAX_PROMPT {
            return Err(Error::Invalid(crate::display!(
                agent_errors::ORCA_MESSAGE_MUST_HOLD_TEXT_AT
            )));
        }
        let worktree = bounded("worktree", worktree, 4096)?;
        let mut params = Map::new();
        params.insert("agent".into(), json!(agent));
        params.insert("operationId".into(), json!(operation));
        params.insert(
            "target".into(),
            json!({"kind": "existing", "worktree": format!("id:{worktree}")}),
        );
        params.insert(
            "prompt".into(),
            json!({"text": prompt, "delivery": "submit"}),
        );
        params.insert("surface".into(), json!("chat"));
        params.insert("presentation".into(), json!("background"));
        Ok(Self {
            method: if replay {
                Method::LaunchReplay
            } else {
                Method::Launch
            },
            params: Value::Object(params),
            frame: Map::new(),
        })
    }

    /// The terminal that shows an Orca pane, by the pane's key: `agent.show`
    /// names a terminal agent's panes by key, and `terminal.send` takes only
    /// a terminal handle (ADR 0011).
    pub fn terminal_resolve_pane(pane: &str, worktree: &str) -> Result<Self, Error> {
        let mut params = Map::new();
        params.insert("paneKey".into(), json!(bounded("Orca pane", pane, 512)?));
        if !worktree.is_empty() {
            params.insert(
                "worktreeId".into(),
                json!(bounded("worktree", worktree, 4096)?),
            );
        }
        Ok(Self::read(Method::TerminalResolvePane, params))
    }

    /// The Orca session of the agent an Orca pane runs now.
    pub fn terminal_agent_id(pane: &str, worktree: &str) -> Result<Self, Error> {
        let mut params = Map::new();
        params.insert("paneKey".into(), json!(bounded("Orca pane", pane, 512)?));
        params.insert(
            "worktreeId".into(),
            json!(bounded("worktree", worktree, 4096)?),
        );
        Ok(Self::read(Method::TerminalAgentId, params))
    }

    /// Whether the terminal `handle` runs an agent now, and what it does.
    pub fn terminal_agent_status(handle: &str) -> Result<Self, Error> {
        if !valid_terminal_handle(handle) {
            return Err(Error::Invalid(crate::display!(
                agent_errors::INVALID_ORCA_TERMINAL_HANDLE
            )));
        }
        let mut params = Map::new();
        params.insert("terminal".into(), json!(handle));
        Ok(Self::read(Method::TerminalAgentStatus, params))
    }

    /// A prompt for the agent CLI in the Orca terminal `handle`, sent the
    /// way Orca keeps a receipt of (ADR 0011): typed and submitted as the
    /// person at the Mac would, keyed by `request` (a UUID), with Orca
    /// watching up to `wait` for the agent to start a turn. Orca answers a
    /// repeated `request` with its receipt and never types it twice;
    /// `replay` asks for that receipt only, so a lost reply can be looked
    /// up without any chance of a first send.
    pub fn terminal_prompt(
        handle: &str,
        text: &str,
        request: &str,
        wait: Duration,
        replay: bool,
    ) -> Result<Self, Error> {
        if !valid_terminal_handle(handle) {
            return Err(Error::Invalid(crate::display!(
                agent_errors::INVALID_ORCA_TERMINAL_HANDLE
            )));
        }
        if text.trim().is_empty() || text.len() > MAX_PROMPT {
            return Err(Error::Invalid(crate::display!(
                agent_errors::PROMPT_ORCA_EMPTY_LONGER_THAN_ORCA
            )));
        }
        if !crate::viewer::is_uuid(request) {
            return Err(Error::Invalid(crate::display!(
                agent_errors::INVALID_ORCA_REQUEST_ID
            )));
        }
        let mut params = Map::new();
        params.insert("terminal".into(), json!(handle));
        params.insert("text".into(), json!(text));
        params.insert("enter".into(), json!(true));
        params.insert("agentPrompt".into(), json!(true));
        // Orca keeps a receipt only for a prompt from its own desktop
        // client; the owner decided Muster sends as one (ADR 0011).
        params.insert("client".into(), json!({"id": CLIENT_ID, "type": "desktop"}));
        params.insert(
            "waitSubmitMs".into(),
            json!(wait.as_millis().min(MAX_SUBMIT_WAIT_MS) as u64),
        );
        let mut frame = Map::new();
        frame.insert("orchestrationRequestId".into(), json!(request));
        if replay {
            frame.insert(
                "orchestrationContractVersion".into(),
                json!(REPLAY_ONLY_CONTRACT),
            );
        }
        Ok(Self {
            method: if replay {
                Method::TerminalSendReplay
            } else {
                Method::TerminalSend
            },
            params: Value::Object(params),
            frame,
        })
    }

    /// The key of a keyed terminal prompt.
    pub fn request_key(&self) -> Option<&str> {
        self.frame.get("orchestrationRequestId")?.as_str()
    }
}

/// Orca's terminal handles: `term_` and a short identifier.
pub fn valid_terminal_handle(handle: &str) -> bool {
    handle.len() <= 128
        && handle.strip_prefix("term_").is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        })
}

// ---------------------------------------------------------------------------
// Frames

/// The running instance's local credential. It is held in memory for the
/// life of a [`Link`], written only into a request line, and never printed.
#[derive(Clone)]
pub struct Token(String);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(..)")
    }
}

/// One request line, newline included.
fn encode(id: &str, token: &Token, request: &Request) -> Result<Vec<u8>, Error> {
    let mut frame = Map::new();
    frame.insert("id".into(), json!(id));
    frame.insert("authToken".into(), json!(token.0));
    frame.insert("method".into(), json!(request.method.wire()));
    if !request.params.is_null() {
        frame.insert("params".into(), request.params.clone());
    }
    for (name, value) in &request.frame {
        frame.insert(name.clone(), value.clone());
    }
    let mut line = Value::Object(frame).to_string().into_bytes();
    line.push(b'\n');
    if line.len() > MAX_REQUEST {
        return Err(Error::Invalid(crate::display!(
            agent_errors::REQUEST_LARGER_THAN_ORCA_ACCEPTS
        )));
    }
    Ok(line)
}

/// Why Orca did not do what was asked.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub code: String,
    pub message: String,
    /// `details.reason`, when Orca gives one.
    pub reason: String,
    /// `details.effectsApplied`, when Orca says it: `Some(false)` is
    /// Orca's own word that the request changed nothing.
    pub effects_applied: Option<bool>,
}

/// The codes Orca answers with before the handler of a request runs, so
/// that nothing was started. From Orca 1.4.278's installed code, not
/// confirmed on a running instance (ADR 0011, section 13): the dispatcher's
/// admission (unknown method, scope, parameters, runtime fence) and the
/// admission of a mutation (the feature is off, the operation id is in use
/// or its ledger is full, the chat is unknown). A code that is not listed
/// leaves the outcome unknown.
const NOT_STARTED: [&str; 11] = [
    "method_not_found",
    "method_not_supported",
    "forbidden",
    "invalid_argument",
    "bad_request",
    "runtime_source_mismatch",
    "runtime_source_unverifiable",
    "structured_agent_session_unsupported",
    "agent_session_operation_conflict",
    "agent_session_operation_capacity",
    "agent_session_identity_required",
];

/// A code or reason as Orca writes them: a short identifier. Anything else
/// is not carried into an error text.
fn identifier(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| {
        !text.is_empty()
            && text.len() <= 96
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    })
}

impl Refusal {
    fn of(error: &Value) -> Self {
        let details = if error["details"].is_object() {
            &error["details"]
        } else {
            &error["data"]
        };
        Self {
            code: identifier(&error["code"]).unwrap_or("unknown").to_owned(),
            message: crate::text::clip(error["message"].as_str().unwrap_or_default(), 1024),
            reason: identifier(&details["reason"])
                .unwrap_or_default()
                .to_owned(),
            effects_applied: details["effectsApplied"].as_bool(),
        }
    }

    /// Orca refused before it started anything: the request changed
    /// nothing. Every other refusal of a changing request leaves its
    /// outcome unknown.
    pub fn not_started(&self) -> bool {
        self.effects_applied == Some(false)
            || NOT_STARTED.contains(&self.code.as_str())
            || (self.code == "agent_session_operation_invalid"
                && self.reason == "operationIdInvalid")
    }

    /// Someone else answered the prompt first.
    pub fn already_resolved(&self) -> bool {
        self.code == "agent_session_already_resolved"
    }

    /// The prompt changed since the revision the answer named.
    pub fn stale(&self) -> bool {
        self.code == "agent_session_item_revision_stale"
    }

    /// Orca does not know what became of the operation: the same request
    /// may be repeated, a new one may not.
    pub fn outcome_unknown(&self) -> bool {
        self.code == "agent_session_operation_unknown"
    }
}

/// One line from Orca.
#[derive(Clone, Debug, PartialEq)]
enum Frame {
    /// The request is still being worked on.
    Keepalive,
    Reply {
        id: String,
        runtime_id: Option<String>,
        result: Result<Value, Refusal>,
    },
}

fn decode(line: &[u8]) -> Result<Frame, Error> {
    let invalid = || {
        Error::Invalid(crate::display!(
            agent_errors::ORCA_SENT_REPLY_BUILD_CANNOT_READ
        ))
    };
    let value: Value = serde_json::from_slice(line).map_err(|_| invalid())?;
    if value["_keepalive"] == true {
        return Ok(Frame::Keepalive);
    }
    let id = value["id"].as_str().ok_or_else(invalid)?.to_owned();
    let runtime_id = value["_meta"]["runtimeId"].as_str().map(str::to_owned);
    let result = match value["ok"].as_bool().ok_or_else(invalid)? {
        true => Ok(value["result"].clone()),
        false => Err(Refusal::of(&value["error"])),
    };
    Ok(Frame::Reply {
        id,
        runtime_id,
        result,
    })
}

/// The outcome inside the result of an `agentSession` mutation: Orca wraps
/// it as `{ok: true, value}` or `{ok: false, refusal}`. Only those two
/// shapes are read. Anything else says nothing about what Orca did, so the
/// outcome is unknown: the wrapper is known from Orca's installed code and
/// is not confirmed on a running instance.
pub fn outcome(result: Value) -> Result<Value, CallError> {
    match result["ok"].as_bool() {
        Some(true) if result["value"].is_object() => Ok(result["value"].clone()),
        Some(false) if result["refusal"].is_object() => {
            Err(CallError::Refused(Refusal::of(&result["refusal"])))
        }
        _ => Err(CallError::Unknown(
            "Orca's result has a shape this build does not read".into(),
        )),
    }
}

// ---------------------------------------------------------------------------
// The running instance and the version gate

/// What `orca-runtime.json` says about the running instance.
#[derive(Clone, Debug)]
pub struct Runtime {
    pub runtime_id: String,
    pub pid: u32,
    /// The Unix socket, inside Orca's data directory.
    pub endpoint: PathBuf,
    token: Token,
}

impl Runtime {
    /// Parses the runtime file of the data directory `home`. A socket
    /// outside `home` is refused: the file must not be able to point this
    /// client at another program's socket.
    pub fn parse(home: &Path, bytes: &[u8]) -> Result<Self, Error> {
        let invalid =
            || Error::Unavailable(crate::display!(agent_errors::ORCA_RUNTIME_FILE_CANNOT_READ));
        let value: Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
        let runtime_id = value["runtimeId"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 512)
            .ok_or_else(invalid)?
            .to_owned();
        let pid = value["pid"]
            .as_u64()
            .and_then(|pid| u32::try_from(pid).ok())
            .filter(|pid| *pid > 1)
            .ok_or_else(invalid)?;
        let endpoint = value["transports"]
            .as_array()
            .and_then(|transports| {
                transports
                    .iter()
                    .find(|transport| transport["kind"] == "unix")
            })
            .and_then(|transport| transport["endpoint"].as_str())
            .map(PathBuf::from)
            .ok_or_else(invalid)?;
        // A plain name directly in the data directory: `<home>/..` has the
        // right parent and is not one.
        let plain = endpoint
            .components()
            .all(|part| matches!(part, Component::RootDir | Component::Normal(_)));
        if !endpoint.is_absolute() || !plain || endpoint.parent() != Some(home) {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::ORCA_RUNTIME_FILE_NAMES_SOCKET_OUTSIDE
            )));
        }
        let token = value["authToken"]
            .as_str()
            .filter(|token| !token.is_empty() && token.len() <= 4096)
            .ok_or_else(invalid)?;
        Ok(Self {
            runtime_id,
            pid,
            endpoint,
            token: Token(token.to_owned()),
        })
    }
}

/// What the running instance says it speaks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Host {
    pub runtime_id: String,
    pub protocol: i64,
    pub app_version: String,
    capabilities: HashSet<String>,
}

impl Host {
    /// Reads a `status.get` result. A host this build was not verified
    /// against is an error, so nothing but the status request reaches it.
    pub fn parse(status: &Value) -> Result<Self, Error> {
        let unverified = |why: &str| {
            Error::Unavailable(crate::display!(
                agent_errors::ORCA_VERSION_UNVERIFIED,
                why = why
            ))
        };
        let runtime_id = status["runtimeId"]
            .as_str()
            .ok_or_else(|| unverified("no runtime id"))?
            .to_owned();
        let protocol = ["runtimeProtocolVersion", "protocolVersion"]
            .iter()
            .find_map(|key| status[*key].as_i64())
            .ok_or_else(|| unverified("no protocol version"))?;
        if !(MIN_SERVER_PROTOCOL..=MAX_SERVER_PROTOCOL).contains(&protocol) {
            return Err(unverified("protocol version"));
        }
        if status["minCompatibleRuntimeClientVersion"]
            .as_i64()
            .is_some_and(|minimum| minimum > CLIENT_PROTOCOL)
        {
            return Err(unverified("it needs a newer client"));
        }
        if status["graphStatus"]
            .as_str()
            .is_some_and(|graph| graph != "ready")
        {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::ORCA_NOT_READY
            )));
        }
        let capabilities = status["capabilities"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self {
            runtime_id,
            protocol,
            app_version: status["appVersion"].as_str().unwrap_or_default().to_owned(),
            capabilities,
        })
    }

    pub fn offers(&self, capability: &str) -> bool {
        self.capabilities.contains(capability)
    }

    /// Whether this host advertises everything `method` needs.
    pub fn admits(&self, method: Method) -> Result<(), Error> {
        match method
            .requires()
            .iter()
            .find(|capability| !self.offers(capability))
        {
            None => Ok(()),
            Some(missing) => Err(Error::Unavailable(crate::display!(
                agent_errors::ORCA_VERSION_MISSING,
                missing = missing
            ))),
        }
    }
}

// ---------------------------------------------------------------------------
// The verified connection

/// Why a call produced no result.
#[derive(Debug, PartialEq)]
pub enum CallError {
    /// Nothing reached Orca.
    NotSent(String),
    /// The request was written and no usable reply came back. A changing
    /// request may have been carried out.
    Unknown(String),
    /// Orca answered that it did not do it.
    Refused(Refusal),
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CallError::NotSent(why) => write!(f, "not sent to Orca: {why}"),
            CallError::Unknown(why) => write!(f, "no answer from Orca: {why}"),
            CallError::Refused(refusal) => {
                write!(f, "Orca refused ({}): {}", refusal.code, refusal.message)
            }
        }
    }
}

/// Where the route is and whether it may be used.
#[derive(Clone, Debug)]
pub struct Config {
    /// The route's switch. Off by default: turning it on is the owner's
    /// decision to let Muster use Orca's local credential (ADR 0011).
    pub enabled: bool,
    /// Orca's data directory.
    pub home: PathBuf,
}

impl Config {
    pub fn off(home: impl Into<PathBuf>) -> Self {
        Self {
            enabled: false,
            home: home.into(),
        }
    }
}

/// A running Orca instance that passed every check. Each call connects
/// anew and asks its host again who serves the socket, and writes only to
/// the launch the link was opened on. How much that repeats is the host's:
/// the daemon's host checks the signature and the launch time again, the
/// host of a controller call (`live::Launch`) the socket's process id.
#[derive(Debug)]
pub struct Link {
    runtime: Runtime,
    host: Host,
    process: ProcessIdentity,
}

/// How long the opening status request may take.
const STATUS_TIMEOUT: Duration = Duration::from_secs(2);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long one read of a reply waits before the call's deadline is looked
/// at again. A call ends within this much of its limit.
const READ_SLICE: Duration = Duration::from_millis(100);

impl Link {
    /// Finds the running instance and checks it. While the switch is off
    /// this returns before anything is read.
    pub fn open(config: &Config, machine: &dyn AppHost) -> Result<Self, CallError> {
        if !config.enabled {
            return Err(CallError::NotSent(
                "control of Orca through its runtime interface is turned off".into(),
            ));
        }
        let path = config.home.join(RUNTIME_FILE);
        if !machine.private_file(&path) {
            return Err(CallError::NotSent(
                "Orca is not running, or its runtime file is not private to this user".into(),
            ));
        }
        let bytes = read_bounded(&path).map_err(|e| CallError::NotSent(e.to_string()))?;
        let runtime =
            Runtime::parse(&config.home, &bytes).map_err(|e| CallError::NotSent(e.to_string()))?;
        let (status, process) =
            exchange(&runtime, machine, None, &Request::status(), STATUS_TIMEOUT)?;
        let host = Host::parse(&status).map_err(|e| CallError::NotSent(e.to_string()))?;
        if host.runtime_id != runtime.runtime_id {
            return Err(CallError::NotSent(
                "another Orca instance answers on this socket".into(),
            ));
        }
        Ok(Self {
            runtime,
            host,
            process,
        })
    }

    /// The launch of the Orca app this link was checked against.
    pub fn process(&self) -> ProcessIdentity {
        self.process
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    /// The instance this link is bound to. A session binding made under one
    /// runtime id is void under another.
    pub fn runtime_id(&self) -> &str {
        &self.runtime.runtime_id
    }

    /// Sends one request and waits for its one reply. `limit` bounds the
    /// whole call, keepalives included, to within one read wait
    /// ([`READ_SLICE`]).
    pub fn call(
        &self,
        machine: &dyn AppHost,
        request: &Request,
        limit: Duration,
    ) -> Result<Value, CallError> {
        self.host
            .admits(request.method)
            .map_err(|e| CallError::NotSent(e.to_string()))?;
        if request.method.changes() {
            // The order `control_guard` asks for: the attempt is marked,
            // then authority is checked, then the request is written.
            crate::control_guard::delivery_attempt();
            crate::control_guard::check().map_err(|e| CallError::NotSent(e.to_string()))?;
        }
        exchange(&self.runtime, machine, Some(self.process), request, limit)
            .map(|(result, _)| result)
    }
}

/// Reads the runtime file through one handle: the file is opened without
/// following a link, and what was opened is checked again (a regular file
/// of this user that nobody else can read or write) before a byte of it is
/// read. The path cannot be swapped between the check and the read. What
/// remains is a file this same user rewrites, which is Orca's own to do.
#[cfg(unix)]
fn read_bounded(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    // SAFETY: geteuid reads the calling process's effective user id.
    let own = meta.uid() == unsafe { libc::geteuid() };
    if !meta.is_file() || !own || meta.mode() & 0o077 != 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Orca's runtime file is not private to this user",
        ));
    }
    // Orca's own file is a few hundred bytes. A larger one is not read in
    // part: a prefix of it could still parse.
    if meta.len() > MAX_RUNTIME_FILE {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Orca's runtime file is larger than Orca writes it",
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_RUNTIME_FILE).read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[cfg(not(unix))]
fn read_bounded(_: &Path) -> std::io::Result<Vec<u8>> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "Orca's runtime interface is a Unix socket",
    ))
}

#[cfg(not(unix))]
fn exchange(
    _: &Runtime,
    _: &dyn AppHost,
    _: Option<ProcessIdentity>,
    _: &Request,
    _: Duration,
) -> Result<(Value, ProcessIdentity), CallError> {
    Err(CallError::NotSent(
        "Orca's runtime interface is a Unix socket".into(),
    ))
}

/// The lines of one reply stream, read under the call's deadline and the
/// reply size cap. The stream's read wait is set once by the caller, to
/// [`READ_SLICE`], while the peer is surely there: macOS refuses to set it
/// on a socket whose peer has closed, which Orca may have done by the time
/// its reply is read.
#[cfg(unix)]
struct Lines<'a> {
    stream: &'a std::os::unix::net::UnixStream,
    held: Vec<u8>,
    /// How much of `held` is known to hold no newline.
    scanned: usize,
    taken: u64,
    deadline: std::time::Instant,
}

#[cfg(unix)]
impl Lines<'_> {
    /// The next line, newline included.
    fn next(&mut self) -> Result<Vec<u8>, CallError> {
        use std::io::Read;
        loop {
            if let Some(end) = self.held[self.scanned..]
                .iter()
                .position(|byte| *byte == b'\n')
            {
                let rest = self.held.split_off(self.scanned + end + 1);
                self.scanned = 0;
                return Ok(std::mem::replace(&mut self.held, rest));
            }
            self.scanned = self.held.len();
            if remaining(self.deadline).is_none() {
                return Err(CallError::Unknown("no reply in time".into()));
            }
            let mut chunk = [0u8; 16 * 1024];
            let mut stream = self.stream;
            match stream.read(&mut chunk) {
                Ok(0) => return Err(CallError::Unknown("Orca closed the connection".into())),
                Ok(count) => {
                    self.taken += count as u64;
                    if self.taken > MAX_REPLY {
                        return Err(CallError::Unknown(
                            "Orca's reply is larger than this build reads".into(),
                        ));
                    }
                    self.held.extend_from_slice(&chunk[..count]);
                }
                // One wait is over, or was interrupted: the deadline is
                // looked at again.
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::Interrupted
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(error) => return Err(CallError::Unknown(format!("no reply ({error})"))),
            }
        }
    }
}

/// What is left of a call's time, when any is.
#[cfg(unix)]
fn remaining(deadline: std::time::Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(std::time::Instant::now())
        .filter(|left| !left.is_zero())
}

/// A write that failed after `written` bytes of the request were out.
#[cfg(unix)]
fn cut_off(written: usize, why: &str) -> CallError {
    if written == 0 {
        CallError::NotSent(format!("the request could not be written ({why})"))
    } else {
        CallError::Unknown(format!("the request was cut off while written ({why})"))
    }
}

#[cfg(unix)]
fn exchange(
    runtime: &Runtime,
    machine: &dyn AppHost,
    expected: Option<ProcessIdentity>,
    request: &Request,
    limit: Duration,
) -> Result<(Value, ProcessIdentity), CallError> {
    use std::io::Write;
    use std::os::unix::fs::FileTypeExt;
    use std::os::unix::net::UnixStream;

    let deadline = std::time::Instant::now() + limit;
    let id = request_id();
    let line =
        encode(&id, &runtime.token, request).map_err(|e| CallError::NotSent(e.to_string()))?;
    // The name itself must be the socket, not a link to one elsewhere. The
    // name can still change before the connect; who answers is settled by
    // the peer checks below.
    let socket = std::fs::symlink_metadata(&runtime.endpoint)
        .map_err(|e| CallError::NotSent(format!("Orca's runtime is not reachable ({e})")))?;
    if !socket.file_type().is_socket() {
        return Err(CallError::NotSent(
            "Orca's runtime file names something that is not a socket".into(),
        ));
    }
    let stream = UnixStream::connect(&runtime.endpoint)
        .map_err(|e| CallError::NotSent(format!("Orca's runtime is not reachable ({e})")))?;
    // A call that cannot be bounded is not made.
    stream
        .set_write_timeout(Some(WRITE_TIMEOUT.min(limit)))
        .map_err(|e| CallError::NotSent(format!("the call cannot be bounded ({e})")))?;
    stream
        .set_read_timeout(Some(READ_SLICE.min(limit)))
        .map_err(|e| CallError::NotSent(format!("the call cannot be bounded ({e})")))?;
    let peer = machine
        .socket_peer(&stream)
        .ok_or_else(|| CallError::NotSent("the runtime socket's process is unknown".into()))?;
    if peer != runtime.pid {
        return Err(CallError::NotSent(
            "another process serves Orca's runtime socket".into(),
        ));
    }
    let process = machine.verify(peer).ok_or_else(|| {
        CallError::NotSent("the process on Orca's runtime socket is not the signed Orca app".into())
    })?;
    // A link speaks only to the launch it was opened on.
    if expected.is_some_and(|expected| expected != process) {
        return Err(CallError::NotSent(
            "Orca restarted since this link was checked".into(),
        ));
    }
    // Until the first byte is out, nothing was sent. After it, Orca may
    // hold part of the line or all of it, and what it does with a line
    // that was cut off is not known: the outcome is unknown.
    let mut written = 0;
    while written < line.len() {
        if remaining(deadline).is_none() {
            return Err(cut_off(written, "out of time"));
        }
        match (&stream).write(&line[written..]) {
            Ok(0) => return Err(cut_off(written, "Orca closed the connection")),
            Ok(count) => written += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(cut_off(written, &error.to_string())),
        }
    }
    let mut lines = Lines {
        stream: &stream,
        held: Vec::new(),
        scanned: 0,
        taken: 0,
        deadline,
    };
    let mut keepalives = 0;
    loop {
        let reply = lines.next()?;
        match decode(&reply).map_err(|e| CallError::Unknown(e.to_string()))? {
            Frame::Keepalive => {
                keepalives += 1;
                if keepalives > MAX_KEEPALIVES {
                    return Err(CallError::Unknown(
                        "Orca kept the request open without answering it".into(),
                    ));
                }
            }
            Frame::Reply {
                id: replied,
                runtime_id,
                result,
            } => {
                if replied != id {
                    return Err(CallError::Unknown("Orca answered another request".into()));
                }
                // A refusal may come without a runtime id; a result may not.
                let same = match (&runtime_id, &result) {
                    (Some(replied), _) => *replied == runtime.runtime_id,
                    (None, Err(_)) => true,
                    (None, Ok(_)) => false,
                };
                if !same {
                    return Err(CallError::Unknown(
                        "Orca restarted while the request was in flight".into(),
                    ));
                }
                return result
                    .map(|value| (value, process))
                    .map_err(CallError::Refused);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SESSION: &str = "0f3c9a52-6d0e-4f6e-9a55-3f0c1a2b3c4d";
    const OPERATION: &str = "1764201600000-0123456789abcdef0123456789abcdef";

    // The expected strings and digests below were produced by Orca 1.4.278's
    // own canonicalisation rule run under Node.

    #[test]
    fn canonical_json_sorts_keys_by_utf16_code_unit() {
        let value = json!({"\u{ffff}": 1, "\u{1F600}": 2, "a": null, "B": [true, false, 0, 10]});
        assert_eq!(
            canonical(&value).unwrap(),
            "{\"B\":[true,false,0,10],\"a\":null,\"\u{1F600}\":2,\"\u{ffff}\":1}"
        );
    }

    #[test]
    fn canonical_json_escapes_strings_as_javascript_does() {
        let fields = json!({
            "body": {"kind": "message", "role": "user", "blocks": [
                {"type": "text", "text": "hi \"there\"\n\u{e9}\u{2028} \u{1F600} \u{1}"}]},
            "delivery": "queue-if-active",
        });
        let text = canonical(
            &json!({"method": "agentSession.send", "sessionId": SESSION, "fields": fields}),
        )
        .unwrap();
        assert_eq!(
            text,
            "{\"fields\":{\"body\":{\"blocks\":[{\"text\":\"hi \\\"there\\\"\\n\u{e9}\u{2028} \u{1F600} \\u0001\",\"type\":\"text\"}],\"kind\":\"message\",\"role\":\"user\"},\"delivery\":\"queue-if-active\"},\"method\":\"agentSession.send\",\"sessionId\":\"0f3c9a52-6d0e-4f6e-9a55-3f0c1a2b3c4d\"}"
        );
        assert_eq!(
            fingerprint("agentSession.send", SESSION, &fields).unwrap(),
            "a3b5debf864947a77d72d1bb948695aaeab6edc61b18ca4cb2215c3ceecf0daa"
        );
    }

    #[test]
    fn a_float_is_refused_rather_than_guessed() {
        assert!(canonical(&json!({"x": 1.5})).is_err());
    }

    fn envelope(request: &Request) -> &Value {
        &request.params()["envelope"]
    }

    #[test]
    fn send_carries_the_envelope_orca_verifies() {
        let request = Request::send(SESSION, OPERATION, "hello", false).unwrap();
        assert_eq!(request.method().wire(), "agentSession.send");
        assert_eq!(request.operation(), Some(OPERATION));
        assert_eq!(
            *envelope(&request),
            json!({"sessionId": SESSION, "clientOperationId": OPERATION,
                "expectedRuntimeFence": null,
                "payloadFingerprint":
                    "b44b751747c962a1fa57f282b75a907bf099be233f943e5b9a6ac39ea8212341"})
        );
        assert_eq!(
            request.params()["body"],
            json!({"kind": "message", "role": "user", "blocks": [{"type": "text", "text": "hello"}]})
        );
        // Steering is the default; queueing is asked for.
        assert!(request.params()["delivery"].is_null());
        let queued = Request::send(SESSION, OPERATION, "hello", true).unwrap();
        assert_eq!(queued.params()["delivery"], "queue-if-active");
        assert_ne!(
            envelope(&queued)["payloadFingerprint"],
            envelope(&request)["payloadFingerprint"]
        );
    }

    #[test]
    fn cancel_names_its_turn() {
        let request = Request::cancel(SESSION, OPERATION, "turn-1").unwrap();
        assert_eq!(request.params()["turnId"], "turn-1");
        assert_eq!(
            envelope(&request)["payloadFingerprint"],
            "7be66608bcf6b7b7bb08904c399ef253a12ccaa4390c806a40c01017846889ac"
        );
        assert!(Request::cancel(SESSION, OPERATION, "").is_err());
    }

    #[test]
    fn answers_are_fingerprinted_under_their_own_method_names() {
        let approval =
            Request::respond_to_approval(SESSION, OPERATION, "item-1", 3, "allow").unwrap();
        assert_eq!(approval.method().wire(), "agentSession.respondToApproval");
        assert_eq!(approval.params()["expectedRevision"], 3);
        assert_eq!(
            envelope(&approval)["payloadFingerprint"],
            "6fb3670f4e6b8702474ea5a34703b0b4aff3ea5591cb7f26b09e66cea66cfb1d"
        );
        let answers = [Answer {
            question_id: "q1".into(),
            option_ids: vec!["a".into(), "b".into()],
            other: Some("text".into()),
        }];
        let question =
            Request::respond_to_question(SESSION, OPERATION, "item-2", 1, &answers).unwrap();
        assert_eq!(
            question.params()["answers"],
            json!([{"questionId": "q1", "optionIds": ["a", "b"], "other": "text"}])
        );
        assert_eq!(
            envelope(&question)["payloadFingerprint"],
            "17d0889011ff0cbdafeb54e044443ee6d73f626a5815004f1126451afccac594"
        );
        assert!(Request::respond_to_approval(SESSION, OPERATION, "item-1", 0, "allow").is_err());
        assert!(Request::respond_to_question(SESSION, OPERATION, "item-2", 1, &[]).is_err());
    }

    #[test]
    fn an_empty_field_set_still_fingerprints() {
        let request = Request::queued_messages_resume(SESSION, OPERATION).unwrap();
        assert_eq!(
            envelope(&request)["payloadFingerprint"],
            fingerprint("agentSession.queuedMessagesResume", SESSION, &json!({})).unwrap()
        );
        assert_eq!(
            fingerprint("agentSession.cancel", SESSION, &json!({})).unwrap(),
            "49ead2ea43115201b99ebfbdfb4387abdd3102110820ea5486796a2ef86aee80"
        );
    }

    #[test]
    fn malformed_targets_never_become_requests() {
        assert!(Request::send("short", OPERATION, "hi", false).is_err());
        assert!(Request::send("has space in it", OPERATION, "hi", false).is_err());
        assert!(Request::send("bot-group-12345678", OPERATION, "hi", false).is_err());
        assert!(Request::send(SESSION, "1764201600000-XYZ", "hi", false).is_err());
        assert!(Request::send(SESSION, OPERATION, "   ", false).is_err());
        assert!(Request::send(SESSION, OPERATION, &"x".repeat(MAX_PROMPT + 1), false).is_err());
        assert!(Request::history_tail("../etc", 10).is_err());
        assert!(Request::set_option(SESSION, OPERATION, "", "x").is_err());
    }

    #[test]
    fn operation_ids_have_orcas_shape() {
        let id = operation_id(1_764_201_600_000, [0xab; 16]).unwrap();
        assert_eq!(id, "1764201600000-abababababababababababababababab");
        assert!(valid_operation_id(&id));
        assert!(operation_id(1, [0; 16]).is_err());
        assert!(!valid_operation_id(
            "1764201600000-ABABABABABABABABABABABABABABABAB"
        ));
        let request = request_id();
        assert_eq!(request.len(), 36);
        assert_eq!(request.as_bytes()[14], b'4');
    }

    #[test]
    fn reads_address_sessions_as_orca_does() {
        let read = Request::agent_read(SESSION, 500).unwrap();
        assert_eq!(
            *read.params(),
            json!({"id": format!("orca_session_id:{SESSION}"), "limit": 100})
        );
        assert!(!read.method().changes());
        let after = Request::history_after(SESSION, "epoch-1", 42, 0).unwrap();
        assert_eq!(
            *after.params(),
            json!({"sessionId": SESSION, "direction": "after",
                "cursor": {"epoch": "epoch-1", "sequence": 42}, "limit": 1})
        );
        let recorded = Request::send_recorded(SESSION, OPERATION).unwrap();
        assert_eq!(recorded.params()["clientMessageId"], OPERATION);
        assert!(Request::status().params().is_null());
    }

    #[test]
    fn the_wire_names_are_distinct_and_only_reads_are_unchanging() {
        // A replay is the same request under the replay-only contract.
        let names: HashSet<&str> = Method::ALL
            .iter()
            .filter(|method| **method != Method::TerminalSendReplay)
            .map(|method| method.wire())
            .collect();
        assert_eq!(names.len(), Method::ALL.len() - 1);
        assert_eq!(
            Method::TerminalSendReplay.wire(),
            Method::TerminalSend.wire()
        );
        for method in Method::ALL {
            let read = matches!(
                method,
                Method::StatusGet
                    | Method::AgentList
                    | Method::AgentShow
                    | Method::AgentRead
                    | Method::WorktreeShow
                    | Method::InstalledAgents
                    | Method::Agents
                    | Method::History
                    | Method::Item
                    | Method::Options
                    | Method::SendRecorded
                    | Method::TerminalResolvePane
                    | Method::TerminalAgentId
                    | Method::TerminalAgentStatus
                    | Method::TerminalSendReplay
            );
            assert_eq!(method.changes(), !read, "{method:?}");
        }
    }

    #[test]
    fn a_launch_is_a_background_chat_in_an_existing_workspace() {
        let request = Request::launch(OPERATION, "claude", "ws-1", "hello", false).unwrap();
        assert_eq!(request.method().wire(), "agent.launch");
        assert!(request.method().changes());
        assert_eq!(
            *request.params(),
            json!({"agent": "claude", "operationId": OPERATION,
                "target": {"kind": "existing", "worktree": "id:ws-1"},
                "prompt": {"text": "hello", "delivery": "submit"},
                "surface": "chat", "presentation": "background"})
        );
        let replay = Request::launch(OPERATION, "claude", "ws-1", "hello", true).unwrap();
        assert_eq!(replay.method().wire(), "agent.launchReplay");
        assert_eq!(replay.params(), request.params());
        assert!(Request::launch(OPERATION, "Claude Code", "ws-1", "hello", false).is_err());
        assert!(Request::launch(OPERATION, "claude", "", "hello", false).is_err());
        assert!(Request::launch(OPERATION, "claude", "ws-1", " ", false).is_err());
        assert!(Request::launch("now", "claude", "ws-1", "hello", false).is_err());
    }

    #[test]
    fn a_launch_needs_a_host_that_reads_every_field_it_relies_on() {
        let mut offered = vec![
            "agent.launch.v2",
            "agent.launch.replay.v1",
            "agent.launch.surface.v1",
        ];
        let partial = Host::parse(&status(3, &offered)).unwrap();
        assert!(partial.admits(Method::Launch).is_err());
        offered.push("agent.launch.local-presentation.v1");
        let whole = Host::parse(&status(3, &offered)).unwrap();
        assert!(whole.admits(Method::Launch).is_ok());
        assert!(whole.admits(Method::LaunchReplay).is_err());
        assert!(!whole.offers(LAUNCH_REPLAY_REQUIRED));
    }

    #[test]
    fn a_workspace_is_asked_for_by_its_directory() {
        let request = Request::worktree_show("/data/projects/app").unwrap();
        assert_eq!(
            *request.params(),
            json!({"worktree": "path:/data/projects/app", "matchFolderWorkspaces": true})
        );
        assert!(Request::worktree_show("relative/app").is_err());
        assert!(Request::worktree_show("/data/a\nb").is_err());
        let agents = Request::installed_agents("ws-1", Some("local")).unwrap();
        assert_eq!(
            *agents.params(),
            json!({"worktreeId": "ws-1", "worktreeHostId": "local"})
        );
    }

    fn token() -> Token {
        Token("synthetic-token".into())
    }

    #[test]
    fn a_request_line_is_one_json_object_and_the_token_is_never_debug_printed() {
        let line = encode("id-1", &token(), &Request::status()).unwrap();
        assert_eq!(line.last(), Some(&b'\n'));
        assert_eq!(
            serde_json::from_slice::<Value>(&line).unwrap(),
            json!({"id": "id-1", "authToken": "synthetic-token", "method": "status.get"})
        );
        assert_eq!(format!("{:?}", token()), "Token(..)");
        let runtime = Runtime {
            runtime_id: "runtime-1".into(),
            pid: 77,
            endpoint: "o.sock".into(),
            token: token(),
        };
        assert!(!format!("{runtime:?}").contains("synthetic-token"));
    }

    /// A terminal prompt carries its key beside `params`, where Orca reads
    /// it, and a replay asks for the replay-only contract (ADR 0011).
    #[test]
    fn a_terminal_prompt_is_keyed_on_the_request_line() {
        const KEY: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
        let wait = Duration::from_secs(8);
        let first = Request::terminal_prompt("term_a1", "hello", KEY, wait, false).unwrap();
        assert_eq!(first.method(), Method::TerminalSend);
        assert!(first.method().changes());
        assert_eq!(first.request_key(), Some(KEY));
        let line: Value =
            serde_json::from_slice(&encode("id-1", &token(), &first).unwrap()).unwrap();
        assert_eq!(line["orchestrationRequestId"], KEY);
        assert!(line.get("orchestrationContractVersion").is_none());
        assert_eq!(
            line["params"],
            json!({"terminal": "term_a1", "text": "hello", "enter": true, "agentPrompt": true,
                "client": {"id": CLIENT_ID, "type": "desktop"}, "waitSubmitMs": 8000})
        );
        let replay = Request::terminal_prompt("term_a1", "hello", KEY, wait, true).unwrap();
        assert_eq!(replay.method(), Method::TerminalSendReplay);
        assert!(!replay.method().changes());
        let line: Value =
            serde_json::from_slice(&encode("id-2", &token(), &replay).unwrap()).unwrap();
        assert_eq!(line["method"], "terminal.send");
        assert_eq!(line["orchestrationContractVersion"], REPLAY_ONLY_CONTRACT);
        assert_eq!(line["params"]["text"], "hello");
        for (handle, text, key) in [
            ("pane-1", "hello", KEY),
            ("term_", "hello", KEY),
            ("term_a1", " ", KEY),
            ("term_a1", "hello", "op-1"),
        ] {
            assert!(Request::terminal_prompt(handle, text, key, wait, false).is_err());
        }
        // Orca's own word that nothing took effect is "not started".
        let refusal = Refusal::of(&json!({"code": "terminal_handle_stale", "message": "gone",
            "data": {"effectsApplied": false}}));
        assert!(refusal.not_started());
        let refusal = Refusal::of(&json!({"code": "terminal_not_writable", "message": "x"}));
        assert!(!refusal.not_started());
    }

    #[test]
    fn replies_decode_into_results_refusals_and_keepalives() {
        assert_eq!(
            decode(b"{\"_keepalive\":true}\n").unwrap(),
            Frame::Keepalive
        );
        assert_eq!(
            decode(br#"{"id":"a","ok":true,"result":{"x":1},"_meta":{"runtimeId":"r"}}"#).unwrap(),
            Frame::Reply {
                id: "a".into(),
                runtime_id: Some("r".into()),
                result: Ok(json!({"x": 1}))
            }
        );
        let refused = decode(
            br#"{"id":"a","ok":false,"error":{"code":"method_not_found","message":"no","data":{"reason":"old"}}}"#,
        )
        .unwrap();
        assert_eq!(
            refused,
            Frame::Reply {
                id: "a".into(),
                runtime_id: None,
                result: Err(Refusal {
                    code: "method_not_found".into(),
                    message: "no".into(),
                    reason: "old".into(),
                    effects_applied: None,
                })
            }
        );
        assert!(decode(b"not json").is_err());
        assert!(decode(br#"{"id":"a"}"#).is_err());
    }

    #[test]
    fn a_wrapped_outcome_unwraps_and_a_refusal_keeps_its_reason() {
        assert_eq!(
            outcome(json!({"ok": true, "value": {"cancelled": true}})),
            Ok(json!({"cancelled": true}))
        );
        let refused = |result: Value| match outcome(result) {
            Err(CallError::Refused(refusal)) => refusal,
            other => panic!("expected a refusal, got {other:?}"),
        };
        let refusal = refused(json!({"ok": false, "refusal": {
            "code": "agent_session_already_resolved", "message": "answered",
            "details": {"reason": "resolved"}}}));
        assert!(refusal.already_resolved() && !refusal.stale());
        assert_eq!(refusal.reason, "resolved");
        let stale = refused(json!({"ok": false, "refusal": {
            "code": "agent_session_item_revision_stale", "message": "changed"}}));
        assert!(stale.stale());
    }

    #[test]
    fn only_the_two_wrapped_shapes_are_an_outcome() {
        for unread in [
            json!({"recorded": true}),
            json!(null),
            json!({}),
            json!({"ok": true}),
            json!({"ok": true, "value": null}),
            json!({"ok": false}),
            json!({"ok": false, "refusal": "no"}),
            json!({"ok": "true", "value": {}}),
        ] {
            assert!(
                matches!(outcome(unread.clone()), Err(CallError::Unknown(_))),
                "{unread}"
            );
        }
        assert_eq!(outcome(json!({"ok": true, "value": {}})), Ok(json!({})));
    }

    #[test]
    fn a_refusal_says_nothing_started_only_for_the_listed_codes() {
        let refusal = |code: &str, reason: &str| {
            Refusal::of(&json!({"code": code, "message": "m", "details": {"reason": reason}}))
        };
        for code in NOT_STARTED {
            assert!(refusal(code, "").not_started(), "{code}");
        }
        assert!(refusal("agent_session_operation_invalid", "operationIdInvalid").not_started());
        // The same code after the handler ran.
        assert!(!refusal("agent_session_operation_invalid", "cancelNotSaved").not_started());
        for code in [
            "runtime_error",
            "agent_session_operation_unknown",
            "agent_session_operation_expired",
            "agent_session_ownership_unknown",
            "agent_session_journal_unreadable",
            "a_code_of_a_newer_orca",
            "unknown",
        ] {
            assert!(!refusal(code, "").not_started(), "{code}");
        }
    }

    #[test]
    fn a_refusal_carries_only_identifiers_and_a_bounded_message() {
        let long = "x".repeat(5000);
        let refusal = Refusal::of(&json!({
            "code": "bad code\nwith a line", "message": long,
            "details": {"reason": long}}));
        assert_eq!(refusal.code, "unknown");
        assert_eq!(refusal.reason, "");
        assert!(refusal.message.len() <= 1100);
        let plain =
            Refusal::of(&json!({"code": "runtime_error", "data": {"reason": "old-host.v1"}}));
        assert_eq!(plain.code, "runtime_error");
        assert_eq!(plain.reason, "old-host.v1");
        assert_eq!(Refusal::of(&json!({"code": 7})).code, "unknown");
    }

    fn runtime_file(endpoint: &str, pid: u32) -> Vec<u8> {
        json!({"runtimeId": "runtime-1", "pid": pid, "startedAt": 1,
            "transports": [{"kind": "unix", "endpoint": endpoint}],
            "authToken": "synthetic-token"})
        .to_string()
        .into_bytes()
    }

    #[cfg(unix)]
    #[test]
    fn the_runtime_file_must_name_a_socket_in_its_own_directory() {
        let home = Path::new("/data/orca");
        let runtime = Runtime::parse(home, &runtime_file("/data/orca/o-77-abcd.sock", 77)).unwrap();
        assert_eq!(runtime.runtime_id, "runtime-1");
        assert_eq!(runtime.pid, 77);
        assert!(Runtime::parse(home, &runtime_file("/tmp/other.sock", 77)).is_err());
        assert!(Runtime::parse(home, &runtime_file("/data/orca/sub/o.sock", 77)).is_err());
        assert!(Runtime::parse(home, &runtime_file("o.sock", 77)).is_err());
        assert!(Runtime::parse(home, &runtime_file("/data/orca/..", 77)).is_err());
        assert!(Runtime::parse(home, &runtime_file("/data/orca/.", 77)).is_err());
        assert!(Runtime::parse(home, &runtime_file("/data/orca/sub/../o.sock", 77)).is_err());
        assert!(Runtime::parse(home, &runtime_file("/data/orca/o.sock", 0)).is_err());
        assert!(Runtime::parse(home, b"{}").is_err());
    }

    fn status(protocol: i64, capabilities: &[&str]) -> Value {
        json!({"runtimeId": "runtime-1", "runtimeProtocolVersion": protocol,
            "minCompatibleRuntimeClientVersion": 2, "graphStatus": "ready",
            "appVersion": "1.4.278", "capabilities": capabilities})
    }

    #[test]
    fn the_version_gate_admits_only_verified_hosts() {
        let host = Host::parse(&status(3, &[STRUCTURED])).unwrap();
        assert_eq!(host.app_version, "1.4.278");
        assert!(Host::parse(&status(2, &[])).is_ok());
        assert!(Host::parse(&status(1, &[])).is_err());
        assert!(Host::parse(&status(4, &[])).is_err());
        let mut newer_client = status(3, &[]);
        newer_client["minCompatibleRuntimeClientVersion"] = json!(4);
        assert!(Host::parse(&newer_client).is_err());
        let mut reloading = status(3, &[]);
        reloading["graphStatus"] = json!("reloading");
        assert!(Host::parse(&reloading).is_err());
        assert!(Host::parse(&json!({"runtimeId": "r"})).is_err());
    }

    #[test]
    fn a_method_needs_every_capability_it_names() {
        let bare = Host::parse(&status(3, &[])).unwrap();
        assert!(bare.admits(Method::AgentList).is_ok());
        assert!(bare.admits(Method::Send).is_err());
        let structured = Host::parse(&status(3, &[STRUCTURED])).unwrap();
        assert!(structured.admits(Method::Send).is_ok());
        assert!(structured.admits(Method::Cancel).is_ok());
        assert!(structured.admits(Method::RespondToQuestion).is_err());
        assert!(structured.admits(Method::QueuedMessageDelete).is_err());
        let full = Host::parse(&status(
            3,
            &[
                STRUCTURED,
                "agent-session.question-answers.v1",
                "agent-session.queued-messages.v2",
            ],
        ))
        .unwrap();
        assert!(full.admits(Method::RespondToQuestion).is_ok());
        assert!(full.admits(Method::QueuedMessageDelete).is_ok());
    }

    #[cfg(unix)]
    mod link {
        use super::*;
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixListener;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        const PID: u32 = 4242;

        /// What the test says about the machine; nothing here asks the OS.
        struct Machine {
            private: bool,
            peer: Option<u32>,
            orca: bool,
            asked: AtomicUsize,
        }

        impl Machine {
            fn sound() -> Self {
                Self {
                    private: true,
                    peer: Some(PID),
                    orca: true,
                    asked: AtomicUsize::new(0),
                }
            }
        }

        impl crate::app_link::Host for Machine {
            fn verify(&self, pid: u32) -> Option<ProcessIdentity> {
                self.orca.then_some(ProcessIdentity { pid, start: 7 })
            }
            fn exited(&self, _: ProcessIdentity) -> bool {
                false
            }
            fn private_file(&self, _: &Path) -> bool {
                self.asked.fetch_add(1, Ordering::SeqCst);
                self.private
            }
            fn socket_peer(&self, _: &std::os::unix::net::UnixStream) -> Option<u32> {
                self.peer
            }
        }

        type Script = Box<dyn Fn(&Value) -> Vec<String> + Send>;

        /// A scripted Orca: for every request line it receives, it writes
        /// the lines the script returns. Every request is kept for the test.
        /// It serves one connection at a time.
        struct Peer {
            dir: tempfile::TempDir,
            seen: Arc<Mutex<Vec<Value>>>,
        }

        fn reply(request: &Value, result: Value) -> String {
            json!({"id": request["id"], "ok": true, "result": result,
                "_meta": {"runtimeId": "runtime-1"}})
            .to_string()
        }

        fn ready(capabilities: &[&str]) -> Value {
            status(3, capabilities)
        }

        impl Peer {
            fn start(script: Script) -> Self {
                // A short directory name: a Unix socket path is bounded.
                let dir = tempfile::Builder::new().prefix("o").tempdir().unwrap();
                let socket = dir.path().join("o-1.sock");
                let listener = UnixListener::bind(&socket).unwrap();
                let file = dir.path().join(RUNTIME_FILE);
                std::fs::write(&file, runtime_file(socket.to_str().unwrap(), PID)).unwrap();
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
                let seen = Arc::new(Mutex::new(Vec::new()));
                let log = seen.clone();
                std::thread::spawn(move || {
                    for stream in listener.incoming() {
                        let Ok(mut stream) = stream else { return };
                        let mut line = String::new();
                        if BufReader::new(&stream).read_line(&mut line).unwrap_or(0) == 0 {
                            continue;
                        }
                        let request: Value = serde_json::from_str(&line).unwrap();
                        let lines = script(&request);
                        log.lock().unwrap().push(request);
                        for line in lines {
                            // `sleep:<ms>` is a pause, not a line.
                            if let Some(pause) = line.strip_prefix("sleep:") {
                                std::thread::sleep(Duration::from_millis(pause.parse().unwrap()));
                                continue;
                            }
                            let _ = stream.write_all(line.as_bytes());
                            let _ = stream.write_all(b"\n");
                        }
                    }
                });
                Self { dir, seen }
            }

            fn config(&self) -> Config {
                Config {
                    enabled: true,
                    home: self.dir.path().to_owned(),
                }
            }

            fn methods(&self) -> Vec<String> {
                self.seen
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|request| request["method"].as_str().unwrap().to_owned())
                    .collect()
            }
        }

        const IDLE: Duration = Duration::from_secs(5);

        fn answering(result: Value) -> Script {
            Box::new(move |request| {
                if request["method"] == "status.get" {
                    vec![reply(
                        request,
                        ready(&[STRUCTURED, "agent-session.send-recorded.v1"]),
                    )]
                } else {
                    vec![reply(request, result.clone())]
                }
            })
        }

        #[test]
        fn while_the_switch_is_off_nothing_is_read_or_sent() {
            let peer = Peer::start(answering(json!({})));
            let machine = Machine::sound();
            let off = Config::off(peer.dir.path());
            assert!(matches!(
                Link::open(&off, &machine),
                Err(CallError::NotSent(_))
            ));
            assert_eq!(machine.asked.load(Ordering::SeqCst), 0);
            assert!(peer.methods().is_empty());
        }

        #[test]
        fn a_verified_link_sends_the_request_with_the_token_and_returns_the_result() {
            let peer = Peer::start(answering(
                json!({"ok": true, "value": {"clientMessageId": OPERATION}}),
            ));
            let machine = Machine::sound();
            let link = Link::open(&peer.config(), &machine).unwrap();
            assert_eq!(link.runtime_id(), "runtime-1");
            assert_eq!(link.host().protocol, 3);
            let request = Request::send(SESSION, OPERATION, "hello", true).unwrap();
            let result = link.call(&machine, &request, IDLE).unwrap();
            assert_eq!(outcome(result), Ok(json!({"clientMessageId": OPERATION})));
            assert_eq!(peer.methods(), ["status.get", "agentSession.send"]);
            let seen = peer.seen.lock().unwrap();
            assert_eq!(seen[1]["authToken"], "synthetic-token");
            assert_eq!(seen[1]["params"], *request.params());
            assert_ne!(seen[0]["id"], seen[1]["id"]);
        }

        #[test]
        fn keepalives_are_skipped() {
            let peer = Peer::start(Box::new(|request| {
                if request["method"] == "status.get" {
                    vec![reply(request, ready(&[STRUCTURED]))]
                } else {
                    vec![
                        "{\"_keepalive\":true}".to_owned(),
                        "{\"_keepalive\":true}".to_owned(),
                        reply(request, json!({"page": {"items": []}})),
                    ]
                }
            }));
            let machine = Machine::sound();
            let link = Link::open(&peer.config(), &machine).unwrap();
            let result = link
                .call(&machine, &Request::history_tail(SESSION, 10).unwrap(), IDLE)
                .unwrap();
            assert_eq!(result, json!({"page": {"items": []}}));
        }

        #[test]
        fn a_file_that_is_not_private_is_not_read() {
            let peer = Peer::start(answering(json!({})));
            let machine = Machine {
                private: false,
                ..Machine::sound()
            };
            assert!(matches!(
                Link::open(&peer.config(), &machine),
                Err(CallError::NotSent(_))
            ));
            assert!(peer.methods().is_empty());
        }

        #[test]
        fn another_process_on_the_socket_gets_no_request() {
            for machine in [
                Machine {
                    peer: Some(PID + 1),
                    ..Machine::sound()
                },
                Machine {
                    peer: None,
                    ..Machine::sound()
                },
                Machine {
                    orca: false,
                    ..Machine::sound()
                },
            ] {
                let peer = Peer::start(answering(json!({})));
                assert!(matches!(
                    Link::open(&peer.config(), &machine),
                    Err(CallError::NotSent(_))
                ));
                // The connection was made and dropped; no line was written.
                assert!(peer.methods().is_empty());
            }
        }

        #[test]
        fn an_unverified_host_gets_only_the_status_request() {
            let peer = Peer::start(Box::new(|request| {
                vec![reply(request, status(4, &[STRUCTURED]))]
            }));
            let machine = Machine::sound();
            assert!(matches!(
                Link::open(&peer.config(), &machine),
                Err(CallError::NotSent(_))
            ));
            assert_eq!(peer.methods(), ["status.get"]);
        }

        #[test]
        fn a_status_from_another_runtime_is_refused() {
            let peer = Peer::start(Box::new(|request| {
                let mut other = ready(&[STRUCTURED]);
                other["runtimeId"] = json!("runtime-2");
                vec![reply(request, other)]
            }));
            assert!(matches!(
                Link::open(&peer.config(), &Machine::sound()),
                Err(CallError::NotSent(_))
            ));
        }

        #[test]
        fn a_method_the_host_does_not_offer_is_not_sent() {
            let peer = Peer::start(Box::new(|request| {
                vec![reply(request, ready(&[STRUCTURED]))]
            }));
            let machine = Machine::sound();
            let link = Link::open(&peer.config(), &machine).unwrap();
            let request = Request::queued_message_delete(SESSION, OPERATION, "queued-1").unwrap();
            assert!(matches!(
                link.call(&machine, &request, IDLE),
                Err(CallError::NotSent(_))
            ));
            assert_eq!(peer.methods(), ["status.get"]);
        }

        #[test]
        fn a_refusal_is_reported_as_one() {
            let peer = Peer::start(Box::new(|request| {
                if request["method"] == "status.get" {
                    vec![reply(request, ready(&[STRUCTURED]))]
                } else {
                    vec![
                        json!({"id": request["id"], "ok": false,
                            "error": {"code": "agent_session_identity_required", "message": "unknown chat"}})
                        .to_string(),
                    ]
                }
            }));
            let machine = Machine::sound();
            let link = Link::open(&peer.config(), &machine).unwrap();
            let error = link
                .call(&machine, &Request::options(SESSION).unwrap(), IDLE)
                .unwrap_err();
            let CallError::Refused(refusal) = error else {
                panic!("expected a refusal, got {error:?}");
            };
            assert_eq!(refusal.code, "agent_session_identity_required");
        }

        #[test]
        fn a_lost_or_foreign_reply_leaves_the_outcome_unknown() {
            // No reply at all: the connection closes after the request.
            let silent = Peer::start(Box::new(|request| {
                if request["method"] == "status.get" {
                    vec![reply(request, ready(&[STRUCTURED]))]
                } else {
                    Vec::new()
                }
            }));
            let machine = Machine::sound();
            let link = Link::open(&silent.config(), &machine).unwrap();
            let request = Request::send(SESSION, OPERATION, "hello", true).unwrap();
            assert!(matches!(
                link.call(&machine, &request, IDLE),
                Err(CallError::Unknown(_))
            ));

            // A reply for another request id.
            let foreign = Peer::start(Box::new(|request| {
                if request["method"] == "status.get" {
                    vec![reply(request, ready(&[STRUCTURED]))]
                } else {
                    vec![reply(&json!({"id": "someone-else"}), json!({}))]
                }
            }));
            let link = Link::open(&foreign.config(), &machine).unwrap();
            assert!(matches!(
                link.call(&machine, &request, IDLE),
                Err(CallError::Unknown(_))
            ));

            // A result from an instance that replaced the one the link knew.
            let restarted = Peer::start(Box::new(|request| {
                if request["method"] == "status.get" {
                    vec![reply(request, ready(&[STRUCTURED]))]
                } else {
                    vec![
                        json!({"id": request["id"], "ok": true, "result": {},
                            "_meta": {"runtimeId": "runtime-2"}})
                        .to_string(),
                    ]
                }
            }));
            let link = Link::open(&restarted.config(), &machine).unwrap();
            assert!(matches!(
                link.call(&machine, &request, IDLE),
                Err(CallError::Unknown(_))
            ));
        }

        /// A link to a host that offers `STRUCTURED`, whose every other
        /// request is answered with `lines`.
        fn answered_with(lines: fn(&Value) -> Vec<String>) -> (Peer, Link) {
            let peer = Peer::start(Box::new(move |request| {
                if request["method"] == "status.get" {
                    vec![reply(request, ready(&[STRUCTURED]))]
                } else {
                    lines(request)
                }
            }));
            let link = Link::open(&peer.config(), &Machine::sound()).unwrap();
            (peer, link)
        }

        const KEEPALIVE: &str = "{\"_keepalive\":true}";

        #[test]
        fn a_call_ends_at_its_deadline_whatever_orca_keeps_sending() {
            // A keepalive every 50 ms for two seconds, then the reply: no
            // single wait is long, the call is.
            let (_peer, link) = answered_with(|request| {
                let mut lines = Vec::new();
                for _ in 0..40 {
                    lines.push("sleep:50".to_owned());
                    lines.push(KEEPALIVE.to_owned());
                }
                lines.push(reply(request, json!({})));
                lines
            });
            let request = Request::send(SESSION, OPERATION, "hello", true).unwrap();
            let started = std::time::Instant::now();
            let result = link.call(&Machine::sound(), &request, Duration::from_millis(300));
            assert!(matches!(result, Err(CallError::Unknown(_))), "{result:?}");
            assert!(started.elapsed() < Duration::from_millis(1500));

            // Silence is bounded the same way.
            let (_peer, link) = answered_with(|_| vec!["sleep:2000".to_owned()]);
            let started = std::time::Instant::now();
            let result = link.call(&Machine::sound(), &request, Duration::from_millis(300));
            assert!(matches!(result, Err(CallError::Unknown(_))), "{result:?}");
            assert!(started.elapsed() < Duration::from_millis(1500));
        }

        #[test]
        fn a_reply_is_read_after_orca_has_closed_the_connection() {
            // What Orca wrote before it closed is still read: nothing is
            // asked of the socket then but its bytes.
            let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
            ours.set_read_timeout(Some(READ_SLICE)).unwrap();
            theirs.write_all(KEEPALIVE.as_bytes()).unwrap();
            theirs.write_all(b"\nreply\n").unwrap();
            drop(theirs);
            let mut lines = Lines {
                stream: &ours,
                held: Vec::new(),
                scanned: 0,
                taken: 0,
                deadline: std::time::Instant::now() + IDLE,
            };
            assert_eq!(lines.next().unwrap(), format!("{KEEPALIVE}\n").into_bytes());
            assert_eq!(lines.next().unwrap(), b"reply\n");
            assert!(matches!(lines.next(), Err(CallError::Unknown(_))));
        }

        #[test]
        fn keepalives_without_end_are_not_waited_through() {
            let (_peer, link) = answered_with(|request| {
                let mut lines = vec![KEEPALIVE.to_owned(); MAX_KEEPALIVES + 1];
                lines.push(reply(request, json!({})));
                lines
            });
            let request = Request::send(SESSION, OPERATION, "hello", true).unwrap();
            let result = link.call(&Machine::sound(), &request, IDLE);
            assert!(matches!(result, Err(CallError::Unknown(_))), "{result:?}");
        }

        #[test]
        fn a_reply_that_cannot_be_read_leaves_the_outcome_unknown() {
            let request = Request::send(SESSION, OPERATION, "hello", true).unwrap();
            // Not JSON.
            let (_peer, link) = answered_with(|_| vec!["not json".to_owned()]);
            let result = link.call(&Machine::sound(), &request, IDLE);
            assert!(matches!(result, Err(CallError::Unknown(_))), "{result:?}");
            // JSON that is not a reply.
            let (_peer, link) = answered_with(|_| vec!["{\"ok\":true}".to_owned()]);
            let result = link.call(&Machine::sound(), &request, IDLE);
            assert!(matches!(result, Err(CallError::Unknown(_))), "{result:?}");
            // More than this build reads.
            let (_peer, link) = answered_with(|request| {
                vec![reply(
                    request,
                    json!({"padding": "x".repeat(MAX_REPLY as usize + 1)}),
                )]
            });
            let result = link.call(&Machine::sound(), &request, IDLE);
            assert!(matches!(result, Err(CallError::Unknown(_))), "{result:?}");
        }

        #[test]
        fn a_request_cut_off_while_written_has_an_unknown_outcome() {
            // The socket is listened on and never read: the first part of
            // a large request fills its buffer, the rest is never taken.
            let dir = tempfile::Builder::new().prefix("o").tempdir().unwrap();
            let socket = dir.path().join("o-1.sock");
            let _listener = UnixListener::bind(&socket).unwrap();
            let runtime =
                Runtime::parse(dir.path(), &runtime_file(socket.to_str().unwrap(), PID)).unwrap();
            let link = Link {
                runtime,
                host: Host::parse(&ready(&[STRUCTURED])).unwrap(),
                process: ProcessIdentity { pid: PID, start: 7 },
            };
            let text = "x".repeat(MAX_PROMPT);
            let request = Request::send(SESSION, OPERATION, &text, true).unwrap();
            let result = link.call(&Machine::sound(), &request, Duration::from_millis(300));
            assert!(matches!(result, Err(CallError::Unknown(_))), "{result:?}");
        }

        #[test]
        fn a_link_in_the_sockets_place_is_not_connected_to() {
            let peer = Peer::start(answering(json!({})));
            let socket = peer.config().home.join("o-1.sock");
            let real = peer.config().home.join("real.sock");
            std::fs::rename(&socket, &real).unwrap();
            std::os::unix::fs::symlink(&real, &socket).unwrap();
            assert!(matches!(
                Link::open(&peer.config(), &Machine::sound()),
                Err(CallError::NotSent(_))
            ));
            assert!(peer.methods().is_empty());
        }

        #[test]
        fn a_runtime_file_larger_than_orca_writes_is_not_used() {
            let peer = Peer::start(answering(json!({})));
            let file = peer.config().home.join(RUNTIME_FILE);
            let mut bytes = std::fs::read(&file).unwrap();
            // Still valid JSON, were it read whole.
            bytes.resize(MAX_RUNTIME_FILE as usize + 1, b' ');
            std::fs::write(&file, bytes).unwrap();
            assert!(matches!(
                Link::open(&peer.config(), &Machine::sound()),
                Err(CallError::NotSent(_))
            ));
            assert!(peer.methods().is_empty());
        }

        #[test]
        fn with_no_runtime_file_orca_is_simply_not_running() {
            let dir = tempfile::tempdir().unwrap();
            let config = Config {
                enabled: true,
                home: dir.path().to_owned(),
            };
            assert!(matches!(
                Link::open(&config, &Machine::sound()),
                Err(CallError::NotSent(_))
            ));
        }

        #[test]
        fn the_opened_file_is_checked_again_whatever_the_host_said() {
            let peer = Peer::start(Box::new(|_| Vec::new()));
            let file = peer.config().home.join(RUNTIME_FILE);
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(matches!(
                Link::open(&peer.config(), &Machine::sound()),
                Err(CallError::NotSent(_))
            ));
            // A link in the file's place is not followed.
            let moved = file.with_extension("moved");
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
            std::fs::rename(&file, &moved).unwrap();
            std::os::unix::fs::symlink(&moved, &file).unwrap();
            assert!(matches!(
                Link::open(&peer.config(), &Machine::sound()),
                Err(CallError::NotSent(_))
            ));
        }
    }
}
