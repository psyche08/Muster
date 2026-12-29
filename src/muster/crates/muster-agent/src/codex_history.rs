//! Codex's migrated local history. SQLite is opened read-only, including WAL.
use crate::{
    model::{Message, MessageKind, Provider, Role, SessionMeta, SessionState},
    text::{is_wrapper, strip_hidden_blocks},
    viewer::{Discovered, Polled, Viewer, is_uuid},
};
use ring::digest::{Context, SHA256};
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
    // Codex compresses a finished rollout to `<rollout>.jsonl.zst`; the
    // registry may still name the `.jsonl` it replaced.
    let name = path.file_name()?.to_str()?;
    let path = if name.ends_with(".jsonl.zst") {
        path
    } else if name.ends_with(".jsonl") {
        if path.is_file() {
            path
        } else {
            let mut packed = path.into_os_string();
            packed.push(".zst");
            PathBuf::from(packed)
        }
    } else {
        return None;
    };
    if !path.is_file() {
        return None;
    }
    let header = crate::viewer::head_records(&path, 1).into_iter().next()?;
    let id = header["payload"]["id"]
        .as_str()
        .or_else(|| header["payload"]["session_id"].as_str())?;
    (header["type"] == "session_meta" && id.eq_ignore_ascii_case(&session.id)).then_some(path)
}

