//! Read-only provider follow-up queues. Native controls remain the only write path.
use crate::{Error, PendingInteraction, model::Provider};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

pub const KIND: &str = "queued_message";
pub const SEND_NOW: &str = "Send now";
pub const DELETE: &str = "Delete";

use crate::display_text::k;
use muster_proto::v1::interaction_action::Role;
pub type Source = Arc<dyn Fn() -> Result<Vec<QueuedMessage>, Error> + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedMessage {
    provider: Provider,
    pub id: String,
    source_id: String,
    /// Retained when the app-server takes over a local deferred item. Physical
    /// migration is not a new user submission.
    client_source_id: Option<String>,
    pub text: String,
    pub can_send: bool,
    pub can_delete: bool,
}

/// What a person can do with a queued message, named by the option they
/// chose on its interaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    SendNow,
    Delete,
}
impl Action {
    pub fn parse(option: &str) -> Option<Self> {
        match option {
            SEND_NOW => Some(Self::SendNow),
            DELETE => Some(Self::Delete),
            _ => None,
        }
    }
}

impl QueuedMessage {
    /// A message an app holds in its own queue, as the app's store names
    /// it. `source` is the app's id for the message. `token` is what the
    /// row's identity follows from: when it changes (an edit), the row gets
    /// a new interaction id, and an action rendered for the old row finds
    /// nothing. `actionable` offers both row actions.
    pub(crate) fn held(
        provider: Provider,
        position: usize,
        source: &str,
        token: &str,
        text: String,
        actionable: bool,
    ) -> Self {
        Self {
            provider,
            id: format!(
                "queued:{position:03}:{}",
                hex::encode(Sha256::digest(token))
            ),
            source_id: format!("{}:{source}", provider.as_str()),
            client_source_id: None,
            text,
            can_send: actionable,
            can_delete: actionable,
        }
    }
    fn identities(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.source_id.as_str()).chain(self.client_source_id.as_deref())
    }
    #[cfg(test)]
    pub(crate) fn test(source_id: &str, text: &str) -> Self {
        Self {
            provider: crate::codex::PROVIDER,
            id: format!("queued:000:{source_id}"),
            source_id: source_id.into(),
            client_source_id: None,
            text: text.into(),
            can_send: true,
            can_delete: true,
        }
    }
    pub fn interaction(&self, session: &str) -> PendingInteraction {
        PendingInteraction {
            id: self.id.clone(),
            session: session.into(),
            kind: KIND.into(),
            prompt: if self.text.is_empty() {
                "Message with attachments".into()
            } else {
                let preview = self.provider.driver().display_prompt(&self.text);
                crate::text::clip(&preview, 8192)
            },
            optional: true,
            options: self.offered().map(|(option, ..)| option.into()).collect(),
            actions: self
                .offered()
                .map(|(option, key, role)| action(option, key, role))
                .collect(),
            ..Default::default()
        }
    }

    /// The options this message offers now, with their labels and roles.
    fn offered(&self) -> impl Iterator<Item = (&'static str, muster_i18n::Key, Role)> {
        [
            (
                self.can_send,
                SEND_NOW,
                k::interactions::QUEUE_SEND_NOW,
                Role::Normal,
            ),
            (
                self.can_delete,
                DELETE,
                k::interactions::QUEUE_DELETE,
                Role::Destructive,
            ),
        ]
        .into_iter()
        .filter(|&(offered, ..)| offered)
        .map(|(_, option, key, role)| (option, key, role))
    }
}

/// An option Muster wrote, as a shell shows it (archived ADR 0412 slice 3b): the id
/// is the option string AgentRespond carries; the label is catalog text.
pub(crate) fn action(
    option: &str,
    label: muster_i18n::Key,
    role: Role,
) -> muster_proto::v1::InteractionAction {
    let (label, label_text) = crate::display_text::keyed(label, &[]).split();
    muster_proto::v1::InteractionAction {
        id: option.into(),
        label,
        role: role as i32,
        label_text,
    }
}

/// The global state key of the app's local follow-up queue.
const QUEUE_KEY: &str = "queued-follow-ups";

type CachedQueueState = (
    PathBuf,
    crate::codex_global_state::Stamp,
    HashMap<String, Vec<QueuedMessage>>,
);
#[derive(Default)]
pub struct Reader {
    cached: Option<CachedQueueState>,
    claude: HashMap<PathBuf, ClaudeQueue>,
}

impl Reader {
    /// The local follow-up queues in the app's global state, by session
    /// (`codex_global_state`: its SQLite store, else its older JSON).
    pub fn read(&mut self, home: &Path) -> Result<&HashMap<String, Vec<QueuedMessage>>, Error> {
        use crate::codex_global_state::{Key, Scope};
        let stamp = crate::codex_global_state::stamp(home);
        if stamp.is_empty() {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::CANNOT_READ_NATIVE_MESSAGE_QUEUE
            )));
        }
        if !self
            .cached
            .as_ref()
            .is_some_and(|(h, s, _)| h == home && *s == stamp)
        {
            let state =
                crate::codex_global_state::read(home, Scope::Global, &[Key::Exact(QUEUE_KEY)])?;
            let queues = parse(state.get(QUEUE_KEY))?;
            self.cached = Some((home.to_owned(), stamp, queues));
        }
        Ok(&self.cached.as_ref().unwrap().2)
    }
}

/// Claude persists enqueue/dequeue/remove events in its session transcript.
/// Read them incrementally; never reconstruct acceptance from an AX click.
struct ClaudeQueue {
    tail: crate::transcript::Tail,
    pending: Vec<ClaudeSlot>,
    /// The slot the last queue operation dequeued, until another follows.
    dequeued: Option<ClaudeSlot>,
}

/// A slot in Claude's queue: where it was enqueued, its text (an image-only
/// prompt has none) and how urgently Claude dequeues it.
struct ClaudeSlot {
    offset: u64,
    text: Option<String>,
    priority: ClaudePriority,
}

/// Claude's queue priorities, most urgent first. The records omit them.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ClaudePriority {
    Now,
    Next,
    Later,
}

