//! Codex's migrated local history. SQLite is opened read-only, including WAL.
use crate::{
    model::{Message, MessageKind, Provider, Role, SessionMeta, SessionState},
    text::{is_wrapper, strip_hidden_blocks},
    viewer::{Discovered, Polled, Viewer, is_uuid},
};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
fn open(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_millis(100))?;
    Ok(db)
}
pub(crate) fn is(d: &Discovered) -> bool {
    d.provider == crate::codex::PROVIDER
        && d.path
            .file_name()
            .is_some_and(|n| n == "thread_history_1.sqlite")
}
/// The catalog path is a shared projection. Bind a send to the thread's
/// individual JSONL writer using the registry and the rollout's own header.
pub(crate) fn receipt_rollout(session: &Discovered) -> Option<PathBuf> {
    let home = session.path.parent()?;
    let db = open(&home.join("state_5.sqlite")).ok()?;
    let path: String = db
        .query_row(
            "SELECT rollout_path FROM threads WHERE id=?1",
            [&session.id],
            |row| row.get(0),
        )
        .ok()?;
    let path = PathBuf::from(path);
    let path = if path.is_absolute() {
        path
    } else {
        home.join(path)
    };
    if path.extension()?.to_str()? != "jsonl" || !path.is_file() {
        return None;
    }
    let header = crate::viewer::head_records(&path, 1).into_iter().next()?;
    let id = header["payload"]["id"]
        .as_str()
        .or_else(|| header["payload"]["session_id"].as_str())?;
    (header["type"] == "session_meta" && id.eq_ignore_ascii_case(&session.id)).then_some(path)
}