/// A paginated thread's newest turn and its status (`completed`,
/// `inProgress`, `interrupted`, `failed`), read-only from the shared
/// history; `None` when the store has no turn table or row for it.
pub(crate) fn latest_turn(session: &Discovered) -> Option<(String, String)> {
    open(&session.path)
        .ok()?
        .query_row(
            "SELECT turn_id, status FROM thread_turns WHERE thread_id=?1 \
             ORDER BY rollout_ordinal DESC LIMIT 1",
            [&session.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok()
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
        file: crate::discovery::sqlite_stamp(path).ok()?,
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

/// The first message an item shows ([`project_all`]); `None` also for an
/// item with nothing to show.
pub(crate) fn project(id: &str, v: &Value, ts: i64, cwd: Option<&Path>) -> Option<Message> {
    project_all(id, v, ts, cwd)?.into_iter().next()
}

/// What a stored item's status says about the tool call it records.
fn item_status(v: &Value) -> &'static str {
    if v["success"] == false {
        return "failed";
    }
    match v["status"].as_str() {
        Some("completed") => "completed",
        Some("failed" | "declined") => "failed",
        Some("inProgress" | "in_progress") => "running",
        Some("interrupted" | "cancelled" | "canceled") => "interrupted",
        _ => "",
    }
}

/// A call to other agents (spawn, send, wait…): the tool and its prompt,
/// how many agents it addressed, and each agent's state.
fn collab_call(v: &Value, tool: &str) -> String {
    fn nonblank(s: &Value) -> Option<&str> {
        s.as_str().map(str::trim).filter(|s| !s.is_empty())
    }
    let mut lines = vec![match nonblank(&v["prompt"]) {
        Some(prompt) => format!("{tool}: {prompt}"),
        None => tool.to_owned(),
    }];
    match v["receiverThreadIds"].as_array().map_or(0, Vec::len) {
        0 => {}
        1 => lines.push("1 agent".into()),
        n => lines.push(format!("{n} agents")),
    }
    for (thread, state) in v["agentsStates"].as_object().into_iter().flatten() {
        let status = nonblank(&state["status"])
            .or_else(|| nonblank(state))
            .unwrap_or("unknown");
        let agent: String = thread.chars().take(8).collect();
        lines.push(match nonblank(&state["message"]) {
            Some(message) => format!("{agent}: {status}, {message}"),
            None => format!("{agent}: {status}"),
        });
    }
    lines.join("\n")
}

/// What a web search looked for: its query, else the action's query or
/// queries, the page it opened, else the kind of action.
fn web_search(v: &Value) -> String {
    let nonblank = |s: &Value| {
        s.as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let action = &v["action"];
    nonblank(&v["query"])
        .or_else(|| nonblank(&action["query"]))
        .or_else(|| {
            let queries: Vec<String> = v["queries"]
                .as_array()
                .or_else(|| action["queries"].as_array())
                .into_iter()
                .flatten()
                .filter_map(nonblank)
                .collect();
            (!queries.is_empty()).then(|| queries.join("\n"))
        })
        .or_else(|| nonblank(&action["url"]))
        .or_else(|| nonblank(&v["url"]))
        .or_else(|| nonblank(&action["type"]))
        .unwrap_or_else(|| "Web search".into())
}

/// An MCP tool call's result as the reader sees it, like a rollout's tool
/// output (`tool: output`, `tool (error): …`): its text parts, a
/// placeholder for each image, audio or resource part, and the error of a
/// failed call. `None` while there is nothing to show.
pub(crate) fn mcp_result(v: &Value, tool: &str) -> Option<String> {
    let parts: Vec<String> = v["result"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| match part["type"].as_str()? {
            "text" => part["text"].as_str().map(str::to_owned),
            "image" | "audio" => Some(match part["mimeType"].as_str() {
                Some(mime) => format!("[{}: {mime}]", part["type"].as_str().unwrap_or("")),
                None => format!("[{}]", part["type"].as_str().unwrap_or("")),
            }),
            "resource" => Some(format!(
                "[resource: {}]",
                part["resource"]["uri"].as_str().unwrap_or("embedded")
            )),
            "resource_link" => Some(format!(
                "[resource: {}]",
                part["uri"].as_str().unwrap_or("link")
            )),
            other => Some(format!("[{other}]")),
        })
        .collect();
    let output = parts.join("\n");
    let error = v["error"]["message"]
        .as_str()
        .or_else(|| v["error"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let failed = item_status(v) == "failed" || error.is_some() || v["result"]["isError"] == true;
    let text = match (error, output.trim().is_empty()) {
        (Some(error), true) => format!("{tool} (error): {error}"),
        (Some(error), false) => format!("{tool} (error): {error}\n{output}"),
        (None, false) if failed => format!("{tool} (error): {output}"),
        (None, false) => format!("{tool}: {output}"),
        (None, true) if failed => format!("{tool} (error)"),
        (None, true) => return None,
    };
    Some(clip(&text))
}

/// A file change item as the transcript shows file edits: a title naming
/// each path and what happened to it, and a unified patch of all of them
/// (`diff --git` per file, as the timeline's diff reader splits files).
/// Paths under the thread's directory are shown relative to it. `None` for
/// a malformed item.
pub(crate) fn file_change(v: &Value, cwd: Option<&Path>) -> Option<(String, String)> {
    let shown = |path: &str| -> String {
        cwd.and_then(|cwd| relative_to(path, cwd))
            .unwrap_or_else(|| path.to_owned())
    };
    let mut titles = Vec::new();
    let mut patch = String::new();
    for change in v["changes"].as_array()? {
        let path = shown(change["path"].as_str()?);
        let kind = change["kind"]["type"]
            .as_str()
            .or_else(|| change["kind"].as_str())
            .unwrap_or("update");
        let moved = change["kind"]["move_path"]
            .as_str()
            .map(shown)
            .filter(|to| !to.is_empty() && *to != path);
        titles.push(match (kind, &moved) {
            ("add", _) => format!("Added {path}"),
            ("delete", _) => format!("Deleted {path}"),
            (_, Some(to)) => format!("Moved {path} → {to}"),
            _ => format!("Edited {path}"),
        });
        patch.push_str(&unified(
            &path,
            kind,
            moved.as_deref(),
            change["diff"].as_str().unwrap_or(""),
        ));
    }
    let mut title = titles.join(", ");
    if !title.is_empty() && v["status"] == "declined" {
        title.push_str(" (declined)");
    }
    Some((title, patch))
}

/// `path` relative to `root`, comparing them as the platform does. On
/// Windows a verbatim prefix (`\\?\`, which a canonical session directory
/// has), `/` separators and letter case do not matter. `None` when `path`
/// is not strictly under `root`. The rest keeps the separators `path`
/// wrote.
pub(crate) fn relative_to(path: &str, root: &Path) -> Option<String> {
    let plain = plain_path(path, cfg!(windows));
    let base = plain_path(&root.to_string_lossy(), cfg!(windows));
    let mut rest = Path::new(&plain).components();
    for want in Path::new(&base).components() {
        let got = rest.next()?;
        let same = if cfg!(windows) {
            got.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&want.as_os_str().to_string_lossy())
        } else {
            got == want
        };
        if !same {
            return None;
        }
    }
    let rest = rest.as_path().to_string_lossy();
    if rest.is_empty() {
        return None;
    }
    // Normalizing rewrote only the prefix and the separators, so the rest
    // is the same number of bytes at the end of `path`.
    let start = path.len().checked_sub(rest.len());
    Some(match start {
        Some(start) if plain.ends_with(&*rest) && path.is_char_boundary(start) => {
            path[start..].to_owned()
        }
        _ => rest.into_owned(),
    })
}

/// A path as `windows` compares it: without a verbatim prefix
/// (`\\?\C:\…` → `C:\…`, `\\?\UNC\server\…` → `\\server\…`) and with `\`
/// separators. Unchanged elsewhere.
fn plain_path(path: &str, windows: bool) -> String {
    if !windows {
        return path.to_owned();
    }
    let path = match path.strip_prefix(r"\\?\") {
        Some(rest)
            if rest
                .get(..4)
                .is_some_and(|p| p.eq_ignore_ascii_case(r"UNC\")) =>
        {
            format!(r"\\{}", &rest[4..])
        }
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_owned(),
        _ => path.to_owned(),
    };
    path.replace('/', "\\")
}

/// One file's change as a unified patch. Codex records an edit as its hunks
/// and an added or deleted file as its whole content.
fn unified(path: &str, kind: &str, moved: Option<&str>, diff: &str) -> String {
    if diff.starts_with("diff --git ") {
        let mut out = diff.to_owned();
        if !out.ends_with('\n') {
            out.push('\n');
        }
        return out;
    }
    let to = moved.unwrap_or(path);
    let mut out = format!("diff --git a/{path} b/{to}\n");
    if !diff.starts_with("--- ") {
        let (old, new) = match kind {
            "add" => ("/dev/null".to_owned(), format!("b/{to}")),
            "delete" => (format!("a/{path}"), "/dev/null".to_owned()),
            _ => (format!("a/{path}"), format!("b/{to}")),
        };
        out.push_str(&format!("--- {old}\n+++ {new}\n"));
    }
    let whole = matches!(kind, "add" | "delete") && !diff.starts_with(['@', '-']);
    if whole && !diff.is_empty() {
        let (sign, header) = if kind == "add" {
            ('+', format!("@@ -0,0 +1,{} @@\n", diff.lines().count()))
        } else {
            ('-', format!("@@ -1,{} +0,0 @@\n", diff.lines().count()))
        };
        out.push_str(&header);
        for line in diff.lines() {
            out.push(sign);
            out.push_str(line);
            out.push('\n');
        }
    } else {
        out.push_str(diff);
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// The messages one stored item shows: usually one. A tool call that
/// recorded its result (an MCP call) or a file change with its patch shows
/// the call, then the result paired to it by call id. `Some(empty)` for an
/// item this reader knows that has nothing to show (reasoning kept only
/// encrypted, a bootstrap wrapper, an empty message); `None` for an item it
/// does not support or cannot read, which makes the history partial. `cwd`
/// is the thread's directory: relative image paths and changed files are
/// under it.
pub(crate) fn project_all(
    id: &str,
    v: &Value,
    ts: i64,
    cwd: Option<&Path>,
) -> Option<Vec<Message>> {
    let preview_root = cwd;
    let questions = if v["type"] == "agentMessage" {
        crate::questions::parse(v, id, "")
            .map(|q| q.questions)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut previews = Vec::new();
    let mut status = "";
    // A call's result, shown after it.
    let mut result: Option<String> = None;
    let (role, kind, body, phase, tool) = match v["type"].as_str()? {
        "userMessage" => (
            Role::User,
            MessageKind::Text,
            {
                let mut parts = Vec::new();
                for part in v["content"].as_array()? {
                    match part["type"].as_str() {
                        // An answer to async questions is the app's tags.
                        Some("text") => parts.extend(part["text"].as_str().and_then(|s| {
                            crate::questions::reply_text(s)
                                .map(std::borrow::Cow::Owned)
                                .or_else(|| {
                                    (!is_wrapper(s)).then(|| crate::codex::display_prompt(s))
                                })
                        })),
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
        // Reasoning kept only encrypted has an empty summary: nothing to show.
        "reasoning" => (
            Role::Assistant,
            MessageKind::Text,
            v["summary"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().or_else(|| v["text"].as_str()))
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            "reasoning".into(),
            "".into(),
        ),
        "commandExecution" => {
            // A non-zero exit fails the command whatever its status says.
            status = if v["exitCode"].as_i64().is_some_and(|code| code != 0) {
                "failed"
            } else {
                item_status(v)
            };
            (
                Role::Assistant,
                MessageKind::ToolCall,
                format!(
                    "{}\n{}",
                    v["command"].as_str().unwrap_or(""),
                    clip(v["aggregatedOutput"].as_str().unwrap_or(""))
                ),
                "".into(),
                "shell".into(),
            )
        }
        "collabAgentToolCall" => {
            let tool = v["tool"].as_str().unwrap_or("agent");
            status = item_status(v);
            (
                Role::Assistant,
                MessageKind::ToolCall,
                clip(&collab_call(v, tool)),
                "".into(),
                tool.into(),
            )
        }
        "mcpToolCall" | "dynamicToolCall" => {
            let tool = v["tool"].as_str().unwrap_or("tool");
            status = item_status(v);
            if v["type"] == "mcpToolCall" {
                result = mcp_result(v, tool);
            }
            (
                Role::Assistant,
                MessageKind::ToolCall,
                format!("{tool} {}", clip(&text(&v["arguments"]))),
                "".into(),
                tool.into(),
            )
        }
        // Shaped like the diffs other sources show (`diff` call and result).
        "fileChange" => {
            let (title, patch) = file_change(v, cwd)?;
            status = item_status(v);
            result = (!patch.is_empty()).then(|| crate::text::clip(&patch, 32 * 1024));
            (
                Role::Assistant,
                MessageKind::ToolCall,
                clip(&title),
                "".into(),
                "diff".into(),
            )
        }
        "webSearch" => (
            Role::Assistant,
            MessageKind::ToolCall,
            clip(&web_search(v)),
            "".into(),
            "web_search".into(),
        ),
        // The image's own bytes (`result`) are never read: `read` strips
        // them, and the preview comes from the file the app saved.
        "imageGeneration" => {
            let mut lines = Vec::new();
            if item_status(v) == "failed" {
                let failure = v["failure"]
                    .as_str()
                    .or_else(|| v["failure"]["message"].as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                lines.push(match failure {
                    Some(failure) => format!("Image generation failed: {failure}"),
                    None => "Image generation failed".to_owned(),
                });
            } else {
                lines.push("Generated image".to_owned());
                if let Some(saved) = v["savedPath"].as_str().filter(|s| !s.is_empty()) {
                    let preview = crate::codex::home().and_then(|home| {
                        crate::inline_image::codex_generated(
                            Path::new(saved),
                            &home.join("generated_images"),
                        )
                    });
                    if preview.is_none() {
                        lines.push(crate::inline_image::UNAVAILABLE.to_owned());
                    }
                    previews.extend(preview);
                }
            }
            if let Some(prompt) = v["revisedPrompt"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                lines.push(prompt.to_owned());
            }
            (
                Role::System,
                MessageKind::Text,
                clip(&lines.join("\n")),
                String::new(),
                String::new(),
            )
        }
        "plan" => (
            Role::Assistant,
            MessageKind::Text,
            strip_hidden_blocks(v["text"].as_str()?),
            "plan".into(),
            "".into(),
        ),
        "enteredReviewMode" | "exitedReviewMode" => {
            let head = if v["type"] == "enteredReviewMode" {
                "Review started"
            } else {
                "Review finished"
            };
            let review = v["review"].as_str().map(str::trim).unwrap_or("");
            (
                Role::System,
                MessageKind::Text,
                clip(&if review.is_empty() {
                    head.to_owned()
                } else {
                    format!("{head}\n{review}")
                }),
                String::new(),
                String::new(),
            )
        }
        "imageView" => {
            let path = v["path"].as_str()?;
            let preview = preview_root.and_then(|root| crate::inline_image::codex(v, Some(root)));
            // The receiver-bound preview belongs to the user turn. This
            // record only reports the provider's subsequent view.
            let uploaded = crate::attachments::viewed_name(path);
            let name = uploaded
                .map(std::borrow::Cow::Borrowed)
                .unwrap_or(Path::new(path).file_name()?.to_string_lossy());
            let label = if preview.is_some() || uploaded.is_some() {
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
    // A user message's parts were each checked for wrappers already; an
    // answer may start like a tag.
    if body.trim().is_empty()
        || (kind == MessageKind::Text && v["type"] != "userMessage" && is_wrapper(&body))
    {
        return Some(Vec::new());
    }
    // Pagination qualifies row IDs by turn. Live question responses use the
    // original provider call ID recorded in the structured item.
    let call_id = if questions.is_empty() {
        id
    } else {
        v["id"].as_str().unwrap_or(id)
    };
    let call = Message {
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
        text_text: None,
        tool_status: status.into(),
    };
    let result = result.map(|text| Message {
        id: format!("sqlite:{id}#result"),
        role: Role::Tool,
        kind: MessageKind::ToolResult,
        text,
        phase: String::new(),
        questions: Vec::new(),
        preview_jpegs: Vec::new(),
        ..call.clone()
    });
    Some(std::iter::once(call).chain(result).collect())
}
/// Turn usage of a paginated thread (ADR 0010). Its SQLite projection has no
/// token records, but the app-server still writes the thread's rollout; read
/// it incrementally with the transcript tracker and place each summary after
/// the last item of its turn.
#[derive(Default)]
struct RolloutUsage {
    path: Option<PathBuf>,
    offset: u64,
    tracker: crate::usage::Tracker,
    summaries: Vec<(String, Message)>,
    prefix: Option<Context>,
    saved: u64,
}

/// No raw transcript. Reuse the accounting state through the last complete
/// line, even in an active turn. Provider data remains authoritative.
#[derive(serde::Serialize, serde::Deserialize)]
struct UsageIndex {
    offset: u64,
    digest: [u8; 32],
    tracker: crate::usage::Tracker,
    summaries: Vec<(String, String, u64, muster_proto::v1::TurnUsage)>,
}
impl RolloutUsage {
    fn restore(
        &mut self,
        root: &Path,
        id: &str,
        path: &Path,
        file: &mut std::fs::File,
    ) -> Option<()> {
        use std::io::Read;
        let bytes = crate::history_store::read_usage(root, id, path)?;
        let index: UsageIndex = serde_json::from_slice(&bytes).ok()?;
        if index.offset > file.metadata().ok()?.len() {
            return None;
        }
        let mut prefix = Context::new(&SHA256);
        let mut input = file.take(index.offset);
        let mut buf = vec![0; 64 * 1024];
        while input.limit() > 0 {
            let n = input.read(&mut buf).ok()?;
            if n == 0 {
                return None;
            }
            prefix.update(&buf[..n]);
        }
        if prefix.clone().finish().as_ref() != index.digest {
            return None;
        }
        self.prefix = Some(prefix);
        self.saved = index.offset;
        self.offset = index.offset;
        self.tracker = index.tracker;
        self.summaries = index
            .summaries
            .into_iter()
            .map(|(turn, key, ts, sum)| (turn, crate::usage::summary(key, ts, sum)))
            .collect();
        Some(())
    }

    fn checkpoint(&mut self, root: &Path, id: &str, path: &Path) -> Option<()> {
        let index = UsageIndex {
            offset: self.offset,
            digest: self.prefix.clone()?.finish().as_ref().try_into().ok()?,
            tracker: self.tracker.clone(),
            summaries: self
                .summaries
                .iter()
                .filter_map(|(turn, m)| {
                    Some((turn.clone(), m.id.clone(), m.ts_unix, m.usage.clone()?))
                })
                .collect(),
        };
        let body = serde_json::to_vec(&index).ok()?;
        crate::history_store::write_usage(root, id, path, &body)?;
        self.saved = self.offset;
        Some(())
    }

    fn refresh(&mut self, d: &Discovered, cache: Option<&Path>) {
        use std::io::{Read, Seek};
        // Codex compressed the rollout (or restored it) under another name:
        // bind again and read the new file from its start.
        if self.path.as_ref().is_some_and(|path| !path.exists()) {
            *self = Self::default();
        }
        if self.path.is_none() {
            self.path = receipt_rollout(d);
        }
        let Some(path) = self.path.clone() else {
            return;
        };
        if crate::transcript::compressed(&path) {
            // A compressed rollout is finished: it is streamed once, and
            // again only when it is replaced. `offset` is its stored size.
            let len = std::fs::metadata(&path).map_or(0, |m| m.len());
            if len == self.offset {
                return;
            }
            *self = Self {
                path: Some(path.clone()),
                ..Default::default()
            };
            if let Ok(input) = crate::transcript::reader(&path) {
                self.read_lines(std::io::BufReader::new(input), 0);
                self.offset = len;
            }
            return;
        }
        let Ok(mut file) = std::fs::File::open(&path) else {
            return;
        };
        let len = file.metadata().map_or(0, |m| m.len());
        if len < self.offset {
            // Rewritten: start over rather than attribute stale counts.
            *self = Self {
                path: Some(path.clone()),
                ..Default::default()
            };
        }
        let cache = cache.filter(|_| cfg!(unix));
        if self.offset == 0
            && let Some(root) = cache
        {
            self.prefix = Some(Context::new(&SHA256));
            self.restore(root, &d.id, &path, &mut file);
        }
        if file.seek(std::io::SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        let input = std::io::BufReader::new(file.take(len - self.offset));
        self.offset = self.read_lines(input, self.offset);
        if self.offset.saturating_sub(self.saved) >= 1 << 20
            && let Some(root) = cache
        {
            self.checkpoint(root, &d.id, &path);
        }
    }

    /// Counts the complete lines of `input`, whose first byte is at
    /// `offset`; returns where the first line not read starts. A line still
    /// being written is read again next time.
    fn read_lines(&mut self, mut input: impl std::io::BufRead, mut offset: u64) -> u64 {
        let mut line = Vec::new();
        loop {
            line.clear();
            match input.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) if line.last() != Some(&b'\n') => break,
                Ok(n) => {
                    if let Some(prefix) = &mut self.prefix {
                        prefix.update(&line);
                    }
                    let at = offset;
                    offset += n as u64;
                    let Ok(record) = serde_json::from_slice::<Value>(&line) else {
                        continue;
                    };
                    if let Some(summary) = self.tracker.codex(at, &record) {
                        self.summaries
                            .push((self.tracker.turn().to_owned(), summary));
                    }
                }
            }
        }
        offset
    }

    /// Recompute summary positions over both halves. Keep the old prefix in
    /// place only if every summary still belongs at the same index with the
    /// same contents. In particular, a turn may now extend into the tail.
    fn place(&self, previous: &[Message], reused: usize, tail: &mut Vec<Message>) -> usize {
        fn prefix(previous: &[Message], reused: usize) -> impl Iterator<Item = &Message> {
            previous
                .iter()
                .filter(|m| m.kind != MessageKind::TurnSummary)
                .take(reused)
        }
        let mut last = HashMap::new();
        if !self.summaries.is_empty() {
            for (index, message) in prefix(previous, reused).chain(tail.iter()).enumerate() {
                if let Some((turn, _)) = message
                    .id
                    .strip_prefix("sqlite:")
                    .and_then(|id| id.split_once(':'))
                {
                    last.insert(turn, index);
                }
            }
        }
        let mut at: Vec<_> = self
            .summaries
            .iter()
            .filter_map(|(turn, summary)| Some((*last.get(turn.as_str())?, summary)))
            .collect();
        // Match insertion from the end, including reverse order for ties.
        at.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
        at.reverse();
        let split = at.partition_point(|(index, _)| *index < reused);
        let keep = reused + split;
        let intact = previous.get(..keep).is_some_and(|old| {
            old.iter()
                .enumerate()
                .filter(|(_, m)| m.kind == MessageKind::TurnSummary)
                .eq(at[..split]
                    .iter()
                    .enumerate()
                    .map(|(i, (index, m))| (index + 1 + i, *m)))
        }) && previous
            .get(keep)
            .is_none_or(|m| m.kind != MessageKind::TurnSummary);
        let (skip, start, placements) = if intact {
            (keep, reused, &at[split..])
        } else {
            (0, 0, &at[..])
        };
        if !intact || !placements.is_empty() {
            let mut next = Vec::with_capacity(reused - start + tail.len() + placements.len());
            let mut inserts = placements.iter().peekable();
            let older = prefix(previous, reused - start).cloned();
            for (index, message) in older.chain(tail.drain(..)).enumerate() {
                next.push(message);
                while let Some((_, summary)) = inserts.next_if(|(pos, _)| *pos == index + start) {
                    next.push((*summary).clone());
                }
            }
            *tail = next;
        }
        skip
    }
}

const HISTORY_ROWS: usize = 10_000;
const HISTORY_BYTES: u64 = 64 << 20;
const OVERLAP: usize = 64;
const RECHECK: Duration = Duration::from_secs(10);

/// Verify the old rows without rebuilding a second transcript. Frame every
/// variable-length field, include the projection order, and keep no raw JSON.
/// Rows whose previews depend on files must also be projected on every audit.
struct PrefixProof {
    /// Exact UTF-8 size of the already bounded JSON. Rechecking the same
    /// bytes does not need a second SQL pass counting Unicode characters.
    octets: usize,
    digest: ring::digest::Digest,
    previews: Vec<usize>,
}

fn hash_field(hash: &mut Context, bytes: &[u8]) {
    hash.update(&(bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

fn hash_row(hash: &mut Context, row: &rusqlite::Row<'_>) -> Option<()> {
    for i in [0, 1, 2, 5] {
        let rusqlite::types::ValueRef::Text(value) = row.get_ref(i).ok()? else {
            return None;
        };
        hash_field(hash, value);
    }
    for i in [3, 6] {
        hash.update(&row.get::<_, i64>(i).ok()?.to_le_bytes());
    }
    Some(())
}

fn hash_previews(hash: &mut Context, shown: &[Message]) {
    hash.update(&(shown.len() as u64).to_le_bytes());
    for message in shown {
        hash_field(hash, message.text.as_bytes());
        hash.update(&(message.preview_jpegs.len() as u64).to_le_bytes());
        for image in &message.preview_jpegs {
            hash.update(&image.sha256);
            hash_field(hash, &image.jpeg);
        }
    }
}

/// A complete snapshot can lend its older projected messages to subsequent
/// reads. Never split an ordinal or reuse a partial / deduplicated window.
struct Prefix {
    proof: Option<PrefixProof>,
    ordinal: i64,
    rows: usize,
    bytes: u64,
    messages: usize,
}

impl Prefix {
    fn verified(&self, db: &Connection, d: &Discovered) -> Option<()> {
        let proof = self.proof.as_ref()?;
        let mut query = db
            .prepare(&item_query(" AND rollout_ordinal < ?3", false))
            .ok()?;
        let mut rows = query
            .query((&d.id, (self.rows + 1) as i64, self.ordinal))
            .ok()?;
        let mut hash = Context::new(&SHA256);
        let mut previews = proof.previews.iter().copied().peekable();
        let mut remaining = proof.octets;
        for i in 0..self.rows {
            let row = rows.next().ok()??;
            let raw = row.get_ref(2).ok()?.as_bytes().ok()?;
            remaining = remaining.checked_sub(raw.len())?;
            hash_row(&mut hash, row)?;
            if previews.next_if_eq(&i).is_some() {
                // A changed row may now have a different per-item limit.
                let limit = if row.get::<_, String>(5).ok()? == "userMessage" {
                    16 << 20
                } else {
                    1 << 20
                };
                if raw.len() > limit && std::str::from_utf8(raw).ok()?.chars().count() > limit {
                    return None;
                }
                let id = format!(
                    "{}:{}",
                    row.get::<_, String>(0).ok()?,
                    row.get::<_, String>(1).ok()?
                );
                let json = serde_json::from_slice(raw).ok()?;
                let shown = project_all(&id, &json, row.get(3).ok()?, Some(&d.meta.cwd))?;
                hash_previews(&mut hash, &shown);
            }
        }
        (remaining == 0
            && rows.next().ok()?.is_none()
            && hash.finish().as_ref() == proof.digest.as_ref())
        .then_some(())
    }
}

struct Window {
    messages: Vec<Message>,
    partial: bool,
    prefix: Option<Prefix>,
}

pub(crate) struct History {
    d: Discovered,
    previous: Vec<Message>,
    cursor: Option<Cursor>,
    prefix: Option<Prefix>,
    incremental: bool,
    last_full: Option<Instant>,
    unchanged: std::cell::Cell<Option<(SystemTime, u64)>>,
    notice: String,
    usage: RolloutUsage,
    cache: Option<PathBuf>,
}
impl History {
    pub fn new(d: Discovered) -> Self {
        Self {
            d,
            previous: Vec::new(),
            cursor: None,
            prefix: None,
            incremental: false,
            last_full: None,
            unchanged: Default::default(),
            notice: String::new(),
            usage: RolloutUsage::default(),
            cache: None,
        }
    }
    pub(crate) fn with_cache(mut self, root: Option<PathBuf>) -> Self {
        self.cache = root;
        self
    }
    fn due(&self) -> bool {
        self.last_full.is_none_or(|at| at.elapsed() >= RECHECK)
    }

    fn tail(
        &self,
        db: &Connection,
        cursor: Option<Cursor>,
        audit: bool,
    ) -> Option<(Vec<Message>, usize)> {
        let prefix = self.prefix.as_ref()?;
        let (old, new) = (self.cursor?, cursor?);
        if new.0 < old.0 || new.1 < old.1 {
            return None;
        }
        if audit {
            prefix.verified(db, &self.d)?;
        } else {
            // The count checks the old side of the split without fetching any
            // item JSON. Deletions, rollback and a moving window need a rebuild.
            let count: i64 = db
                .query_row(
                    "SELECT count(*) FROM thread_items WHERE thread_id=?1 AND rollout_ordinal < ?2",
                    (&self.d.id, prefix.ordinal),
                    |row| row.get(0),
                )
                .ok()?;
            if count != prefix.rows as i64 {
                return None;
            }
        }
        let tail = read_window(
            db,
            &self.d,
            (HISTORY_ROWS - prefix.rows).min(256),
            (HISTORY_BYTES - prefix.bytes).min(8 << 20),
            Some(prefix.ordinal),
        )
        .ok()?;
        if tail.partial {
            return None;
        }
        let ids: HashSet<_> = tail.messages.iter().map(|m| m.id.as_str()).collect();
        if self
            .previous
            .iter()
            .filter(|m| m.kind != MessageKind::TurnSummary)
            .take(prefix.messages)
            .any(|m| ids.contains(m.id.as_str()))
        {
            return None;
        }
        Some((tail.messages, prefix.messages))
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
    fn progress(&self) -> Option<muster_proto::v1::TurnProgress> {
        self.usage.tracker.progress()
    }
    fn transcript_notice(&self) -> &str {
        &self.notice
    }
    fn path(&self) -> &Path {
        &self.d.path
    }
    fn stamp(&self) -> std::io::Result<(SystemTime, u64)> {
        crate::discovery::sqlite_stamp(&self.d.path)
    }
    fn changed_stamp(
        &self,
        prior: (SystemTime, u64),
    ) -> std::io::Result<Option<(SystemTime, u64)>> {
        let current = self.stamp()?;
        if current == prior {
            // The last advancing cursor can also carry an edit in the
            // reused prefix. Recheck even if there are no further writes.
            return Ok((self.incremental && self.due()).then_some(current));
        }
        // Keep the previous file stamp unconsumed. Reconcile unmarked edits
        // even if this is the final write and the provider cursor never moves.
        if let Some(cursor) = self.cursor
            && !self.due()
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
        let started = Instant::now();
        let audit = self.due() || cursor == self.cursor;
        let (mut messages, partial, reused) =
            if let Some((tail, reused)) = self.tail(&tx, cursor, audit) {
                (tail, false, reused)
            } else {
                let full = read_window(&tx, &self.d, HISTORY_ROWS, HISTORY_BYTES, None)
                    .map_err(std::io::Error::other)?;
                self.prefix = full.prefix;
                (full.messages, full.partial, 0)
            };
        drop(tx);
        let items = started.elapsed();
        let cold = self.last_full.is_none();
        let had_usage = !self.usage.summaries.is_empty();
        self.usage.refresh(&self.d, self.cache.as_deref());
        self.incremental = reused != 0 && !audit;
        let skip = if had_usage || !self.usage.summaries.is_empty() {
            self.usage.place(&self.previous, reused, &mut messages)
        } else {
            reused
        };
        let total = started.elapsed();
        if cold || total.as_millis() >= 250 {
            log::info!(
                "Codex history cold={cold} reused={reused} records={} items_ms={} usage_ms={} indexed_bytes={}",
                messages.len(),
                items.as_millis(),
                (total - items).as_millis(),
                self.usage.saved
            );
        }
        self.unchanged.set(None);
        self.cursor = cursor;
        if !self.incremental {
            self.last_full = Some(Instant::now());
        }
        self.notice = if partial {
            "Showing available Codex local history; some items exceed the supported history window or format.".into()
        } else if skip == 0 && messages.is_empty() {
            "Codex has no readable local history for this conversation.".into()
        } else {
            String::new()
        };
        let old = &self.previous[skip..];
        let append = messages.starts_with(old);
        let next = if append {
            let delta = messages.split_off(old.len());
            self.previous.extend_from_slice(&delta);
            delta
        } else {
            self.previous.truncate(skip);
            self.previous.append(&mut messages);
            self.previous.clone()
        };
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

/// A first frame while the full viewer catches up. Never use this slice as a
/// cursor, a usage baseline or a source for earlier pages.
pub(crate) fn preview(
    d: &Discovered,
    turns: u32,
    uploads: Option<&Path>,
) -> Option<muster_proto::v1::AgentMessagePage> {
    let db = open(&d.path).ok()?;
    let Window {
        messages: mut recent,
        partial,
        ..
    } = read_window(&db, d, 256, 2 << 20, None).ok()?;
    if partial && let Some(first) = recent.iter().position(muster_proto::outline::starts_turn) {
        recent.drain(..first);
    }
    if recent.is_empty() {
        return None;
    }
    crate::attachments::project(uploads, &d.id, &mut recent);
    let request = muster_proto::v1::AgentMessagesRequest {
        session: d.id.clone(),
        turns: turns.min(muster_proto::outline::TURNS),
        ..Default::default()
    };
    let mut page =
        muster_proto::outline::Outline::default().page(&recent, &request, Message::to_proto);
    page.has_more |= partial;
    Some(page)
}

fn item_query(range: &str, measure: bool) -> String {
    let size = if measure { "length(item)" } else { "NULL" };
    format!(
        "SELECT turn_id, item_id, item, created_at_ms, {size}, item_type, rollout_ordinal FROM (\
             SELECT turn_id, item_id, created_at_ms, item_type, rollout_ordinal, \
             CASE WHEN item_type='imageGeneration' AND json_valid(item_json) \
             THEN json_remove(item_json, '$.result') ELSE item_json END AS item \
             FROM thread_items WHERE thread_id=?1{range}) \
             ORDER BY rollout_ordinal DESC, item_id LIMIT ?2",
    )
}

fn read_window(
    db: &Connection,
    d: &Discovered,
    limit: usize,
    byte_limit: u64,
    from: Option<i64>,
) -> Result<Window, String> {
    let start = Instant::now();
    let mut projection = Duration::ZERO;
    // A generated image's item carries the image itself as base64 (`result`,
    // megabytes): read the item without it, and measure what remains.
    let range = if from.is_some() {
        " AND rollout_ordinal >= ?3"
    } else {
        ""
    };
    let mut q = db
        .prepare(&item_query(range, true))
        .map_err(|e| e.to_string())?;
    let n = (limit + 1) as i64;
    let mut rows = match from {
        Some(first) => q.query((&d.id, n, first)),
        None => q.query((&d.id, n)),
    }
    .map_err(|e| e.to_string())?;
    let mut messages = Vec::new();
    let mut count = 0;
    let mut bytes = 0;
    let mut partial = false;
    let mut ids = HashSet::new();
    let mut unique = true;
    let mut split = None;
    let mut oldest_tail = None;
    let mut octets = 0;
    let mut proof = (limit == HISTORY_ROWS).then(|| (Context::new(&SHA256), Vec::new()));
    while let Some(r) = rows.next().map_err(|e| e.to_string())? {
        if count == OVERLAP && limit == HISTORY_ROWS {
            split = oldest_tail
                .filter(|&ordinal| r.get::<_, i64>(6).is_ok_and(|n| n < ordinal))
                .map(|ordinal| (ordinal, bytes, messages.len()));
        } else if count + 1 == OVERLAP {
            oldest_tail = r.get::<_, i64>(6).ok();
        }
        count += 1;
        let len = r.get::<_, i64>(4).map_err(|e| e.to_string())?.max(0) as u64;
        if count > limit || bytes + len > byte_limit {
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
        let projecting = Instant::now();
        let value = serde_json::from_str::<Value>(&raw).ok();
        match value
            .as_ref()
            .and_then(|v| project_all(&id, v, r.get(3).ok()?, Some(&d.meta.cwd)))
        {
            // Rows come newest first and are reversed at the end: an item's
            // own messages go in backwards to keep their order.
            Some(shown) => {
                if count > OVERLAP
                    && let Some((hash, previews)) = &mut proof
                {
                    octets += raw.len();
                    if hash_row(hash, r).is_none() {
                        proof = None;
                    } else if value.as_ref().is_some_and(|v| match v["type"].as_str() {
                        Some("imageView" | "imageGeneration") => true,
                        Some("userMessage") => v["content"].as_array().is_some_and(|parts| {
                            parts.iter().any(|part| {
                                matches!(part["type"].as_str(), Some("image" | "localImage"))
                            })
                        }),
                        _ => false,
                    }) {
                        previews.push(count - OVERLAP - 1);
                        hash_previews(hash, &shown);
                    }
                }
                for m in shown.into_iter().rev() {
                    if ids.insert(m.id.clone()) {
                        messages.push(m);
                    } else {
                        unique = false;
                    }
                }
            }
            // Only an item this reader cannot show makes the history partial.
            None => partial = true,
        }
        projection += projecting.elapsed();
    }
    messages.reverse();
    let elapsed = start.elapsed();
    if elapsed >= Duration::from_millis(50) {
        log::info!(
            "Codex history rows={count} read_ms={} projection_ms={}",
            (elapsed - projection).as_millis(),
            projection.as_millis()
        );
    }
    let prefix = split
        .filter(|&(_, _, tail)| !partial && unique && messages.len() > tail)
        .map(|(ordinal, tail_bytes, tail_messages)| Prefix {
            proof: proof.map(|(hash, previews)| PrefixProof {
                octets,
                digest: hash.finish(),
                previews,
            }),
            ordinal,
            rows: count - OVERLAP,
            bytes: bytes - tail_bytes,
            messages: messages.len() - tail_messages,
        });
    Ok(Window {
        messages,
        partial,
        prefix,
    })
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
    #[test]
    fn changed_paths_are_shown_under_the_session_directory() {
        // A canonical Windows directory has a verbatim prefix; the paths
        // Codex reports may not, and may join with `/`.
        for (raw, plain) in [
            (r"\\?\D:\Temp\work", r"D:\Temp\work"),
            (r"\\?\D:\Temp\work/notes.txt", r"D:\Temp\work\notes.txt"),
            (r"\\?\UNC\server\share\work", r"\\server\share\work"),
            (r"\\?\unc\server\share", r"\\server\share"),
            (r"D:/Temp/work", r"D:\Temp\work"),
            (r"\\?\Volume{0}\work", r"\\?\Volume{0}\work"),
        ] {
            assert_eq!(plain_path(raw, true), plain, "{raw}");
        }
        assert_eq!(plain_path("/work/a", false), "/work/a");
        let root = std::env::temp_dir().join("work");
        let sep = std::path::MAIN_SEPARATOR;
        let root_text = root.to_string_lossy();
        assert_eq!(
            relative_to(&format!("{root_text}/notes.txt"), &root).as_deref(),
            Some("notes.txt")
        );
        assert_eq!(
            relative_to(&format!("{root_text}{sep}src{sep}a.rs"), &root).as_deref(),
            Some(format!("src{sep}a.rs").as_str())
        );
        // The rest keeps the separators the path was written with.
        assert_eq!(
            relative_to(&format!("{root_text}/src/a.rs"), &root).as_deref(),
            Some("src/a.rs")
        );
        assert_eq!(relative_to(&root_text, &root), None);
        assert_eq!(
            relative_to(&format!("{root_text}-other{sep}a"), &root),
            None
        );
        #[cfg(windows)]
        {
            let verbatim = std::path::PathBuf::from(format!(r"\\?\{root_text}"));
            let lower = root_text.to_lowercase();
            assert_eq!(
                relative_to(&format!("{lower}/notes.txt"), &verbatim).as_deref(),
                Some("notes.txt")
            );
            assert_eq!(
                relative_to(&format!(r"\\?\{root_text}\src/a.rs"), &root).as_deref(),
                Some("src/a.rs")
            );
        }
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

/// Stored items the reader used to drop, misread or count as unsupported
/// (synthetic fixtures; every value is invented).
#[cfg(test)]
mod item_gap_tests {
    use super::*;
    use serde_json::json;
    const ID: &str = "33333333-3333-4333-8333-333333333333";

    /// A thread store with one thread at `/workspace/example` whose rollout
    /// is registered as `rollout`, and its items.
    fn store(dir: &Path, rollout: &str, items: &[(&str, Value)]) -> (Connection, Discovered) {
        let state = Connection::open(dir.join("state_5.sqlite")).unwrap();
        state.execute_batch("CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,updated_at INTEGER,source TEXT,thread_source TEXT,originator TEXT,history_mode TEXT,attached_thread_parent_id TEXT,archived INTEGER,rollout_path TEXT);").unwrap();
        state
            .execute(
                "INSERT INTO threads VALUES(?1,'Example','/workspace/example',10,'vscode','user','Codex Desktop','paginated',NULL,0,?2)",
                (ID, dir.join(rollout).to_str().unwrap()),
            )
            .unwrap();
        let db = Connection::open(dir.join("thread_history_1.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE thread_items(thread_id TEXT,turn_id TEXT,item_id TEXT,item_json TEXT,created_at_ms INTEGER,rollout_ordinal INTEGER,item_type TEXT);").unwrap();
        for (ordinal, (item, value)) in items.iter().enumerate() {
            insert(&db, ordinal, item, value);
        }
        let mut found = Vec::new();
        merge(dir, &mut found);
        (db, found.remove(0))
    }

    fn insert(db: &Connection, ordinal: usize, item: &str, value: &Value) {
        db.execute(
            "INSERT INTO thread_items VALUES(?1,'t1',?2,?3,1000,?4,?5)",
            (
                ID,
                item,
                value.to_string(),
                ordinal as i64,
                value["type"].as_str().unwrap(),
            ),
        )
        .unwrap();
    }

    fn user(text: &str) -> Value {
        json!({"type":"userMessage","content":[{"type":"text","text":text}]})
    }

    fn long_thread(home: &Path) -> (Connection, History) {
        let (db, d) = store(home, "rollout.jsonl", &[]);
        db.execute_batch("CREATE TABLE thread_history_projection_state(thread_id TEXT PRIMARY KEY,next_rollout_byte_offset INTEGER,next_rollout_ordinal INTEGER);").unwrap();
        db.execute(
            "INSERT INTO thread_history_projection_state VALUES(?1,100,100)",
            [ID],
        )
        .unwrap();
        for i in 0..100 {
            insert(&db, i, &i.to_string(), &user(&format!("row {i}")));
        }
        let mut viewer = History::new(d);
        assert_eq!(viewer.poll().unwrap().messages.len(), 100);
        (db, viewer)
    }

    fn advance(db: &Connection) {
        db.execute("UPDATE thread_history_projection_state SET next_rollout_ordinal=next_rollout_ordinal+1",[]).unwrap();
    }

    fn check_projection(viewer: &mut History, expected_reset: bool) -> Polled {
        let old = viewer.previous.clone();
        let delta = viewer.poll().unwrap();
        assert_eq!(delta.reset, expected_reset);
        let mut applied = if delta.reset { Vec::new() } else { old };
        applied.extend_from_slice(&delta.messages);
        let mut cold = History::new(viewer.d.clone());
        assert_eq!(applied, cold.poll().unwrap().messages);
        assert_eq!(viewer.transcript_notice(), cold.transcript_notice());
        assert_eq!(viewer.progress(), cold.progress());
        delta
    }

    #[tokio::test]
    async fn idle_history_keeps_its_stamp_until_an_observer_returns() {
        use crate::{AgentConfig, AgentService};
        let dir = tempfile::tempdir().unwrap();
        let (db, viewer) = long_thread(dir.path());
        let service = AgentService::start(AgentConfig {
            codex_home: None,
            claude_home: None,
            claude_desktop: None,
            deepseek_home: None,
            poll: Duration::from_secs(600),
            ..Default::default()
        });
        let _scan = service.scan_lock.lock().await;
        service
            .inner
            .lock()
            .unwrap()
            .catalog
            .insert(ID.to_owned(), viewer.d);
        service.ensure_open(ID).await.unwrap();
        let stamp = || service.inner.lock().unwrap().open[ID].stat;
        let before = stamp();
        service
            .inner
            .lock()
            .unwrap()
            .open
            .get_mut(ID)
            .unwrap()
            .last_used -= Duration::from_secs(5);
        let demand = service.observation_demand(ID);
        assert!(demand());
        service
            .inner
            .lock()
            .unwrap()
            .open
            .get_mut(ID)
            .unwrap()
            .last_used -= Duration::from_secs(10);
        let _catalog = service.watch_catalog();
        let _filtered = service.watch_events(true);
        let _other = service.watch_session("other");
        assert!(!demand());
        {
            let _full = service.watch_events(false);
            assert!(demand());
        }
        let all = service.subscribe();
        assert!(demand());
        drop(all);
        assert!(!demand());
        insert(&db, 100, "late", &user("while idle"));
        advance(&db);
        service.poll_open().await;
        assert_eq!(stamp(), before);
        let _watch = service.watch_session(ID);
        assert!(demand());
        service.poll_open().await;
        assert_eq!(
            service.inner.lock().unwrap().open[ID]
                .messages
                .last()
                .unwrap()
                .text,
            "while idle"
        );
        drop(_watch);
        insert(&db, 101, "later", &user("reopen"));
        advance(&db);
        service.ensure_open(ID).await.unwrap();
        assert_eq!(
            service.inner.lock().unwrap().open[ID]
                .messages
                .last()
                .unwrap()
                .text,
            "reopen"
        );
    }

    #[test]
    fn audit_proves_the_entire_prefix_including_same_size_edits_and_order() {
        let dir = tempfile::tempdir().unwrap();
        let (db, mut viewer) = long_thread(dir.path());
        db.execute(
            "UPDATE thread_items SET item_json=?1 WHERE item_id='1'",
            [user("示例 🦀").to_string()],
        )
        .unwrap();
        check_projection(&mut viewer, true);
        let reusable = |v: &History| v.tail(&db, v.cursor, true).is_some();
        assert!(reusable(&viewer));
        viewer.last_full = Some(Instant::now() - RECHECK);
        check_projection(&mut viewer, false);
        assert!(!viewer.due() && !viewer.incremental);
        db.execute(
            "UPDATE thread_items SET item_json=?1 WHERE item_id='3'",
            [user("row X").to_string()],
        )
        .unwrap();
        assert!(!reusable(&viewer));
        check_projection(&mut viewer, true);
        assert!(reusable(&viewer));
        db.execute(
            "UPDATE thread_items SET created_at_ms=3000 WHERE item_id='4'",
            [],
        )
        .unwrap();
        assert!(!reusable(&viewer));
        check_projection(&mut viewer, true);
        db.execute(
            "UPDATE thread_items SET rollout_ordinal=-2 WHERE item_id='5'",
            [],
        )
        .unwrap();
        assert!(!reusable(&viewer));
        check_projection(&mut viewer, true);
        db.execute("UPDATE thread_items SET turn_id='t2' WHERE item_id='8'", [])
            .unwrap();
        assert!(!reusable(&viewer));
        check_projection(&mut viewer, true);
    }

    #[test]
    fn unchanged_sqlite_rows_do_not_freeze_missing_or_changed_image_files() {
        let dir = tempfile::tempdir().unwrap();
        let (db, mut viewer) = long_thread(dir.path());
        viewer.d.meta.cwd = dir.path().into();
        db.execute("UPDATE thread_items SET item_json=?1 WHERE item_id='1'",[json!({"type":"userMessage","content":[{"type":"localImage","path":"example.png"}]}).to_string()]).unwrap();
        check_projection(&mut viewer, true);
        assert!(viewer.tail(&db, viewer.cursor, true).is_some());
        let path = dir.path().join("example.png");
        for color in [3, 80] {
            image::RgbImage::from_pixel(6, 5, image::Rgb([color, 20, 70]))
                .save(&path)
                .unwrap();
            assert!(viewer.tail(&db, viewer.cursor, true).is_none());
            check_projection(&mut viewer, true);
            assert!(viewer.tail(&db, viewer.cursor, true).is_some());
        }
    }

    #[test]
    #[ignore = "manual timing of periodic reconciliation on a synthetic thread"]
    fn measure_periodic_reconciliation() {
        let dir = tempfile::tempdir().unwrap();
        let (db, mut viewer) = long_thread(dir.path());
        db.execute_batch("BEGIN; CREATE INDEX items_by_ordinal ON thread_items(thread_id,rollout_ordinal DESC,item_id)").unwrap();
        let text = "example ".repeat(120);
        for i in 100..8000 {
            insert(
                &db,
                i,
                &i.to_string(),
                &json!({"type":"agentMessage","text":text}),
            );
        }
        db.execute_batch("COMMIT").unwrap();
        advance(&db);
        viewer.poll().unwrap();
        assert_eq!(viewer.previous.len(), 8000);
        for full in [true, false] {
            let start = Instant::now();
            for _ in 0..8 {
                if full {
                    viewer.prefix = None;
                }
                viewer.last_full = Some(Instant::now() - RECHECK);
                let delta = viewer.poll().unwrap();
                assert!(!delta.reset && delta.messages.is_empty());
            }
            eprintln!(
                "8000 records full={full} elapsed_ms={}",
                start.elapsed().as_millis()
            );
        }
    }

    #[test]
    fn advancing_cursor_reuses_only_an_intact_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let (db, mut viewer) = long_thread(dir.path());
        let initial = viewer.last_full;
        insert(&db, 100, "new", &user("appended"));
        advance(&db);
        assert_eq!(check_projection(&mut viewer, false).messages.len(), 1);
        assert!(viewer.incremental);
        assert_eq!(viewer.last_full, initial);
        db.execute(
            "UPDATE thread_items SET item_json=?1 WHERE item_id='90'",
            [user("edited").to_string()],
        )
        .unwrap();
        advance(&db);
        check_projection(&mut viewer, true);
        assert!(viewer.incremental);
        db.execute("DELETE FROM thread_items WHERE item_id='10'", [])
            .unwrap();
        advance(&db);
        check_projection(&mut viewer, true);
        assert!(!viewer.incremental);
        db.execute_batch("DELETE FROM thread_items WHERE rollout_ordinal>=50;UPDATE thread_history_projection_state SET next_rollout_byte_offset=1").unwrap();
        check_projection(&mut viewer, true);
        assert!(viewer.prefix.is_none());
    }

    #[test]
    fn older_edits_reconcile_without_another_wake() {
        let dir = tempfile::tempdir().unwrap();
        let (db, mut viewer) = long_thread(dir.path());
        db.execute(
            "UPDATE thread_items SET item_json=?1 WHERE item_id='1'",
            [user("earlier edit").to_string()],
        )
        .unwrap();
        advance(&db);
        assert!(viewer.poll().unwrap().messages.is_empty());
        let consumed = viewer.stamp().unwrap();
        assert!(viewer.changed_stamp(consumed).unwrap().is_none());
        viewer.last_full = Some(Instant::now() - RECHECK);
        assert_eq!(viewer.changed_stamp(consumed).unwrap(), Some(consumed));
        check_projection(&mut viewer, true);
        assert!(viewer.changed_stamp(consumed).unwrap().is_none());
        db.execute("DELETE FROM thread_items WHERE item_id='98'", [])
            .unwrap();
        viewer.last_full = Some(Instant::now() - RECHECK);
        assert!(viewer.changed_stamp((UNIX_EPOCH, 0)).unwrap().is_some());
        check_projection(&mut viewer, true);
        assert!(!viewer.incremental);
    }

    #[test]
    fn usage_keeps_only_an_identical_prefix_and_moves_crossing_summaries() {
        let dir = tempfile::tempdir().unwrap();
        let (_, viewer) = long_thread(dir.path());
        let mut base = viewer.previous;
        let mut usage = RolloutUsage::default();
        let mut summary = base[0].clone();
        summary.kind = MessageKind::TurnSummary;
        usage.summaries.push(("t1".to_string(), summary.clone()));
        for message in &mut base[36..] {
            message.id = message.id.replace("sqlite:t1:", "sqlite:t2:");
        }
        let mut old = base.clone();
        assert_eq!(usage.place(&[], 0, &mut old), 0);
        assert_eq!(old[36], summary);
        let mut tail = base[36..].to_vec();
        assert_eq!(usage.place(&old, 36, &mut tail), 37);
        assert_eq!(tail, base[36..]);
        usage.summaries[0].1.text.push('!');
        assert_eq!(usage.place(&old, 36, &mut tail), 0);
        assert_eq!(tail[36], usage.summaries[0].1);
        let mut crossing = base[36..].to_vec();
        crossing[0].id = "sqlite:t1:continued".into();
        assert_eq!(usage.place(&tail, 36, &mut crossing), 0);
        assert_eq!(crossing[37], usage.summaries[0].1);
        usage.summaries.clear();
        let mut removed = base[36..].to_vec();
        assert_eq!(usage.place(&old, 36, &mut removed), 0);
        assert_eq!(removed, base);
    }

    #[test]
    fn tail_rebuilds_for_id_collisions_window_shifts_and_usage() {
        let dir = tempfile::tempdir().unwrap();
        let (db, mut viewer) = long_thread(dir.path());
        let rollout = dir.path().join("rollout.jsonl");
        let lines = [
            json!({"type":"session_meta","payload":{"id":ID}}),
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}}),
            json!({"type":"turn_context","payload":{"model":"example"}}),
            json!({"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"output_tokens":2}}}}),
            json!({"type":"event_msg","payload":{"type":"task_complete"}}),
        ];
        std::fs::write(
            &rollout,
            lines.iter().map(|v| format!("{v}\n")).collect::<String>(),
        )
        .unwrap();
        advance(&db);
        let usage = check_projection(&mut viewer, false);
        assert_eq!(
            usage.messages.last().unwrap().kind,
            MessageKind::TurnSummary
        );
        insert(&db, 100, "new", &user("after summary"));
        advance(&db);
        check_projection(&mut viewer, true);
        assert!(viewer.incremental);
        std::fs::write(&rollout, "").unwrap();
        advance(&db);
        check_projection(&mut viewer, true);
        insert(&db, 101, "0", &user("collision"));
        advance(&db);
        check_projection(&mut viewer, true);
        assert!(!viewer.incremental);
        assert!(viewer.prefix.is_none());
    }

    #[test]
    fn tail_budget_overflow_falls_back_without_losing_items() {
        let dir = tempfile::tempdir().unwrap();
        let (db, mut viewer) = long_thread(dir.path());
        for i in 100..400 {
            insert(&db, i, &i.to_string(), &user("batch"));
        }
        advance(&db);
        assert_eq!(check_projection(&mut viewer, false).messages.len(), 300);
        assert!(!viewer.incremental);
        db.execute_batch("UPDATE thread_items SET rollout_ordinal=0")
            .unwrap();
        check_projection(&mut viewer, true);
        assert!(viewer.prefix.is_none());
    }

    #[test]
    fn recent_outline_is_bounded_and_does_not_wait_for_rollout_accounting() {
        let dir = tempfile::tempdir().unwrap();
        let (db, thread) = store(dir.path(), "missing.jsonl", &[]);
        for i in 0..400 {
            insert(&db, i, &i.to_string(), &user(&format!("prompt {i}")));
        }
        let first = preview(&thread, 10, None).unwrap();
        assert_eq!(first.session, ID);
        assert!(first.outline && first.has_more);
        assert_eq!(first.messages.len(), 10);
        assert_eq!(first.messages[0].text, "prompt 390");
        assert_eq!(first.messages.last().unwrap().text, "prompt 399");
        let full = History::new(thread).poll().unwrap();
        assert_eq!(full.messages.len(), 400);
    }

    #[cfg(unix)]
    #[test]
    fn usage_checkpoint_resumes_complete_lines_and_rejects_rewritten_prefixes() {
        let dir = tempfile::tempdir().unwrap();
        let (_, thread) = store(dir.path(), "rollout.jsonl", &[("u", user("example"))]);
        let path = dir.path().join("rollout.jsonl");
        let cache = dir.path().join("cache");
        let header = json!({"type":"session_meta","payload":{"id":ID}});
        let padding = json!({"type":"note","padding":"x".repeat(1<<20)});
        let start = json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}});
        let usage = |n| json!({"type":"token_usage_record","payload":{"turn_id":"t1","response_id":"one","usage":{"input_tokens":n,"output_tokens":1,"cached_input_tokens":0}}});
        let end = json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"t1"}});
        let input = |n| {
            format!(
                "{header}
{padding}
{start}
{}
{end}",
                usage(n)
            )
        };
        let original = input(123);
        std::fs::write(&path, &original).unwrap();
        let mut a = RolloutUsage::default();
        a.refresh(&thread, Some(&cache));
        assert!(a.summaries.is_empty());
        assert!(a.saved > 1 << 20);
        let offset = a.saved;
        std::fs::write(
            &path,
            format!(
                "{original}
"
            ),
        )
        .unwrap();
        let mut b = RolloutUsage::default();
        b.refresh(&thread, Some(&cache));
        assert_eq!(b.saved, offset);
        assert_eq!(b.summaries[0].1.usage.as_ref().unwrap().input_tokens, 123);
        assert!(b.checkpoint(&cache, ID, &path).is_some());
        let mut c = RolloutUsage::default();
        c.refresh(&thread, Some(&cache));
        assert_eq!(c.summaries, b.summaries);
        std::fs::write(
            &path,
            format!(
                "{}
",
                input(456)
            ),
        )
        .unwrap();
        let mut next = RolloutUsage::default();
        next.refresh(&thread, Some(&cache));
        assert_eq!(
            next.summaries[0].1.usage.as_ref().unwrap().input_tokens,
            456
        );
    }

    #[test]
    fn encrypted_reasoning_is_skipped_but_unsupported_items_stay_partial() {
        let dir = tempfile::tempdir().unwrap();
        let (db, thread) = store(
            dir.path(),
            "missing.jsonl",
            &[
                ("u", user("Check the fixtures")),
                (
                    "r1",
                    json!({"type":"reasoning","id":"r1","summary":[],"content":[]}),
                ),
                (
                    "r2",
                    json!({"type":"reasoning","id":"r2","summary":["Comparing both cases."],"content":[]}),
                ),
                (
                    "w",
                    user("<environment_context>example</environment_context>"),
                ),
                (
                    "a",
                    json!({"type":"agentMessage","text":"Done","phase":"final_answer"}),
                ),
            ],
        );
        let mut viewer = History::new(thread);
        let shown = viewer.poll().unwrap().messages;
        assert_eq!(
            shown.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            ["Check the fixtures", "Comparing both cases.", "Done"]
        );
        assert_eq!(viewer.transcript_notice(), "");
        // Items the reader used to show as "<tool> null", leave out, or
        // count as unsupported; a generated image's base64 bytes are over
        // the item limit.
        let agents = json!({
            "aaaaaaaa-0000-4000-8000-000000000001": {"status": "running", "message": null},
            "bbbbbbbb-0000-4000-8000-000000000002": {"status": "completed", "message": "Done"}
        });
        let items = [
            json!({"type":"collabAgentToolCall","id":"c","tool":"wait","status":"completed",
                "senderThreadId":ID,"receiverThreadIds":[],"prompt":null,"model":null,
                "reasoningEffort":null,"agentsStates":{}}),
            json!({"type":"collabAgentToolCall","id":"s","tool":"spawnAgent","status":"completed",
                "senderThreadId":ID,"receiverThreadIds":["aaaaaaaa-0000-4000-8000-000000000001",
                "bbbbbbbb-0000-4000-8000-000000000002"],"prompt":"Review the parser",
                "model":null,"reasoningEffort":null,"agentsStates":agents}),
            json!({"type":"imageGeneration","id":"g","status":"completed","failure":null,
                "revisedPrompt":"A watercolor lighthouse","transparentBackground":false,
                "savedPath":"/workspace/example/generated_images/44444444-4444-4444-8444-444444444444/exec-1.png",
                "result":"QUJD".repeat(400_000)}),
            json!({"type":"imageGeneration","id":"h","status":"failed","failure":"Policy refusal",
                "revisedPrompt":null,"savedPath":null}),
            json!({"type":"plan","id":"p","text":"1. Read the fixtures\n2. Write the reader"}),
            json!({"type":"enteredReviewMode","id":"e","review":"current changes"}),
            json!({"type":"exitedReviewMode","id":"x","review":"No issues found."}),
            json!({"type":"webSearch","id":"w1","query":"","action":{"type":"openPage","url":"https://example.com/docs"}}),
            json!({"type":"webSearch","id":"w2","query":"","action":{"type":"search","query":null,"queries":["first query","second query"]}}),
            json!({"type":"webSearch","id":"w3","query":"","action":{"type":"other"}}),
        ];
        assert!(items[2].to_string().len() > 1 << 20);
        for (i, item) in items.iter().enumerate() {
            insert(&db, 5 + i, item["id"].as_str().unwrap(), item);
        }
        // The poll returns what was appended.
        let shown = viewer.poll().unwrap().messages;
        let texts: Vec<_> = shown.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "wait",
                "spawnAgent: Review the parser\n2 agents\naaaaaaaa: running\nbbbbbbbb: completed, Done",
                "Generated image\nImage preview unavailable\nA watercolor lighthouse",
                "Image generation failed: Policy refusal",
                "1. Read the fixtures\n2. Write the reader",
                "Review started\ncurrent changes",
                "Review finished\nNo issues found.",
                "https://example.com/docs",
                "first query\nsecond query",
                "other",
            ]
        );
        assert!(texts.iter().all(|t| !t.trim_end().ends_with("null")));
        assert_eq!(viewer.transcript_notice(), "");
        let plan = shown
            .iter()
            .find(|m| m.text.starts_with("1. Read"))
            .unwrap();
        assert_eq!((plan.role, plan.phase.as_str()), (Role::Assistant, "plan"));
        assert!(
            shown
                .iter()
                .filter(|m| m.tool_name == "wait" || m.tool_name == "spawnAgent")
                .all(|m| m.kind == MessageKind::ToolCall && m.tool_status == "completed")
        );
        insert(&db, 30, "f", &json!({"type":"futureItem","id":"f"}));
        viewer.poll().unwrap();
        assert!(viewer.transcript_notice().starts_with("Showing available"));
    }

    #[test]
    fn generated_image_previews_stay_under_their_folder() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("generated_images");
        let folder = root.join("44444444-4444-4444-8444-444444444444");
        std::fs::create_dir_all(&folder).unwrap();
        let saved = folder.join("exec-1.png");
        image::RgbImage::new(4, 4).save(&saved).unwrap();
        std::fs::write(
            home.path().join("outside.png"),
            std::fs::read(&saved).unwrap(),
        )
        .unwrap();
        assert!(crate::inline_image::codex_generated(&saved, &root).is_some());
        for path in [
            home.path().join("outside.png"),
            root.join("../outside.png"),
            PathBuf::from("generated_images/44444444-4444-4444-8444-444444444444/exec-1.png"),
        ] {
            assert!(
                crate::inline_image::codex_generated(&path, &root).is_none(),
                "{path:?}"
            );
        }
    }

    #[test]
    fn tool_calls_carry_their_status_and_result() {
        let failed = json!({"type":"mcpToolCall","server":"s","tool":"t","arguments":{},"status":"failed",
            "result":{"content":[{"type":"text","text":"x"}]},"error":null});
        let shown = project_all("t1:m", &failed, 1000, None).unwrap();
        assert_eq!(shown.len(), 2);
        assert_eq!(
            (shown[0].kind, shown[0].text.as_str()),
            (MessageKind::ToolCall, "t {}")
        );
        assert_eq!(
            (shown[1].kind, shown[1].role),
            (MessageKind::ToolResult, Role::Tool)
        );
        assert_eq!(shown[1].text, "t (error): x");
        assert_eq!(shown[1].id, "sqlite:t1:m#result");
        assert_eq!(shown[1].tool_call_id, shown[0].tool_call_id);
        assert!(shown.iter().all(|m| m.tool_status == "failed"));

        let mixed = json!({"type":"mcpToolCall","server":"s","tool":"look","arguments":{"q":1},"status":"completed",
            "result":{"content":[{"type":"text","text":"found"},{"type":"image","data":"AAAA","mimeType":"image/png"},
                {"type":"resource","resource":{"uri":"file:///workspace/example/a.txt"}}]},"error":null});
        let shown = project_all("t1:n", &mixed, 1000, None).unwrap();
        assert_eq!(
            shown[1].text,
            "look: found\n[image: image/png]\n[resource: file:///workspace/example/a.txt]"
        );
        assert_eq!(shown[1].tool_status, "completed");

        let error = json!({"type":"mcpToolCall","server":"s","tool":"t","arguments":{},"status":"failed","result":null,"error":{"message":"server offline"}});
        assert_eq!(
            project_all("e", &error, 0, None).unwrap()[1].text,
            "t (error): server offline"
        );
        // Nothing recorded yet: the call alone.
        let running = json!({"type":"mcpToolCall","server":"s","tool":"t","arguments":{},"status":"inProgress","result":null,"error":null});
        let shown = project_all("p", &running, 0, None).unwrap();
        assert_eq!((shown.len(), shown[0].tool_status.as_str()), (1, "running"));

        let command = |status: &str, exit: Value| {
            let item = json!({"type":"commandExecution","command":"make check","aggregatedOutput":"out","status":status,"exitCode":exit});
            project_all("c", &item, 0, None)
                .unwrap()
                .remove(0)
                .tool_status
        };
        assert_eq!(command("completed", json!(0)), "completed");
        assert_eq!(command("failed", json!(2)), "failed");
        assert_eq!(command("completed", json!(1)), "failed");
        assert_eq!(command("declined", Value::Null), "failed");
        assert_eq!(command("inProgress", Value::Null), "running");

        // History keeps a call before its result.
        let dir = tempfile::tempdir().unwrap();
        let (_db, thread) = store(
            dir.path(),
            "missing.jsonl",
            &[("u", user("Look it up")), ("m", failed)],
        );
        let shown = History::new(thread).poll().unwrap().messages;
        assert_eq!(
            shown.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["sqlite:t1:u", "sqlite:t1:m", "sqlite:t1:m#result"]
        );
    }

    #[test]
    fn question_answers_read_as_the_persons_message() {
        let reply = |answers: Value| {
            user(&format!(
                "<send_user_message_question_reply>{answers}</send_user_message_question_reply>"
            ))
        };
        let one = reply(
            json!([{"questionItemId":"[\"request_user_input_async\",\"call\",0]","question":"Which view?","answer":"Summary"}]),
        );
        let message = project("t1:q", &one, 1000, None).unwrap();
        assert_eq!(
            (message.role, message.text.as_str()),
            (Role::User, "Summary")
        );
        let two = reply(json!([
            {"questionItemId":"[\"request_user_input_async\",\"call\",0]","question":"Which view?","answer":"Summary"},
            {"questionItemId":"[\"request_user_input_async\",\"call\",1]","question":"Which period?","answer":"Last week"}
        ]));
        assert_eq!(
            project("t1:q", &two, 1000, None).unwrap().text,
            "Which view?: Summary\nWhich period?: Last week"
        );
        // Not an answer: hidden like any other wrapper, without a partial notice.
        let odd =
            user("<send_user_message_question_reply>not json</send_user_message_question_reply>");
        assert_eq!(project_all("t1:q", &odd, 1000, None), Some(Vec::new()));
    }

    #[test]
    fn file_changes_render_as_titled_unified_diffs() {
        let item = json!({"type":"fileChange","id":"fc","status":"completed","changes":[
            {"path":"/workspace/example/src/lib.rs","kind":{"type":"update","move_path":null},"diff":"@@ -1 +1 @@\n-old\n+new\n"},
            {"path":"/workspace/example/docs/new.md","kind":{"type":"add"},"diff":"# Title\nBody\n"},
            {"path":"/workspace/example/old.txt","kind":{"type":"delete"},"diff":"gone\n"},
            {"path":"/workspace/example/a.rs","kind":{"type":"update","move_path":"/workspace/example/b.rs"},"diff":"@@ -2 +2 @@\n-x\n+y\n"}
        ]});
        let shown =
            project_all("t1:fc", &item, 1000, Some(Path::new("/workspace/example"))).unwrap();
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].tool_name, "diff");
        assert_eq!(
            shown[0].text,
            "Edited src/lib.rs, Added docs/new.md, Deleted old.txt, Moved a.rs → b.rs"
        );
        assert_eq!(
            (shown[1].kind, shown[1].tool_name.as_str()),
            (MessageKind::ToolResult, "diff")
        );
        assert_eq!(
            shown[1].text,
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-old\n+new\n\
             diff --git a/docs/new.md b/docs/new.md\n--- /dev/null\n+++ b/docs/new.md\n@@ -0,0 +1,2 @@\n+# Title\n+Body\n\
             diff --git a/old.txt b/old.txt\n--- a/old.txt\n+++ /dev/null\n@@ -1,1 +0,0 @@\n-gone\n\
             diff --git a/a.rs b/b.rs\n--- a/a.rs\n+++ b/b.rs\n@@ -2 +2 @@\n-x\n+y\n"
        );
        assert!(shown.iter().all(|m| m.tool_status == "completed"));
        assert!(
            !shown.iter().any(|m| m.text.contains("\"kind\"")),
            "never raw JSON"
        );
        let declined = json!({"type":"fileChange","id":"fc","status":"declined","changes":[
            {"path":"/elsewhere/x.rs","kind":{"type":"update"},"diff":"@@ -1 +1 @@\n-a\n+b\n"}]});
        let shown = project_all(
            "t1:fc",
            &declined,
            1000,
            Some(Path::new("/workspace/example")),
        )
        .unwrap();
        assert_eq!(shown[0].text, "Edited /elsewhere/x.rs (declined)");
        assert_eq!(shown[1].tool_status, "failed");
    }

    /// ADR 0010: a paginated thread's catalog path is the shared history
    /// database, so its newest turn comes from `thread_turns`, and a store
    /// without that table falls back to the thread's own rollout.
    #[test]
    fn a_paginated_thread_reports_its_newest_turn_from_the_history() {
        use crate::prediction::{Turn, session_turn};
        let dir = tempfile::tempdir().unwrap();
        let event = |payload: Value| json!({"type":"event_msg","payload":payload}).to_string();
        std::fs::write(
            dir.path().join("rollout-example.jsonl"),
            [
                json!({"type":"session_meta","payload":{"id":ID}}).to_string(),
                event(json!({"type":"task_started","turn_id":"r1"})),
                event(json!({"type":"task_complete","turn_id":"r1"})),
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        let (db, thread) = store(
            dir.path(),
            "rollout-example.jsonl",
            &[("u", user("Run the tests"))],
        );
        assert!(is(&thread));
        // No turn table yet: the rollout decides.
        assert_eq!(latest_turn(&thread), None);
        assert_eq!(session_turn(&thread), Turn::Completed("r1".into()));
        db.execute_batch(
            "CREATE TABLE thread_turns(thread_id TEXT,turn_id TEXT,rollout_ordinal INTEGER,status TEXT);",
        )
        .unwrap();
        let turn = |id: &str, ordinal: i64, status: &str| {
            db.execute(
                "INSERT INTO thread_turns VALUES(?1,?2,?3,?4)",
                (ID, id, ordinal, status),
            )
            .unwrap();
        };
        turn("t1", 1, "completed");
        turn("t0", 0, "completed");
        // Another thread's newer turn does not count.
        db.execute(
            "INSERT INTO thread_turns VALUES('44444444-4444-4444-8444-444444444444','x',9,'inProgress')",
            [],
        )
        .unwrap();
        assert_eq!(
            latest_turn(&thread),
            Some(("t1".to_owned(), "completed".to_owned()))
        );
        assert_eq!(session_turn(&thread), Turn::Completed("t1".into()));
        turn("t2", 2, "inProgress");
        assert_eq!(session_turn(&thread), Turn::Other);
        db.execute(
            "UPDATE thread_turns SET status='interrupted' WHERE turn_id='t2'",
            [],
        )
        .unwrap();
        assert_eq!(session_turn(&thread), Turn::Other);
    }

    #[test]
    fn a_compressed_rollout_still_binds_usage_and_sends() {
        use ruzstd::encoding::{CompressionLevel, compress_to_vec};
        let dir = tempfile::tempdir().unwrap();
        let header = json!({"type":"session_meta","payload":{"id":ID}});
        let event = |payload: Value| json!({"type":"event_msg","payload":payload}).to_string();
        let rollout = [
            header.to_string(),
            event(json!({"type":"task_started","turn_id":"t1"})),
            json!({"type":"turn_context","payload":{"model":"gpt-6-astra"}}).to_string(),
            event(json!({"type":"token_count","info":{"last_token_usage":{"input_tokens":120,"cached_input_tokens":20,"output_tokens":7}}})),
            event(json!({"type":"task_complete"})),
        ]
        .join("\n")
            + "\n";
        // The registry still names the `.jsonl` Codex compressed.
        std::fs::write(
            dir.path().join("rollout-example.jsonl.zst"),
            compress_to_vec(rollout.as_bytes(), CompressionLevel::Fastest),
        )
        .unwrap();
        let (_db, thread) = store(
            dir.path(),
            "rollout-example.jsonl",
            &[
                ("u", user("Run the tests")),
                (
                    "a",
                    json!({"type":"agentMessage","text":"Done","phase":"final_answer"}),
                ),
            ],
        );
        let bound = receipt_rollout(&thread).unwrap();
        assert!(bound.ends_with("rollout-example.jsonl.zst"));
        let mut viewer = History::new(thread.clone());
        let shown = viewer.poll().unwrap().messages;
        assert_eq!(shown.len(), 3);
        assert_eq!(shown[2].usage.as_ref().unwrap().input_tokens, 120);
        // Read once: polling again changes nothing.
        assert!(viewer.poll().unwrap().messages.is_empty());
        // A send binds to it without taking its old records as receipts.
        let mut receipt = crate::receipt::Receipt::for_session(&thread, "Run the tests").unwrap();
        assert!(!receipt.confirmed());
        // Registered by its compressed name too; another thread's is refused.
        let state = Connection::open(dir.path().join("state_5.sqlite")).unwrap();
        state
            .execute(
                "UPDATE threads SET rollout_path=?1",
                [dir.path()
                    .join("rollout-example.jsonl.zst")
                    .to_str()
                    .unwrap()],
            )
            .unwrap();
        assert_eq!(receipt_rollout(&thread), Some(bound));
        let mut other = thread.clone();
        other.id = "44444444-4444-4444-8444-444444444444".into();
        state
            .execute("UPDATE threads SET id=?1", [&other.id])
            .unwrap();
        assert_eq!(receipt_rollout(&other), None);
    }
}