pub(crate) fn read_claude(
    reader: &mut Reader,
    path: &Path,
    session: &str,
) -> Result<Vec<QueuedMessage>, Error> {
    if reader.claude.len() >= 64 && !reader.claude.contains_key(path) {
        reader.claude.clear();
    }
    let state = reader
        .claude
        .entry(path.into())
        .or_insert_with(|| ClaudeQueue {
            tail: crate::transcript::Tail::new(path),
            pending: Vec::new(),
            dequeued: None,
        });
    let read = state.tail.read().map_err(|e| Error::Io(e.to_string()))?;
    if read.truncated {
        state.pending.clear();
        state.dequeued = None;
    }
    for (offset, record) in read.records {
        if record["type"] != "queue-operation"
            || record["isSidechain"] == true
            || record["sessionId"].as_str() != Some(session)
        {
            continue;
        }
        let dequeued = state.dequeued.take();
        match record["operation"].as_str() {
            Some("enqueue") => {
                // Keep slots without user text: their dequeue must not remove
                // the next visible prompt. Wrapped notifications and peer
                // prompts enqueue as `later`, a person's prompt (with or
                // without text) as `next`.
                let text = record["content"].as_str().map(str::to_owned);
                let mut priority = if text.as_deref().is_some_and(crate::text::is_wrapper) {
                    ClaudePriority::Later
                } else {
                    ClaudePriority::Next
                };
                // Send now dequeues its prompt and at once enqueues it again
                // as `now`. A dequeue counted against another slot gives
                // that slot back.
                if let (Some(dequeued), Some(text)) = (dequeued, text.as_deref()) {
                    if dequeued.text.as_deref() == Some(text) {
                        priority = ClaudePriority::Now;
                    } else if let Some(index) = state
                        .pending
                        .iter()
                        .position(|slot| slot.text.as_deref() == Some(text))
                    {
                        state.pending.remove(index);
                        let at = state
                            .pending
                            .partition_point(|slot| slot.offset < dequeued.offset);
                        state.pending.insert(at, dequeued);
                        priority = ClaudePriority::Now;
                    }
                }
                state.pending.push(ClaudeSlot {
                    offset,
                    text,
                    priority,
                });
            }
            Some("dequeue") => {
                // Claude dequeues its most urgent slot first, oldest first
                // within a priority.
                if let Some(index) =
                    (0..state.pending.len()).min_by_key(|&i| (state.pending[i].priority, i))
                {
                    state.dequeued = Some(state.pending.remove(index));
                }
            }
            Some("remove") => {
                // An image prompt enqueues without text but may be removed
                // with it; an unmatched remove retires such a slot instead.
                let text = record["content"].as_str();
                if let Some(index) = state
                    .pending
                    .iter()
                    .position(|slot| text.is_some() && slot.text.as_deref() == text)
                    .or_else(|| state.pending.iter().position(|slot| slot.text.is_none()))
                {
                    state.pending.remove(index);
                }
            }
            _ => {}
        }
    }
    if state.pending.len() > 256 {
        return Err(Error::Unavailable(crate::display!(
            agent_errors::CLAUDE_QUEUE_EXCEEDS_READ_LIMIT
        )));
    }
    Ok(state
        .pending
        .iter()
        .enumerate()
        .filter_map(|(index, ClaudeSlot { offset, text, .. })| {
            let text = text.as_ref()?;
            if text.trim().is_empty() || crate::text::is_wrapper(text) {
                return None;
            }
            let hash = hex::encode(Sha256::digest(format!("{session}:{offset}:{text}")));
            Some(QueuedMessage {
                provider: crate::claude::PROVIDER,
                id: format!("queued:{index:03}:{hash}"),
                source_id: format!("claude:{session}:{offset}"),
                client_source_id: None,
                text: text.clone(),
                // The conversation shows it with its own Send now and
                // Cancel and edit controls.
                can_send: true,
                can_delete: true,
            })
        })
        .collect())
}

/// The current app-server keeps its queue in SQLite (including uncheckpointed WAL).
pub fn read_session(
    reader: &mut Reader,
    home: &Path,
    session: &str,
) -> Result<Vec<QueuedMessage>, Error> {
    read_in_pass(reader, home, session, &mut Poll::default())
}

/// One synchronous poll of the open sessions. Only the read-only handle
/// and compiled SQL are reused, never a transaction or any result rows.
/// Explicit reads and delivery checks always start a new pass.
#[derive(Default)]
pub(crate) struct Poll {
    server: Option<(
        PathBuf,
        Option<crate::recency::FileStamp>,
        rusqlite::Connection,
    )>,
}