pub(crate) fn merge(home: &Path, found: &mut Vec<Discovered>) {
    if let Ok(rows) = RecencyCache::default().scan(home) {
        for d in rows {
            if let Some(existing) = found.iter_mut().find(|s| s.id == d.id) {
                if d.entrypoint.as_deref() == Some("paginated") {
                    *existing = d;
                }
            } else {
                found.push(d);
            }
        }
    }
}
const RECONCILE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq)]
struct StoreStamp {
    file: (SystemTime, u64),
    #[cfg(unix)]
    inode: (u64, u64),
}
fn store_stamp(path: &Path) -> Option<StoreStamp> {
    Some(StoreStamp {
        file: crate::catdesk::stamp(path).ok()?,
        #[cfg(unix)]
        inode: {
            use std::os::unix::fs::MetadataExt;
            let m = std::fs::metadata(path).ok()?;
            (m.dev(), m.ino())
        },
    })
}
type Cursor = (i64, i64);
struct Recency {
    stamp: StoreStamp,
    cursor: Option<Cursor>,
    verified: Instant,
    time: u64,
}
#[derive(Default)]
pub(crate) struct RecencyCache {
    entries: HashMap<String, Recency>,
    pub(crate) deadline: Option<Instant>,
}
impl RecencyCache {
    pub(crate) fn scan(&mut self, home: &Path) -> rusqlite::Result<Vec<Discovered>> {
        let history = home.join("thread_history_1.sqlite");
        if !history.is_file() {
            *self = Self::default();
            return Ok(Vec::new());
        }
        let db = open(&home.join("state_5.sqlite"))?;
        let mut q=db.prepare("SELECT id, title, cwd, updated_at, source, thread_source, originator, history_mode, attached_thread_parent_id FROM threads WHERE archived = 0 ORDER BY updated_at DESC LIMIT 10000")?;
        let mut rows = q.query([])?;
        let stamp = store_stamp(&history);
        let mut connection = open(&history)?;
        let history_db = connection.transaction()?;
        let cursors = std::cell::OnceCell::new();
        let now = Instant::now();
        let mut next = HashMap::new();
        let mut deadline: Option<Instant> = None;
        let titles = crate::codex::load_index(&home.join("session_index.jsonl"));
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let id: String = r.get(0)?;
            if !is_uuid(&id) {
                continue;
            }
            let source: String = r.get(4)?;
            let thread_source: Option<String> = r.get(5)?;
            let origin: Option<String> = r.get(6)?;
            if origin.as_deref() == Some("muster") {
                continue;
            }
            let source_json: Value = serde_json::from_str(&source).unwrap_or(Value::Null);
            let hidden = source_json.get("subagent").is_some()
                || matches!(
                    thread_source.as_deref(),
                    Some("guardian_review" | "subagent")
                );
            let parent = source_json["subagent"]["thread_spawn"]["parent_thread_id"]
                .as_str()
                .map(str::to_owned)
                .or(r.get::<_, Option<String>>(8)?)
                .filter(|s| is_uuid(s));
            let updated = r.get::<_, i64>(3)?.max(0) as u64;
            let cursor = || {
                cursors
                    .get_or_init(|| projection_cursors(&history_db))
                    .get(&id)
                    .copied()
            };
            let cached = self.entries.remove(&id).filter(|e| {
                if Some(e.stamp) == stamp {
                    return true;
                }
                #[cfg(unix)]
                if stamp.is_none_or(|s| s.inode != e.stamp.inode) {
                    return false;
                }
                if stamp.is_some()
                    && e.cursor.is_some()
                    && e.cursor == cursor()
                    && now < e.verified + RECONCILE
                {
                    let due = e.verified + RECONCILE;
                    deadline = Some(deadline.map_or(due, |d| d.min(due)));
                    return true;
                }
                false
            });
            let message_time = if let Some(entry) = cached {
                let time = entry.time;
                next.insert(id.clone(), entry);
                time
            } else if let Ok(time) = last_message_time_from(&history_db, &id) {
                if let Some(stamp) = stamp {
                    next.insert(
                        id.clone(),
                        Recency {
                            stamp,
                            cursor: cursor(),
                            verified: now,
                            time,
                        },
                    );
                }
                time
            } else {
                0
            };
            let title = titles
                .get(&id)
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or(r.get(1)?);
            out.push(Discovered {
                id,
                provider: crate::codex::PROVIDER,
                path: history.clone(),
                modified: UNIX_EPOCH + Duration::from_secs(updated),
                size: 0,
                archived: false,
                hidden,
                relation: if hidden {
                    "subagent"
                } else if parent.is_some() {
                    "sidechat"
                } else {
                    ""
                },
                parent_id: parent,
                meta: SessionMeta {
                    title,
                    cwd: PathBuf::from(r.get::<_, String>(2)?),
                    updated_unix: message_time,
                    ..Default::default()
                },
                custom_title: true,
                entrypoint: r.get(7)?,
                launch: crate::launch::codex(origin.as_deref(), Some(&source)),
                muster_archivable: false,
            });
        }
        self.entries = next;
        self.deadline = deadline;
        Ok(out)
    }
}
fn projection_cursors(db: &Connection) -> HashMap<String, Cursor> {
    let read = || -> rusqlite::Result<_> {
        let mut query = db.prepare(
            "SELECT thread_id, next_rollout_byte_offset, next_rollout_ordinal
             FROM thread_history_projection_state LIMIT 10000",
        )?;
        query
            .query_map([], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?
            .collect()
    };
    read().unwrap_or_default()
}

/// Native thread updated_at includes renames and metadata changes. Only a
/// supported user/assistant message supplies the displayed conversation time.
pub(crate) fn last_message_time(path: &Path, id: &str) -> rusqlite::Result<u64> {
    last_message_time_from(&open(path)?, id)
}
fn last_message_time_from(db: &Connection, id: &str) -> rusqlite::Result<u64> {
    let mut q = db.prepare("SELECT item_id, item_json, created_at_ms FROM thread_items WHERE thread_id=?1 AND item_type IN ('userMessage','agentMessage') AND length(item_json)<=1048576 ORDER BY rollout_ordinal DESC, item_id LIMIT 256")?;
    let mut rows = q.query([id])?;
    while let Some(row) = rows.next()? {
        let raw: String = row.get(1)?;
        let value: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
        if !matches!(value["type"].as_str(), Some("userMessage" | "agentMessage")) {
            continue;
        }
        if let Some(message) = item(&row.get::<_, String>(0)?, &raw, row.get(2)?)
            && message.ts_unix > 0
        {
            return Ok(message.ts_unix);
        }
    }
    Ok(0)
}

fn text(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}
fn clip(s: &str) -> String {
    s.chars().take(16_384).collect()
}
/// Provider item text shared by history rendering and search. Never search raw JSON.
pub(crate) fn item(id: &str, raw: &str, ts: i64) -> Option<Message> {
    project(id, &serde_json::from_str(raw).ok()?, ts, None)
}

pub(crate) fn project(
    id: &str,
    v: &Value,
    ts: i64,
    preview_root: Option<&Path>,
) -> Option<Message> {
    let questions = if v["type"] == "agentMessage" {
        crate::questions::parse(v, id, "")
            .map(|q| q.questions)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut previews = Vec::new();
    let (role, kind, body, phase, tool) = match v["type"].as_str()? {
        "userMessage" => (
            Role::User,
            MessageKind::Text,
            {
                let mut parts = Vec::new();
                for part in v["content"].as_array()? {
                    match part["type"].as_str() {
                        Some("text") => parts.extend(
                            part["text"]
                                .as_str()
                                .filter(|s| !is_wrapper(s))
                                .map(crate::codex::display_prompt),
                        ),
                        Some("image" | "localImage") => {
                            let preview = preview_root
                                .filter(|_| previews.len() < crate::inline_image::MAX_PREVIEWS)
                                .and_then(|root| crate::inline_image::codex(part, Some(root)));
                            parts.push(std::borrow::Cow::Borrowed(
                                if preview.is_some() || preview_root.is_none() {
                                    "Image"
                                } else {
                                    crate::inline_image::UNAVAILABLE
                                },
                            ));
                            previews.extend(preview);
                        }
                        _ => {}
                    }
                }
                parts.join("\n")
            },
            "".into(),
            "".into(),
        ),
        "agentMessage" => (
            Role::Assistant,
            MessageKind::Text,
            strip_hidden_blocks(v["text"].as_str()?),
            v["phase"].as_str().unwrap_or("").into(),
            "".into(),
        ),
        "reasoning" => (
            Role::Assistant,
            MessageKind::Text,
            v["summary"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            "reasoning".into(),
            "".into(),
        ),
        "commandExecution" => (
            Role::Assistant,
            MessageKind::ToolCall,
            format!(
                "{}\n{}",
                v["command"].as_str().unwrap_or(""),
                clip(v["aggregatedOutput"].as_str().unwrap_or(""))
            ),
            "".into(),
            "shell".into(),
        ),
        "mcpToolCall" | "dynamicToolCall" | "collabAgentToolCall" => (
            Role::Assistant,
            MessageKind::ToolCall,
            format!(
                "{} {}",
                v["tool"].as_str().unwrap_or("tool"),
                clip(&text(&v["arguments"]))
            ),
            "".into(),
            v["tool"].as_str().unwrap_or("tool").into(),
        ),
        "fileChange" => (
            Role::Assistant,
            MessageKind::ToolCall,
            clip(&text(&v["changes"])),
            "".into(),
            "file_change".into(),
        ),
        "webSearch" => (
            Role::Assistant,
            MessageKind::ToolCall,
            v["query"].as_str().unwrap_or("").into(),
            "".into(),
            "web_search".into(),
        ),
        "imageView" => {
            let path = v["path"].as_str()?;
            let preview = preview_root.and_then(|root| crate::inline_image::codex(v, Some(root)));
            let name = Path::new(path).file_name()?.to_string_lossy();
            let label = if preview.is_some() {
                "Viewed image"
            } else {
                crate::inline_image::UNAVAILABLE
            };
            previews.extend(preview);
            (
                Role::System,
                MessageKind::Text,
                format!("{label}: {name}"),
                String::new(),
                String::new(),
            )
        }
        "functionCallOutput" => (
            Role::Tool,
            MessageKind::ToolResult,
            clip(&text(&v["output"])),
            String::new(),
            v["name"].as_str().unwrap_or("tool").into(),
        ),
        "sleep" => (
            Role::System,
            MessageKind::Text,
            format!("Wait: {} ms", v["durationMs"].as_u64()?),
            String::new(),
            String::new(),
        ),
        "subAgentActivity" => {
            let agent = v["agentPath"]
                .as_str()
                .or(v["agentThreadId"].as_str())
                .unwrap_or("subagent");
            (
                Role::System,
                MessageKind::Text,
                format!("Subagent {agent}: {}", v["kind"].as_str()?),
                String::new(),
                String::new(),
            )
        }
        "hookPrompt" => (
            Role::System,
            MessageKind::Text,
            {
                let body = v["fragments"]
                    .as_array()?
                    .iter()
                    .filter_map(|f| f["text"].as_str())
                    .map(strip_hidden_blocks)
                    .filter(|s| !s.is_empty() && !is_wrapper(s))
                    .collect::<Vec<_>>()
                    .join("\n");
                if body.is_empty() {
                    "Hook prompt".into()
                } else {
                    format!("Hook prompt\n{}", clip(&body))
                }
            },
            String::new(),
            String::new(),
        ),
        "contextCompaction" => (
            Role::System,
            MessageKind::Text,
            "Context compacted".into(),
            "".into(),
            "".into(),
        ),
        _ => return None,
    };
    if body.trim().is_empty() || (kind == MessageKind::Text && is_wrapper(&body)) {
        return None;
    }
    // Pagination qualifies row IDs by turn. Live question responses use the
    // original provider call ID recorded in the structured item.
    let call_id = if questions.is_empty() {
        id
    } else {
        v["id"].as_str().unwrap_or(id)
    };
    Some(Message {
        id: format!("sqlite:{id}"),
        role,
        kind,
        text: body,
        ts_unix: (ts.max(0) / 1000) as u64,
        phase,
        usage: None,
        tool_name: tool,
        tool_call_id: call_id.into(),
        questions,
        preview_jpegs: previews,
        tool_status: String::new(),
    })
}
/// Turn usage of a paginated thread (ADR 0375). Its SQLite projection has no
/// token records, but the app-server still writes the thread's rollout; read
/// it incrementally with the transcript tracker and place each summary after
/// the last item of its turn.
#[derive(Default)]
struct RolloutUsage {
    path: Option<PathBuf>,
    offset: u64,
    tracker: crate::usage::Tracker,
    summaries: Vec<(String, Message)>,
}
impl RolloutUsage {
    fn refresh(&mut self, d: &Discovered) {
        use std::io::{BufRead, Read, Seek};
        if self.path.is_none() {
            self.path = receipt_rollout(d);
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        let Ok(mut file) = std::fs::File::open(&path) else {
            return;
        };
        let len = file.metadata().map_or(0, |m| m.len());
        if len < self.offset {
            // Rewritten: start over rather than attribute stale counts.
            *self = Self {
                path: Some(path),
                ..Default::default()
            };
        }
        if file.seek(std::io::SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        let mut reader = std::io::BufReader::new(file.take(len - self.offset));
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                // A line still being written is read again next time.
                Ok(_) if line.last() != Some(&b'\n') => break,
                Ok(n) => {
                    let offset = self.offset;
                    self.offset += n as u64;
                    let Ok(record) = serde_json::from_slice::<Value>(&line) else {
                        continue;
                    };
                    if let Some(summary) = self.tracker.codex(offset, &record) {
                        self.summaries
                            .push((self.tracker.turn().to_owned(), summary));
                    }
                }
            }
        }
    }

    fn place(&self, messages: &mut Vec<Message>) {
        if self.summaries.is_empty() {
            return;
        }
        // Item ids are `sqlite:<turn>:<item>`; find each turn's last item once.
        let mut last = HashMap::new();
        for (index, message) in messages.iter().enumerate() {
            if let Some((turn, _)) = message
                .id
                .strip_prefix("sqlite:")
                .and_then(|rest| rest.split_once(':'))
            {
                last.insert(turn, index);
            }
        }
        let mut at: Vec<_> = self
            .summaries
            .iter()
            .filter_map(|(turn, summary)| Some((*last.get(turn.as_str())?, summary)))
            .collect();
        // Insert from the end so earlier positions stay valid.
        at.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
        for (index, summary) in at {
            messages.insert(index + 1, summary.clone());
        }
    }
}

pub(crate) struct History {
    d: Discovered,
    previous: Vec<Message>,
    cursor: Option<(i64, i64)>,
    last_full: Option<Instant>,
    unchanged: std::cell::Cell<Option<(SystemTime, u64)>>,
    notice: String,
    usage: RolloutUsage,
}
impl History {
    pub fn new(d: Discovered) -> Self {
        Self {
            d,
            previous: Vec::new(),
            cursor: None,
            last_full: None,
            unchanged: Default::default(),
            notice: String::new(),
            usage: RolloutUsage::default(),
        }
    }
}
impl Viewer for History {
    fn provider(&self) -> Provider {
        crate::codex::PROVIDER
    }
    fn meta(&self) -> &SessionMeta {
        &self.d.meta
    }
    fn custom_title(&self) -> bool {
        true
    }
    fn state(&self) -> SessionState {
        SessionState::Unknown
    }
    fn transcript_notice(&self) -> &str {
        &self.notice
    }
    fn path(&self) -> &Path {
        &self.d.path
    }
    fn stamp(&self) -> std::io::Result<(SystemTime, u64)> {
        crate::catdesk::stamp(&self.d.path)
    }
    fn changed_stamp(
        &self,
        prior: (SystemTime, u64),
    ) -> std::io::Result<Option<(SystemTime, u64)>> {
        let current = self.stamp()?;
        if current == prior {
            return Ok(None);
        }
        // Keep the previous file stamp unconsumed. Reconcile unmarked edits
        // even if this is the final write and the provider cursor never moves.
        if let Some(cursor) = self.cursor
            && self
                .last_full
                .is_some_and(|at| at.elapsed() < Duration::from_secs(10))
        {
            if self.unchanged.get() == Some(current) {
                return Ok(None);
            }
            if let Ok(db) = open(&self.d.path)
                && projection_cursor(&db, &self.d.id) == Some(cursor)
            {
                self.unchanged.set(Some(current));
                return Ok(None);
            }
        }
        Ok(Some(current))
    }
    fn poll(&mut self) -> std::io::Result<Polled> {
        let mut db = open(&self.d.path).map_err(std::io::Error::other)?;
        let tx = db.transaction().map_err(std::io::Error::other)?;
        let cursor = projection_cursor(&tx, &self.d.id);
        let (mut messages, partial) = read(&tx, &self.d).map_err(std::io::Error::other)?;
        self.usage.refresh(&self.d);
        self.usage.place(&mut messages);
        self.unchanged.set(None);
        self.cursor = cursor;
        self.last_full = Some(std::time::Instant::now());
        self.notice = if partial {
            "Showing available Codex local history; some items exceed the supported history window or format.".into()
        } else if messages.is_empty() {
            "Codex has no readable local history for this conversation.".into()
        } else {
            String::new()
        };
        let append = messages.starts_with(&self.previous);
        let next = if append {
            messages[self.previous.len()..].to_vec()
        } else {
            messages.clone()
        };
        self.previous = messages;
        Ok(Polled {
            messages: next,
            reset: !append,
            ..Default::default()
        })
    }
}
fn projection_cursor(db: &Connection, thread: &str) -> Option<(i64, i64)> {
    db.query_row("SELECT next_rollout_byte_offset,next_rollout_ordinal FROM thread_history_projection_state WHERE thread_id=?1", [thread], |r| Ok((r.get(0)?,r.get(1)?))).ok()
}

fn read(db: &Connection, d: &Discovered) -> Result<(Vec<Message>, bool), String> {
    let mut q=db.prepare("SELECT turn_id, item_id, item_json, created_at_ms, length(item_json), item_type FROM thread_items WHERE thread_id=?1 ORDER BY rollout_ordinal DESC, item_id LIMIT 10001").map_err(|e|e.to_string())?;
    let mut rows = q.query([&d.id]).map_err(|e| e.to_string())?;
    let mut messages = Vec::new();
    let mut count = 0;
    let mut bytes = 0;
    let mut partial = false;
    let mut ids = HashSet::new();
    while let Some(r) = rows.next().map_err(|e| e.to_string())? {
        count += 1;
        let len = r.get::<_, i64>(4).map_err(|e| e.to_string())?.max(0) as u64;
        if count > 10000 || bytes + len > 64 << 20 {
            partial = true;
            break;
        }
        bytes += len;
        let kind: String = r.get(5).map_err(|e| e.to_string())?;
        let limit = if kind == "userMessage" {
            16 << 20
        } else {
            1 << 20
        };
        if len > limit {
            partial = true;
            continue;
        }
        let id = format!(
            "{}:{}",
            r.get::<_, String>(0).map_err(|e| e.to_string())?,
            r.get::<_, String>(1).map_err(|e| e.to_string())?
        );
        let raw: String = r.get(2).map_err(|e| e.to_string())?;
        if let Some(m) = serde_json::from_str(&raw)
            .ok()
            .and_then(|v| project(&id, &v, r.get(3).ok()?, Some(&d.meta.cwd)))
        {
            if ids.insert(m.id.clone()) {
                messages.push(m);
            }
        } else {
            partial = true;
        }
    }
    messages.reverse();
    Ok((messages, partial))
}
/// A text-only indexed query on one authorized thread, bounded independently of UI paging.
pub(crate) fn search(
    d: &Discovered,
    mut matches: impl FnMut(&str) -> Option<String>,
    mut stop: impl FnMut() -> bool,
) -> (Option<String>, bool) {
    let mut run = || -> rusqlite::Result<(Option<String>, bool)> {
        let db = open(&d.path)?;
        let mut q=db.prepare("SELECT item_id, item_json, created_at_ms, length(item_json) FROM thread_items WHERE thread_id=?1 AND item_type IN ('userMessage','agentMessage') ORDER BY rollout_ordinal DESC LIMIT 10001")?;
        let mut rows = q.query([&d.id])?;
        let mut count = 0;
        let mut bytes = 0;
        while let Some(r) = rows.next()? {
            if stop() {
                return Ok((None, true));
            }
            count += 1;
            let len = r.get::<_, i64>(3)?.max(0) as u64;
            bytes += len;
            if count > 10000 || bytes > 64 << 20 {
                return Ok((None, true));
            }
            if len > 1 << 20 {
                return Ok((None, true));
            }
            if let Some(m) = item(&r.get::<_, String>(0)?, &r.get::<_, String>(1)?, r.get(2)?)
                && m.kind == MessageKind::Text
                && matches!(m.role, Role::User | Role::Assistant)
                && m.phase != "reasoning"
                && let Some(s) = matches(&m.text)
            {
                return Ok((Some(s), false));
            }
        }
        Ok((None, false))
    };
    run().unwrap_or((None, true))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_activity_keeps_visible_information_and_tool_identity() {
        for (raw, expected) in [
            (
                r#"{"type":"functionCallOutput","name":"lookup","output":"found"}"#,
                "found",
            ),
            (
                r#"{"type":"hookPrompt","fragments":[{"text":"Check result"}]}"#,
                "Check result",
            ),
            (r#"{"type":"sleep","durationMs":250}"#, "250 ms"),
            (
                r#"{"type":"subAgentActivity","agentPath":"worker","kind":"completed"}"#,
                "worker: completed",
            ),
        ] {
            let m = item("stable", raw, 3000).unwrap();
            assert!(m.text.contains(expected));
            assert_eq!(m.id, "sqlite:stable");
            assert_eq!(m.ts_unix, 3);
        }
    }

    #[test]
    fn stored_question_retains_fallback_and_provider_choices() {
        let raw = serde_json::json!({"type":"agentMessage","id":"call-example","text":"Choose a view.\n- Summary\n- Details",
            "delivery":"async","phase":"final_answer","questions":[{"title":"Choose a view.","options":["Summary","Details"]}]});
        let message = project("turn-example:call-example", &raw, 1000, None)
            .unwrap()
            .to_proto();
        assert_eq!(message.id, "sqlite:turn-example:call-example");
        assert_eq!(message.tool_call_id, "call-example");
        assert_eq!(message.questions[0].prompt, "Choose a view.");
        assert_eq!(message.questions[0].options[1].label, "Details");
        assert!(message.text.contains("- Summary"));
        let plain = serde_json::json!({"type":"agentMessage","text":"- Summary\n- Details"});
        assert!(
            project("ordinary", &plain, 1000, None)
                .unwrap()
                .questions
                .is_empty()
        );
    }

    #[test]
    fn native_messages_are_typed_and_preserve_stable_ids() {
        let a = item(
            "turn:item",
            r#"{"type":"agentMessage","text":"Hello World","phase":"final_answer"}"#,
            1000,
        )
        .unwrap();
        assert_eq!(a.id, "sqlite:turn:item");
        assert_eq!(a.text, "Hello World");
        assert_eq!(a.ts_unix, 1);
        let t = item(
            "tool",
            r#"{"type":"commandExecution","command":"echo example","aggregatedOutput":"example"}"#,
            1000,
        )
        .unwrap();
        assert_eq!(t.kind, MessageKind::ToolCall);
        assert!(item("system", r#"{"type":"system","text":"hidden"}"#, 0).is_none());
    }
}

#[cfg(test)]
mod store_tests {
    use super::*;
    const ID: &str = "11111111-1111-4111-8111-111111111111";
    #[test]
    fn migrated_history_is_discovered_searched_and_updated_without_a_rollout() {
        let dir = tempfile::tempdir().unwrap();
        let state = Connection::open(dir.path().join("state_5.sqlite")).unwrap();
        state.execute_batch("CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,updated_at INTEGER,source TEXT,thread_source TEXT,originator TEXT,history_mode TEXT,attached_thread_parent_id TEXT,archived INTEGER);").unwrap();
        state.execute("INSERT INTO threads VALUES(?1,'Same title','/workspace/example',10,'vscode','user','Codex Desktop','paginated',NULL,0)",[ID]).unwrap();
        let db = Connection::open(dir.path().join("thread_history_1.sqlite")).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE thread_items(thread_id TEXT,turn_id TEXT,item_id TEXT,item_json TEXT,created_at_ms INTEGER,rollout_ordinal INTEGER,item_type TEXT);").unwrap();
        let raw = r#"{"type":"userMessage","content":[{"type":"text","text":"Find this unique phrase"}]}"#;
        db.execute(
            "INSERT INTO thread_items VALUES(?1,'turn','item',?2,1000,1,'userMessage')",
            [ID, raw],
        )
        .unwrap();
        let mut found = Vec::new();
        merge(dir.path(), &mut found);
        assert_eq!(found.len(), 1);
        assert!(
            crate::questions::PendingReaders::default()
                .read(&found[0], ID)
                .is_none()
        );
        // Only the rollout bound to this particular SQLite thread may make a
        // transcript card actionable. A sibling's fixture cannot supply it.
        let rollout = dir.path().join("question.jsonl");
        state
            .execute_batch("ALTER TABLE threads ADD COLUMN rollout_path TEXT")
            .unwrap();
        state
            .execute(
                "UPDATE threads SET rollout_path=?1 WHERE id=?2",
                (rollout.to_str().unwrap(), ID),
            )
            .unwrap();
        let header = |id: &str| serde_json::json!({"type":"session_meta","payload":{"id":id}});
        let args = serde_json::json!({"questions":[{"title":"Choose a view.","options":["Summary","Details"]}]});
        let call = serde_json::json!({"type":"response_item","payload":{"type":"function_call","name":"request_user_input_async","call_id":"card","arguments":args.to_string()}});
        let source = crate::questions::PendingReaders::default();
        std::fs::write(&rollout, format!("{}\n{call}\n", header("different"))).unwrap();
        assert!(source.read(&found[0], ID).is_none());
        std::fs::write(&rollout, format!("{}\n{call}\n", header(ID))).unwrap();
        assert!(
            source
                .read(&found[0], ID)
                .unwrap()
                .find("question:card")
                .is_some()
        );
        assert_eq!(found[0].meta.title, "Same title");
        assert_eq!(
            found[0].meta.updated_unix, 1,
            "message time, not thread updated_at"
        );
        state
            .execute("UPDATE threads SET title='Renamed', updated_at=99999", [])
            .unwrap();
        db.execute(
            "INSERT INTO thread_items VALUES(?1,'turn','tool',?2,99999000,2,'commandExecution')",
            [ID, r#"{"type":"commandExecution","command":"example"}"#],
        )
        .unwrap();
        let mut renamed = Vec::new();
        merge(dir.path(), &mut renamed);
        assert_eq!(renamed[0].meta.title, "Renamed");
        assert_eq!(
            renamed[0].meta.updated_unix, 1,
            "rename and tool activity do not change message time"
        );
        db.execute("DELETE FROM thread_items WHERE item_id='tool'", [])
            .unwrap();
        let mut viewer = History::new(found[0].clone());
        // Older stores have no per-thread cursor and always reconcile changed files.
        let prior = (UNIX_EPOCH, 0);
        assert!(viewer.changed_stamp(prior).unwrap().is_some());
        db.execute_batch("CREATE TABLE thread_history_projection_state(thread_id TEXT PRIMARY KEY,next_rollout_byte_offset INTEGER,next_rollout_ordinal INTEGER);").unwrap();
        db.execute(
            "INSERT INTO thread_history_projection_state VALUES(?1,10,1)",
            [ID],
        )
        .unwrap();
        let first = viewer.poll().unwrap();
        db.execute(
            "INSERT INTO thread_history_projection_state VALUES('other',20,2)",
            [],
        )
        .unwrap();
        assert!(viewer.changed_stamp(prior).unwrap().is_none());
        viewer.last_full = Some(std::time::Instant::now() - Duration::from_secs(11));
        assert!(viewer.changed_stamp(prior).unwrap().is_some());
        viewer.last_full = Some(std::time::Instant::now());
        db.execute(
            "UPDATE thread_history_projection_state SET next_rollout_ordinal=2 WHERE thread_id=?1",
            [ID],
        )
        .unwrap();
        assert!(viewer.changed_stamp(prior).unwrap().is_some());
        assert_eq!(first.messages.len(), 1);
        assert!(viewer.poll().unwrap().messages.is_empty());
        let (hit, partial) = search(
            &found[0],
            |text| text.contains("unique").then(|| text.into()),
            || false,
        );
        assert!(hit.is_some());
        assert!(!partial);
        db.execute(
            "UPDATE thread_items SET item_json=?1",
            [r#"{"type":"agentMessage","text":"Updated answer"}"#],
        )
        .unwrap();
        let changed = viewer.poll().unwrap();
        assert!(changed.reset);
        assert_eq!(changed.messages[0].text, "Updated answer");
        db.execute("DELETE FROM thread_items", []).unwrap();
        let mut cache = RecencyCache::default();
        let time = |cache: &mut RecencyCache| cache.scan(dir.path()).unwrap()[0].meta.updated_unix;
        assert_eq!(time(&mut cache), 0);
        let verified = cache.entries[ID].verified;
        assert_eq!(time(&mut cache), 0);
        assert_eq!(cache.entries[ID].verified, verified);
        db.execute(
            "INSERT INTO thread_items VALUES(?1,'turn','next',?2,2000,2,'userMessage')",
            [ID, raw],
        )
        .unwrap();
        assert_eq!(time(&mut cache), 0);
        assert!(cache.deadline.is_some());
        cache.entries.get_mut(ID).unwrap().verified -= RECONCILE;
        assert_eq!(time(&mut cache), 2);
        assert!(cache.deadline.is_none());
        db.execute_batch("UPDATE thread_items SET created_at_ms=3000; UPDATE thread_history_projection_state SET next_rollout_ordinal=3").unwrap();
        assert_eq!(time(&mut cache), 3);
        db.execute_batch("DROP TABLE thread_history_projection_state; DELETE FROM thread_items")
            .unwrap();
        assert_eq!(time(&mut cache), 0);
        state.execute("UPDATE threads SET archived=1", []).unwrap();
        assert!(cache.scan(dir.path()).unwrap().is_empty());
        assert!(cache.entries.is_empty());
        let deleted = viewer.poll().unwrap();
        assert!(deleted.reset);
        assert!(deleted.messages.is_empty());
    }

    #[test]
    fn paginated_turns_take_usage_from_their_rollout() {
        let dir = tempfile::tempdir().unwrap();
        let rollout = dir.path().join("rollout.jsonl");
        let state = Connection::open(dir.path().join("state_5.sqlite")).unwrap();
        state.execute_batch("CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,updated_at INTEGER,source TEXT,thread_source TEXT,originator TEXT,history_mode TEXT,attached_thread_parent_id TEXT,archived INTEGER,rollout_path TEXT);").unwrap();
        state.execute("INSERT INTO threads VALUES(?1,'Usage','/workspace/example',10,'vscode','user','Codex Desktop','paginated',NULL,0,?2)",
            (ID, rollout.to_str().unwrap())).unwrap();
        let db = Connection::open(dir.path().join("thread_history_1.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE thread_items(thread_id TEXT,turn_id TEXT,item_id TEXT,item_json TEXT,created_at_ms INTEGER,rollout_ordinal INTEGER,item_type TEXT);").unwrap();
        let user = r#"{"type":"userMessage","content":[{"type":"text","text":"Run the tests"}]}"#;
        let answer = r#"{"type":"agentMessage","text":"Done","phase":"final_answer"}"#;
        for (ordinal, (turn, item, raw, kind)) in [
            ("t1", "u", user, "userMessage"),
            ("t1", "a", answer, "agentMessage"),
            ("t2", "u", user, "userMessage"),
        ]
        .into_iter()
        .enumerate()
        {
            db.execute(
                "INSERT INTO thread_items VALUES(?1,?2,?3,?4,1000,?5,?6)",
                (ID, turn, item, raw, ordinal as i64, kind),
            )
            .unwrap();
        }
        let record = |payload: serde_json::Value| {
            serde_json::json!({"type":"event_msg","payload":payload}).to_string()
        };
        let turn = |id: &str, input: u64| {
            [
                record(serde_json::json!({"type":"task_started","turn_id":id})),
                serde_json::json!({"type":"turn_context","payload":{"model":"gpt-6-astra"}})
                    .to_string(),
                record(
                    serde_json::json!({"type":"token_count","info":{"last_token_usage":
                    {"input_tokens":input,"cached_input_tokens":80,"output_tokens":10}}}),
                ),
                record(serde_json::json!({"type":"task_complete"})),
            ]
            .join("\n")
        };
        let header = serde_json::json!({"type":"session_meta","payload":{"id":ID}});
        // The second turn's completion is still being written.
        let (done, pending) = turn("t2", 200)
            .rsplit_once('\n')
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .unwrap();
        std::fs::write(
            &rollout,
            format!("{header}\n{}\n{done}\n{pending}", turn("t1", 100)),
        )
        .unwrap();
        let mut found = Vec::new();
        merge(dir.path(), &mut found);
        let mut viewer = History::new(found[0].clone());
        let first = viewer.poll().unwrap().messages;
        let shape: Vec<_> = first.iter().map(|m| (m.id.as_str(), m.kind)).collect();
        assert_eq!(shape.len(), 4);
        assert_eq!(shape[2].1, MessageKind::TurnSummary);
        assert_eq!(first[1].id, "sqlite:t1:a");
        let usage = first[2].usage.as_ref().unwrap();
        assert_eq!(
            (
                usage.input_tokens,
                usage.cache_read_tokens,
                usage.output_tokens
            ),
            (100, 80, 10)
        );
        assert_eq!(first[3].id, "sqlite:t2:u");
        // Finishing the line completes the second turn as an append.
        std::fs::write(
            &rollout,
            format!("{header}\n{}\n{done}\n{pending}\n", turn("t1", 100)),
        )
        .unwrap();
        let next = viewer.poll().unwrap();
        assert!(!next.reset);
        assert_eq!(next.messages.len(), 1);
        assert_eq!(next.messages[0].usage.as_ref().unwrap().input_tokens, 200);
    }
}