impl Poll {
    fn open(&mut self, path: &Path) -> Result<&rusqlite::Connection, Error> {
        // Unix stamps include the device and inode. Without that evidence
        // reopen as before, even for an identical length and timestamp.
        let stamp = crate::recency::FileStamp::read(path);
        let same = cfg!(unix)
            && stamp.is_some()
            && self
                .server
                .as_ref()
                .is_some_and(|(p, old, _)| p == path && *old == stamp);
        if !same {
            self.server = None;
            let db = rusqlite::Connection::open_with_flags(
                path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .map_err(|_| {
                Error::Unavailable(crate::display!(
                    agent_errors::CANNOT_READ_NATIVE_SERVER_QUEUE
                ))
            })?;
            db.busy_timeout(std::time::Duration::from_millis(100))
                .map_err(|e| Error::Unavailable(e.to_string().into()))?;
            self.server = Some((path.to_owned(), stamp, db));
        }
        Ok(&self.server.as_ref().unwrap().2)
    }
}

pub(crate) fn read_in_pass(
    reader: &mut Reader,
    home: &Path,
    session: &str,
    pass: &mut Poll,
) -> Result<Vec<QueuedMessage>, Error> {
    let mut result = if crate::codex_global_state::exists(home) {
        reader.read(home)?.get(session).cloned().unwrap_or_default()
    } else {
        Vec::new()
    };
    let path = home.join("queue_1.sqlite");
    if path.exists() {
        let db = pass.open(&path)?;
        let mut query = db.prepare_cached("SELECT id, payload_json FROM queued_items WHERE thread_id=?1 ORDER BY queue_order, created_at_ms, id LIMIT 257")
            .map_err(|_| Error::Unavailable(crate::display!(agent_errors::NATIVE_SERVER_QUEUE_FORMAT_UNAVAILABLE)))?;
        let rows = query
            .query_map([session], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| Error::Unavailable(e.to_string().into()))?;
        let mut server = Vec::new();
        let mut bytes_read = 0;
        for row in rows {
            let (id, json) = row.map_err(|e| Error::Unavailable(e.to_string().into()))?;
            bytes_read += json.len();
            if json.len() > 4 * 1024 * 1024 || bytes_read > 16 * 1024 * 1024 || server.len() >= 256
            {
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::NATIVE_SERVER_QUEUE_EXCEEDS_READ_LIMIT
                )));
            }
            let payload: Value = serde_json::from_str(&json).map_err(|_| {
                Error::Unavailable(crate::display!(
                    agent_errors::CANNOT_DECODE_NATIVE_QUEUED_MESSAGE
                ))
            })?;
            let input = payload["input"].as_array().ok_or_else(|| {
                Error::Unavailable(crate::display!(
                    agent_errors::UNSUPPORTED_NATIVE_QUEUED_INPUT
                ))
            })?;
            let text = input
                .iter()
                .filter_map(input_text)
                .collect::<Vec<_>>()
                .join("\n");
            let client = payload["clientUserMessageId"]
                .as_str()
                .or_else(|| payload["client_user_message_id"].as_str())
                .filter(|id| !id.is_empty());
            if client.is_some_and(|id| result.iter().any(|m| m.source_id == format!("local:{id}")))
            {
                continue;
            }
            let token = serde_json::to_vec(&(session, &id, &payload))
                .map_err(|e| Error::Unavailable(e.to_string().into()))?;
            server.push(QueuedMessage {
                provider: crate::codex::PROVIDER,
                source_id: format!("server:{id}"),
                client_source_id: client.map(|id| format!("local:{id}")),
                id: format!(
                    "queued:{:03}:{}",
                    server.len(),
                    hex::encode(Sha256::digest(token))
                ),
                can_send: !text.trim().is_empty(),
                can_delete: !text.trim().is_empty(),
                text,
            });
        }
        // The native view displays server items before local deferred submissions.
        server.append(&mut result);
        result = server;
    }
    for (index, message) in result.iter_mut().enumerate() {
        let hash = message.id.rsplit(':').next().unwrap();
        message.id = format!("queued:{index:03}:{hash}");
    }
    Ok(result)
}

fn input_text(input: &Value) -> Option<String> {
    if !matches!(input["type"].as_str(), Some("text" | "input_text")) {
        return None;
    }
    let text = input["text"].as_str()?;
    if let Some(elements) = input["text_elements"].as_array().filter(|v| v.len() == 1) {
        let e = &elements[0];
        if e["byteRange"]["start"] == 0
            && e["byteRange"]["end"].as_u64() == Some(text.len() as u64)
            && let Some(json) = e["placeholder"]
                .as_str()
                .and_then(|p| p.strip_prefix("codex-untrusted-app-input:"))
            && let Ok(app) = serde_json::from_str::<Value>(json)
            && let Some(message) = app["message"]["text"].as_str()
        {
            return Some(message.to_owned());
        }
    }
    Some(text.into())
}

/// A newly persisted queue item is acceptance, not model execution/completion.
#[derive(Clone)]
pub struct Admission {
    provider: Provider,
    before: HashSet<String>,
    text: String,
    source: Source,
}
impl Admission {
    pub fn new(source: Source, provider: &str, text: &str) -> Result<Self, Error> {
        let provider = Provider::parse(provider)
            .ok_or_else(|| Error::Invalid(crate::display!(agent_errors::UNKNOWN_QUEUE_PROVIDER)))?;
        let before = source()?
            .iter()
            .flat_map(|m| m.identities().map(str::to_owned))
            .collect();
        Ok(Self {
            provider,
            before,
            text: text.trim_end().into(),
            source,
        })
    }
    pub fn confirmed(&self) -> bool {
        (self.source)().is_ok_and(|items| {
            items
                .iter()
                .filter(|m| {
                    !m.identities().any(|id| self.before.contains(id))
                        && crate::receipt::text_matches(self.provider, &self.text, &m.text)
                })
                .count()
                == 1
        })
    }
}

/// The app's `queued-follow-ups` value, by session.
fn parse(raw: Option<&Value>) -> Result<HashMap<String, Vec<QueuedMessage>>, Error> {
    let invalid = || {
        Error::Unavailable(crate::display!(
            agent_errors::NATIVE_MESSAGE_QUEUE_FORMAT_UNAVAILABLE
        ))
    };
    let Some(raw) = raw else {
        return Ok(HashMap::new());
    };
    let queues = raw.as_object().ok_or_else(invalid)?;
    let mut result = HashMap::new();
    for (session, entries) in queues {
        let entries = entries.as_array().ok_or_else(invalid)?;
        if entries.len() > 256 {
            return Err(invalid());
        }
        let mut ids = HashSet::new();
        let mut messages = Vec::new();
        for (position, entry) in entries.iter().enumerate() {
            let id = entry["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(invalid)?;
            if !ids.insert(id) {
                return Err(invalid());
            }
            let text = entry["text"].as_str().ok_or_else(invalid)?;
            let context = entry
                .get("context")
                .filter(|v| v.is_object())
                .ok_or_else(invalid)?;
            // Queues for a different execution host are not local desktop actions.
            let host = entry["submission"]["hostId"].as_str();
            if host.is_some_and(|h| h != "local") {
                continue;
            }
            let status = entry["submission"]["status"].as_str();
            let can_delete = status.is_none_or(|s| s == "queued") && !text.trim().is_empty();
            let can_send = entry["canSendNow"] != false && can_delete;
            // Editing text or attachments invalidates previously rendered actions.
            let token = serde_json::to_vec(&(session, id, text, context)).map_err(|_| invalid())?;
            messages.push(QueuedMessage {
                provider: crate::codex::PROVIDER,
                source_id: format!("local:{id}"),
                client_source_id: None,
                id: format!(
                    "queued:{position:03}:{}",
                    hex::encode(Sha256::digest(token))
                ),
                text: text.into(),
                can_send,
                can_delete,
            });
        }
        result.insert(session.clone(), messages);
    }
    Ok(result)
}

pub fn selected<'a>(
    messages: &'a [QueuedMessage],
    id: &str,
    action: Action,
) -> Result<&'a QueuedMessage, Error> {
    let message = messages.iter().find(|m| m.id == id).ok_or_else(|| {
        Error::NotFound(crate::display!(
            agent_errors::QUEUED_MESSAGE_CHANGED_ALREADY_SENT
        ))
    })?;
    match action {
        Action::SendNow if !message.can_send => {
            return Err(Error::Conflict(crate::display!(
                agent_errors::QUEUED_MESSAGE_CANNOT_SENT_NOW
            )));
        }
        Action::Delete if !message.can_delete => {
            return Err(Error::Conflict(crate::display!(
                agent_errors::QUEUED_MESSAGE_CANNOT_DELETED
            )));
        }
        _ => {}
    }
    if messages
        .iter()
        .filter(|m| normalize(&m.text) == normalize(&message.text))
        .count()
        != 1
    {
        return Err(Error::Conflict(crate::display!(
            agent_errors::IDENTICAL_QUEUED_MESSAGES_CANNOT_UNIQUELY
        )));
    }
    Ok(message)
}

/// A deleted message has left the provider's queue: no item carries its
/// identity any more. Leaving is not deletion by itself, since a turn may
/// take the message in the meantime; the send receipt for its text tells
/// the two apart.
pub struct Removal {
    identities: Vec<String>,
    source: Source,
}
impl Removal {
    pub fn new(source: Source, message: &QueuedMessage) -> Self {
        Self {
            identities: message.identities().map(str::to_owned).collect(),
            source,
        }
    }
    pub fn removed(&self) -> bool {
        (self.source)().is_ok_and(|items| {
            !items.iter().any(|m| {
                m.identities()
                    .any(|id| self.identities.iter().any(|i| i == id))
            })
        })
    }
}

/// Whether a composer value is the text a delete returned to it, and so
/// Muster's to empty again; anything else there is the person's draft.
pub fn returned_to_composer(value: &str, text: &str) -> bool {
    !text.trim().is_empty() && normalize(value) == normalize(text)
}

pub fn ordered_interactions(items: &[PendingInteraction]) -> Vec<PendingInteraction> {
    let mut queued: Vec<_> = items.iter().filter(|i| i.kind == KIND).cloned().collect();
    queued.sort_by(|a, b| a.id.cmp(&b.id));
    items
        .iter()
        .filter(|i| i.kind != KIND)
        .cloned()
        .chain(queued)
        .collect()
}

/// Display accounting only: a clipped preview may describe an admitted send,
/// but it must never settle a receipt or release an unconfirmed-write latch.
/// Both comparisons preserve submitted literal Markdown; only the observed
/// Codex representation is eligible for equal-label URL unwrapping.
pub fn display_matches(provider: Option<Provider>, submitted: &str, preview: &str) -> bool {
    let submitted = normalize(submitted);
    let matches = |preview: &str| {
        let preview = normalize(preview);
        match preview.strip_suffix('…') {
            Some(prefix) if !prefix.is_empty() => submitted.starts_with(prefix),
            _ => submitted == preview,
        }
    };
    if matches(preview) {
        return true;
    }
    if provider != Some(crate::codex::PROVIDER) {
        return false;
    }
    let links = crate::receipt::unwrap_url_links(preview);
    let plain = crate::codex::composer_plain(preview);
    matches(&links)
        || matches(&crate::codex::display_prompt(&links))
        || matches(&plain)
        || matches(&crate::receipt::unwrap_url_links(&plain))
}

pub fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codex_global_state::fixture::Backend;

    /// A queued message's options go out as actions too: the id is the
    /// option AgentRespond carries, the label is catalog text and Delete is
    /// destructive (archived ADR 0412 slice 3b).
    #[test]
    fn queue_options_are_actions_a_shell_can_show_in_its_language() {
        let shown = QueuedMessage::test("codex:1", "run the tests").interaction("s");
        assert_eq!(shown.options, [SEND_NOW, DELETE]);
        let ids: Vec<&str> = shown.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, shown.options);
        assert_eq!(
            shown.actions[0].label,
            muster_i18n::t!(interactions::QUEUE_SEND_NOW)
        );
        assert_eq!(shown.actions[0].role, Role::Normal as i32);
        assert_eq!(shown.actions[1].role, Role::Destructive as i32);
        assert!(shown.actions.iter().all(|a| a.label_text.is_some()));
    }
    fn item(id: &str, text: &str) -> Value {
        serde_json::json!({"id":id,"text":text,"context":{"prompt":text}})
    }
    /// The local queues a home with `state` in `backend`'s format has.
    fn queues(
        backend: Backend,
        state: &Value,
    ) -> Result<HashMap<String, Vec<QueuedMessage>>, Error> {
        let dir = tempfile::tempdir().unwrap();
        backend.write(dir.path(), state);
        Reader::default().read(dir.path()).cloned()
    }
    #[test]
    fn formatted_queue_admission_preserves_identity_uniqueness_and_full_text() {
        const SUBMITTED: &str = "Read https://example.com/plan";
        const FORMATTED: &str = "Read [https://example.com/plan](https://example.com/plan)";
        for provider in ["codex", "claude", "deepseek"] {
            let items = Arc::new(std::sync::Mutex::new(vec![QueuedMessage::test(
                "old", "before",
            )]));
            let failed = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (current, failure) = (items.clone(), failed.clone());
            let source: Source = Arc::new(move || {
                if failure.load(std::sync::atomic::Ordering::SeqCst) {
                    Err(Error::Unavailable("queue unavailable".into()))
                } else {
                    Ok(current.lock().unwrap().clone())
                }
            });
            let admission = Admission::new(source.clone(), provider, SUBMITTED).unwrap();
            items.lock().unwrap()[0].text = FORMATTED.into();
            assert!(!admission.confirmed(), "an edited old item cannot confirm");
            for text in [
                "Read [https://example.com/plan](https://example.com/other)",
                "Read [https://example.com/plan](https://example.com/plan) extra",
                "Read https://example.com/…",
                "Read  https://example.com/plan",
                "Read `[https://example.com/plan](https://example.com/plan)`",
            ] {
                items.lock().unwrap().truncate(1);
                items.lock().unwrap().push(QueuedMessage::test("new", text));
                assert!(!admission.confirmed(), "{provider}: {text}");
            }
            items.lock().unwrap()[1].text = FORMATTED.into();
            assert_eq!(admission.confirmed(), provider == "codex");
            items.lock().unwrap()[1].text = SUBMITTED.into();
            assert!(admission.confirmed());
            items
                .lock()
                .unwrap()
                .push(QueuedMessage::test("duplicate", SUBMITTED));
            assert!(!admission.confirmed(), "two new matches are ambiguous");
            items.lock().unwrap().pop();
            failed.store(true, std::sync::atomic::Ordering::SeqCst);
            assert!(!admission.confirmed());
            assert!(Admission::new(source, provider, SUBMITTED).is_err());
            failed.store(false, std::sync::atomic::Ordering::SeqCst);
            items.lock().unwrap().clear();
            assert!(!admission.confirmed(), "queue removal is not evidence");
        }
    }

    #[test]
    fn formatted_local_and_server_queue_items_confirm_without_a_transcript() {
        // No local store: the server queue.
        for local in [None, Some(Backend::Json), Some(Backend::Sqlite)] {
            let server = local.is_none();
            let dir = tempfile::tempdir().unwrap();
            let db = if server {
                let db = rusqlite::Connection::open(dir.path().join("queue_1.sqlite")).unwrap();
                db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE queued_items (id TEXT, thread_id TEXT, payload_json TEXT, queue_order INTEGER, created_at_ms INTEGER);").unwrap();
                Some(db)
            } else {
                None
            };
            let home = dir.path().to_owned();
            let reader = std::sync::Mutex::new(Reader::default());
            let source: Source =
                Arc::new(move || read_session(&mut reader.lock().unwrap(), &home, "s"));
            let admission =
                Admission::new(source.clone(), "codex", "Read https://example.com/plan").unwrap();
            let text = "Read [https://example.com/plan](https://example.com/plan)";
            if let Some(db) = db.as_ref() {
                let payload = serde_json::json!({"input":[{"type":"text","text":text}]});
                db.execute(
                    "INSERT INTO queued_items VALUES ('new','other',?1,0,0)",
                    [payload.to_string()],
                )
                .unwrap();
                assert!(!admission.confirmed(), "another session cannot confirm");
                db.execute(
                    "INSERT INTO queued_items VALUES ('new','s',?1,0,0)",
                    [payload.to_string()],
                )
                .unwrap();
            } else if let Some(backend) = local {
                let state = serde_json::json!({"queued-follow-ups":{"s":[item("new",text)]}});
                backend.write(dir.path(), &state);
            }
            assert!(admission.confirmed());
            let before_existing =
                Admission::new(source, "codex", "Read https://example.com/plan").unwrap();
            assert!(
                !before_existing.confirmed(),
                "already queued is not newly accepted"
            );
        }
    }

    /// A prompt queued while a turn runs keeps the composer's Markdown
    /// escapes in the server queue; only the new item for this thread with
    /// the same decoded text confirms.
    #[test]
    fn an_escaped_server_queue_item_confirms_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = rusqlite::Connection::open(dir.path().join("queue_1.sqlite")).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE queued_items (id TEXT, thread_id TEXT, payload_json TEXT, queue_order INTEGER, created_at_ms INTEGER);").unwrap();
        let home = dir.path().to_owned();
        let reader = std::sync::Mutex::new(Reader::default());
        let source: Source =
            Arc::new(move || read_session(&mut reader.lock().unwrap(), &home, "s"));
        let text = "Check `ls -la`\n\n- then report";
        let admission = Admission::new(source.clone(), "codex", text).unwrap();
        let insert = |id: &str, thread: &str, text: &str| {
            let payload = serde_json::json!({"input":[{"type":"text","text":text}]}).to_string();
            db.execute(
                "INSERT INTO queued_items VALUES (?1,?2,?3,0,0)",
                [id, thread, payload.as_str()],
            )
            .unwrap();
        };
        let encoded = "Check \\`ls -la\\`\\\n\\\n\\- then report";
        insert("other", "t", encoded);
        assert!(!admission.confirmed(), "another thread cannot confirm");
        insert("partial", "s", "Check \\`ls -la\\`");
        assert!(!admission.confirmed(), "a different prompt cannot confirm");
        insert("new", "s", encoded);
        assert!(admission.confirmed());
        let claude = Admission::new(source.clone(), "claude", text).unwrap();
        insert("again", "s", encoded);
        assert!(!claude.confirmed(), "Claude text is compared exactly");
        let baseline = Admission::new(source, "codex", text).unwrap();
        assert!(
            !baseline.confirmed(),
            "already queued is not newly accepted"
        );
    }

    #[test]
    fn migration_of_an_existing_local_item_is_not_a_new_receipt() {
        for (client_key, backend) in ["clientUserMessageId", "client_user_message_id"]
            .into_iter()
            .flat_map(|key| Backend::ALL.map(|backend| (key, backend)))
        {
            let dir = tempfile::tempdir().unwrap();
            let text = "Read https://example.com/plan";
            backend.write(
                dir.path(),
                &serde_json::json!({"queued-follow-ups":{"s":[item("old-client",text)]}}),
            );
            let db = rusqlite::Connection::open(dir.path().join("queue_1.sqlite")).unwrap();
            db.execute_batch("CREATE TABLE queued_items (id TEXT, thread_id TEXT, payload_json TEXT, queue_order INTEGER, created_at_ms INTEGER);").unwrap();
            let home = dir.path().to_owned();
            let reader = std::sync::Mutex::new(Reader::default());
            let source: Source =
                Arc::new(move || read_session(&mut reader.lock().unwrap(), &home, "s"));
            let admission = Admission::new(source.clone(), "codex", text).unwrap();
            let payload = |client: &str| {
                serde_json::json!({(client_key):client, "input":[{"type":"text","text":"Read [https://example.com/plan](https://example.com/plan)"}]}).to_string()
            };
            db.execute(
                "INSERT INTO queued_items VALUES ('server-old','s',?1,0,0)",
                [payload("old-client")],
            )
            .unwrap();
            assert_eq!(
                source().unwrap().len(),
                1,
                "local/server views of one item are deduplicated"
            );
            backend.write(dir.path(), &serde_json::json!({"queued-follow-ups":{}}));
            assert!(
                !admission.confirmed(),
                "an old local item migrated, nothing new was accepted"
            );
            // A fresh item has both a new physical and a new client identity.
            db.execute(
                "INSERT INTO queued_items VALUES ('server-new','s',?1,1,0)",
                [payload("new-client")],
            )
            .unwrap();
            assert!(admission.confirmed());
            let baseline = Admission::new(source, "codex", text).unwrap();
            db.execute(
                "UPDATE queued_items SET payload_json=?1 WHERE id='server-new'",
                [payload("edited-client")],
            )
            .unwrap();
            assert!(
                !baseline.confirmed(),
                "changing client metadata does not bypass the old physical identity"
            );
        }
    }

    #[test]
    fn formatted_preview_matching_is_display_only_and_provider_scoped() {
        let formatted = "Read [https://example.com/plan](https://example.com/plan) then…";
        assert!(display_matches(
            Some(crate::codex::PROVIDER),
            "Read https://example.com/plan then review it",
            formatted
        ));
        assert!(!display_matches(
            Some(crate::claude::PROVIDER),
            "Read https://example.com/plan then review it",
            formatted
        ));
        assert!(!display_matches(
            None,
            "Read https://example.com/plan then review it",
            formatted
        ));
        assert!(!display_matches(
            Some(crate::codex::PROVIDER),
            "Read https://example.com/plan then review it",
            "Read [https://example.com/plan](https://example.com/other) then…"
        ));
        assert!(
            display_matches(Some(crate::codex::PROVIDER), formatted, formatted),
            "literal submitted Markdown remains literal"
        );
        assert!(
            !crate::receipt::text_matches(
                crate::codex::PROVIDER,
                "Read https://example.com/plan then review it",
                formatted
            ),
            "a preview must never become a receipt"
        );
    }

    #[test]
    fn claude_queue_tracks_fifo_removals_partial_records_and_rewrites() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let mut f = std::fs::File::create(&path).unwrap();
        let row = |op: &str, text: Option<&str>| {
            serde_json::json!({
                "type":"queue-operation", "sessionId":"s", "operation":op, "content":text
            })
        };
        for value in [
            row("enqueue", None),
            row("enqueue", Some("one")),
            row("enqueue", Some("two")),
        ] {
            writeln!(f, "{value}").unwrap();
        }
        let mut reader = Reader::default();
        let q = read_claude(&mut reader, &path, "s").unwrap();
        assert_eq!(
            q.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            ["one", "two"]
        );
        // The conversation's own row controls send it now or take it back.
        assert!(
            q.iter()
                .all(|m| m.interaction("s").options == [SEND_NOW, DELETE])
        );
        assert_eq!(read_claude(&mut reader, &path, "s").unwrap(), q);
        let reader = Arc::new(std::sync::Mutex::new(reader));
        let source: Source = {
            let (reader, path) = (reader.clone(), path.clone());
            Arc::new(move || read_claude(&mut reader.lock().unwrap(), &path, "s"))
        };
        let (one, two) = (
            Removal::new(source.clone(), &q[0]),
            Removal::new(source, &q[1]),
        );
        assert!(!one.removed() && !two.removed());
        writeln!(f, "{}", row("dequeue", None)).unwrap();
        writeln!(f, "{}", row("remove", Some("two"))).unwrap();
        // The same text queued again later is a new item, not the removed one.
        writeln!(f, "{}", row("enqueue", Some("two"))).unwrap();
        assert!(two.removed() && !one.removed());
        writeln!(f, "{}", row("remove", Some("two"))).unwrap();
        drop((one, two));
        let mut reader = Arc::try_unwrap(reader).ok().unwrap().into_inner().unwrap();
        assert_eq!(read_claude(&mut reader, &path, "s").unwrap()[0].text, "one");
        // A partial event must not retire a pending message yet.
        write!(f, "{}", row("dequeue", None)).unwrap();
        assert_eq!(read_claude(&mut reader, &path, "s").unwrap().len(), 1);
        writeln!(f).unwrap();
        assert!(read_claude(&mut reader, &path, "s").unwrap().is_empty());
        std::fs::write(&path, format!("{}\n", row("enqueue", Some("new")))).unwrap();
        assert_eq!(read_claude(&mut reader, &path, "s").unwrap()[0].text, "new");
    }

    #[test]
    fn claude_queue_dequeues_prompts_before_notifications_and_retires_image_slots() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let mut f = std::fs::File::create(&path).unwrap();
        let row = |op: &str, text: Option<&str>| {
            serde_json::json!({
                "type":"queue-operation", "sessionId":"s", "operation":op, "content":text
            })
        };
        let notice = "<task-notification>\n<task-id>example</task-id>\n</task-notification>";
        // A prompt queued behind a notification is delivered first; the
        // notification is then absorbed mid-turn.
        for value in [
            row("enqueue", Some(notice)),
            row("enqueue", Some("Run the example again")),
            row("dequeue", None),
            row("remove", Some(notice)),
        ] {
            writeln!(f, "{value}").unwrap();
        }
        let mut reader = Reader::default();
        assert!(read_claude(&mut reader, &path, "s").unwrap().is_empty());
        // Later prompts are not shifted by an earlier misattribution.
        for value in [
            row("enqueue", Some("Clean up the build")),
            row("dequeue", None),
        ] {
            writeln!(f, "{value}").unwrap();
        }
        assert!(read_claude(&mut reader, &path, "s").unwrap().is_empty());
        // An image prompt enqueues without text and may be removed with it.
        for value in [
            row("enqueue", None),
            row("enqueue", Some("Second prompt")),
            row("remove", Some("[Image #1] Compare these")),
        ] {
            writeln!(f, "{value}").unwrap();
        }
        let q = read_claude(&mut reader, &path, "s").unwrap();
        assert_eq!(
            q.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            ["Second prompt"]
        );
        writeln!(f, "{}", row("dequeue", None)).unwrap();
        assert!(read_claude(&mut reader, &path, "s").unwrap().is_empty());
        // Send now on the newer of two prompts: Claude dequeues it, enqueues
        // it again as `now` and dequeues it; the older one is absorbed later.
        for value in [
            row("enqueue", Some("Use the other browser")),
            row("enqueue", Some("Check it there")),
            row("dequeue", None),
            row("enqueue", Some("Check it there")),
        ] {
            writeln!(f, "{value}").unwrap();
        }
        let texts = |reader: &mut Reader| {
            read_claude(reader, &path, "s")
                .unwrap()
                .into_iter()
                .map(|m| m.text)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            texts(&mut reader),
            ["Use the other browser", "Check it there"]
        );
        writeln!(f, "{}", row("dequeue", None)).unwrap();
        assert_eq!(texts(&mut reader), ["Use the other browser"]);
        writeln!(f, "{}", row("remove", Some("Use the other browser"))).unwrap();
        assert!(texts(&mut reader).is_empty());
        // Send now on the older one: the dequeue was already counted
        // against it, and its new slot still goes first.
        for value in [
            row("enqueue", Some("First")),
            row("enqueue", Some("Second")),
            row("dequeue", None),
            row("enqueue", Some("First")),
            row("dequeue", None),
        ] {
            writeln!(f, "{value}").unwrap();
        }
        assert_eq!(texts(&mut reader), ["Second"]);
    }

    #[cfg(unix)]
    #[test]
    fn one_poll_sees_new_wal_commits_and_replaced_databases() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("queue_1.sqlite");
        let schema = "CREATE TABLE queued_items (id TEXT, thread_id TEXT, payload_json TEXT, queue_order INTEGER, created_at_ms INTEGER);";
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL").unwrap();
        db.execute_batch(schema).unwrap();
        let mut reader = Reader::default();
        let mut poll = Poll::default();
        let read = |reader: &mut Reader, pass: &mut Poll, id| {
            read_in_pass(reader, dir.path(), id, pass).unwrap()
        };
        assert!(read(&mut reader, &mut poll, "s").is_empty());
        let before = poll.open(&path).unwrap();
        before.execute_batch("PRAGMA cache_size=37").unwrap();
        assert!(before.is_autocommit());
        assert!(before.execute("DELETE FROM queued_items", []).is_err());
        let payload = serde_json::json!({"input":[{"type":"text","text":"example"}]});
        db.execute(
            "INSERT INTO queued_items VALUES ('a','s',?1,0,0)",
            [payload.to_string()],
        )
        .unwrap();
        assert!(read(&mut reader, &mut poll, "other").is_empty());
        assert_eq!(read(&mut reader, &mut poll, "s")[0].text, "example");
        let after = poll.open(&path).unwrap();
        assert_eq!(
            after
                .query_row("PRAGMA cache_size", [], |row| row.get::<_, i32>(0))
                .unwrap(),
            37
        );
        assert!(after.is_autocommit());
        // Replace a closed rollback-mode file independently of the WAL pair.
        drop(poll);
        drop(db);
        let mut poll = Poll::default();
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch("PRAGMA journal_mode=DELETE").unwrap();
        drop(db);
        assert_eq!(read(&mut reader, &mut poll, "s").len(), 1);
        let replacement = dir.path().join("replacement");
        rusqlite::Connection::open(&replacement)
            .unwrap()
            .execute_batch(schema)
            .unwrap();
        std::fs::rename(replacement, path).unwrap();
        assert!(read(&mut reader, &mut poll, "s").is_empty());
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "manual timing of an idle multi-session poll"]
    fn measure_queue_poll() {
        let dir = tempfile::tempdir().unwrap();
        let db = rusqlite::Connection::open(dir.path().join("queue_1.sqlite")).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE queued_items (id TEXT, thread_id TEXT, payload_json TEXT, queue_order INTEGER, created_at_ms INTEGER);").unwrap();
        let sessions: Vec<_> = (0..32).map(|n| format!("example-{n}")).collect();
        let mut reader = Reader::default();
        for reuse in [false, true] {
            let start = std::time::Instant::now();
            for _ in 0..40 {
                let mut pass = Poll::default();
                for id in &sessions {
                    let result = if reuse {
                        read_in_pass(&mut reader, dir.path(), id, &mut pass)
                    } else {
                        read_session(&mut reader, dir.path(), id)
                    };
                    assert!(result.unwrap().is_empty());
                }
            }
            eprintln!(
                "32 sessions, 40 polls, reuse={reuse} elapsed_ms={}",
                start.elapsed().as_millis()
            );
        }
    }

    #[test]
    fn sqlite_wal_queue_is_session_scoped_ordered_and_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let db = rusqlite::Connection::open(dir.path().join("queue_1.sqlite")).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE queued_items (id TEXT, thread_id TEXT, payload_json TEXT, queue_order INTEGER, created_at_ms INTEGER);").unwrap();
        let add = |id: &str, session: &str, order: i64, text: &str| {
            let payload = serde_json::json!({"input":[{"type":"text","text":text,"text_elements":[]}],"clientUserMessageId":id});
            db.execute(
                "INSERT INTO queued_items VALUES (?1,?2,?3,?4,0)",
                rusqlite::params![id, session, payload.to_string(), order],
            )
            .unwrap();
        };
        add("b", "s", 2, "second");
        add("a", "s", 1, "first");
        add("c", "other", 0, "elsewhere");
        let mut reader = Reader::default();
        let queue = read_session(&mut reader, dir.path(), "s").unwrap();
        assert_eq!(
            queue.iter().map(|q| q.text.as_str()).collect::<Vec<_>>(),
            ["first", "second"]
        );
        let old = queue[0].id.clone();
        db.execute("UPDATE queued_items SET queue_order=3 WHERE id='a'", [])
            .unwrap();
        let next = read_session(&mut reader, dir.path(), "s").unwrap();
        assert!(
            selected(&next, &old, Action::SendNow).is_err(),
            "reordered rows invalidate stale actions"
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM queued_items", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            3
        );
        db.execute("DELETE FROM queued_items WHERE thread_id='s'", [])
            .unwrap();
        assert!(
            read_session(&mut reader, dir.path(), "s")
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn queue_admission_requires_a_new_provider_item_not_an_edit_or_reorder() {
        let current = Arc::new(std::sync::Mutex::new(vec![QueuedMessage {
            provider: crate::codex::PROVIDER,
            id: "queued:000:old".into(),
            source_id: "local:1".into(),
            client_source_id: None,
            text: "before".into(),
            can_send: true,
            can_delete: true,
        }]));
        let state = current.clone();
        let source: Source = Arc::new(move || Ok(state.lock().unwrap().clone()));
        let admission = Admission::new(source, "codex", "hello").unwrap();
        {
            let mut state = current.lock().unwrap();
            state[0].text = "hello".into();
            state[0].id = "queued:001:edited".into();
        }
        assert!(!admission.confirmed());
        current.lock().unwrap().push(QueuedMessage {
            provider: crate::codex::PROVIDER,
            id: "queued:000:new".into(),
            source_id: "server:2".into(),
            client_source_id: None,
            text: "hello".into(),
            can_send: true,
            can_delete: true,
        });
        assert!(admission.confirmed());
    }
    #[test]
    fn serialized_app_input_displays_its_message_and_preserves_action_context() {
        let raw = "Respond to the user input in the context of our conversation.";
        let input = serde_json::json!({"type":"text","text":raw,"text_elements":[{"byteRange":{"start":0,"end":raw.len()},"placeholder":format!("codex-untrusted-app-input:{}",serde_json::json!({"message":{"text":"真实待发消息"}}))}]});
        assert_eq!(input_text(&input).as_deref(), Some("真实待发消息"));
    }
    #[test]
    fn scope_order_and_revisions_bind_the_action() {
        for backend in Backend::ALL {
            let state = serde_json::json!({"queued-follow-ups":{"a":[item("1","first"),item("2","second")],"b":[item("1","first")]}});
            let queue = queues(backend, &state).unwrap();
            assert_eq!(
                queue["a"]
                    .iter()
                    .map(|m| m.text.as_str())
                    .collect::<Vec<_>>(),
                ["first", "second"]
            );
            assert_ne!(queue["a"][0].id, queue["b"][0].id);
            let mut changed = state.clone();
            changed["queued-follow-ups"]["a"][0]["context"]["fileAttachments"] =
                serde_json::json!([{"path":"new"}]);
            let edited = queues(backend, &changed).unwrap();
            assert!(selected(&edited["a"], &queue["a"][0].id, Action::SendNow).is_err());
            assert_eq!(queue["a"][0].interaction("a").options, [SEND_NOW, DELETE]);
        }
    }
    #[test]
    fn unknown_sending_foreign_host_and_duplicates_do_not_replay() {
        for backend in Backend::ALL {
            for status in ["sending", "pending", "outcome-unknown", "future"] {
                let mut entry = item("1", "hello");
                entry["submission"] = serde_json::json!({"hostId":"local","status":status});
                let q = queues(
                    backend,
                    &serde_json::json!({"queued-follow-ups":{"s":[entry]}}),
                )
                .unwrap();
                assert!(selected(&q["s"], &q["s"][0].id, Action::SendNow).is_err());
                assert!(selected(&q["s"], &q["s"][0].id, Action::Delete).is_err());
            }
            let mut foreign = item("3", "remote");
            foreign["submission"] = serde_json::json!({"hostId":"remote"});
            let q = queues(backend, &serde_json::json!({"queued-follow-ups":{"s":[item("1","same"),item("2","same"),foreign]}})).unwrap();
            assert_eq!(q["s"].len(), 2);
            assert!(selected(&q["s"], &q["s"][0].id, Action::SendNow).is_err());
            assert!(selected(&q["s"], &q["s"][0].id, Action::Delete).is_err());
            assert!(
                queues(
                    backend,
                    &serde_json::json!({"queued-follow-ups":{"s":[{}]}})
                )
                .is_err()
            );
        }
    }
    #[test]
    fn the_sqlite_store_replaces_the_stale_json_queue() {
        let dir = tempfile::tempdir().unwrap();
        Backend::Json.write(
            dir.path(),
            &serde_json::json!({"queued-follow-ups":{"s":[item("old","stale")]}}),
        );
        let mut reader = Reader::default();
        assert_eq!(
            read_session(&mut reader, dir.path(), "s").unwrap()[0].text,
            "stale"
        );
        crate::codex_global_state::fixture::write_sqlite(
            dir.path(),
            &serde_json::json!({"queued-follow-ups":{"s":[item("new","current")]}}),
        );
        let queue = read_session(&mut reader, dir.path(), "s").unwrap();
        assert_eq!(
            queue.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            ["current"]
        );
        // Emptied in the store: the JSON's old item does not come back.
        crate::codex_global_state::fixture::write_sqlite(
            dir.path(),
            &serde_json::json!({"queued-follow-ups":{}}),
        );
        assert!(
            read_session(&mut reader, dir.path(), "s")
                .unwrap()
                .is_empty()
        );
    }
}
