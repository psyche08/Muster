//! Codex: rollout files under `$CODEX_HOME/sessions` (and
//! `archived_sessions`), `session_index.jsonl` for titles. How a rollout's
//! records become messages is the grammar in `profiles/codex.toml`, read by
//! the engine in `crate::jsonl`; this module keeps discovery, the head
//! metadata and the [`Hooks`] the grammar cannot express.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::codex_history::RecencyCache;
use crate::discovery::{Changes, replace_paths, scoped_paths, store_changed};
use crate::jsonl::{Hooks, JsonlViewer};
use crate::model::{Message, Provider, Role, SessionMeta, SessionState, title_from};
use crate::profile::Records;
use crate::provider::{ScanState, WatchRoot};
use crate::text::{is_wrapper, strip_hidden_blocks};
use crate::viewer::{Discovered, HeadCache, head_records, is_uuid};

/// Codex, as the provider of its sessions.
pub const PROVIDER: Provider = Provider::of(&crate::profile::CODEX_APP);

/// Codex's code: its hooks, its home and its composer's hard breaks.
pub struct Driver;

pub static DRIVER: Driver = Driver;

impl crate::provider::AppDriver for Driver {
    fn watch_roots(&self, config: &crate::AgentConfig) -> Vec<WatchRoot> {
        let Some(home) = &config.codex_home else {
            return Vec::new();
        };
        vec![
            WatchRoot::flat(home.clone()),
            WatchRoot::tree(home.join("sessions")),
            WatchRoot::tree(home.join("archived_sessions")),
        ]
    }

    fn sessions_changed(&self, config: &crate::AgentConfig, changes: &Changes) -> bool {
        config.codex_home.as_ref().is_some_and(|home| {
            changes.touches(&home.join("sessions"))
                || changes.touches(&home.join("archived_sessions"))
                || store_changed(changes, home, "thread_history_1.sqlite")
        })
    }

    fn metadata_changed(&self, config: &crate::AgentConfig, changes: &Changes) -> bool {
        config.codex_home.as_ref().is_some_and(|home| {
            store_changed(changes, home, "state_5.sqlite")
                || changes.touches(&home.join("session_index.jsonl"))
                || changes.touches(&home.join(".codex-global-state.json"))
        })
    }

    fn scan(
        &self,
        config: &crate::AgentConfig,
        changes: &Changes,
        rows: &mut Vec<Discovered>,
        state: &mut ScanState,
    ) {
        let Some(home) = &config.codex_home else {
            return;
        };
        let roots = [home.join("sessions"), home.join("archived_sessions")];
        let paths = scoped_paths(changes, &roots);
        replace_paths(
            rows,
            PROVIDER,
            &paths,
            scan_paths(home, state.of::<Heads>(), &paths),
        );
        if changes.touches(&home.join("session_index.jsonl")) {
            let titles = load_index(&home.join("session_index.jsonl"));
            for row in rows.iter_mut().filter(|r| r.provider == PROVIDER) {
                if let Some(title) = titles.get(&row.id).filter(|s| !s.is_empty()) {
                    row.meta.title = title.clone();
                }
            }
        }
        if store_changed(changes, home, "state_5.sqlite")
            || store_changed(changes, home, "thread_history_1.sqlite")
            || changes.touches(&home.join("session_index.jsonl"))
        {
            // A shared SQLite WAL does not identify the changed thread.
            // Refresh only its rows, never walk the transcript roots.
            let history = state.of::<RecencyCache>();
            if changes.full {
                *history = Default::default();
            }
            if let Ok(found) = history.scan(home) {
                rows.retain(|r| !crate::codex_history::is(r));
                rows.extend(found);
            }
        }
    }

    fn retain(&self, state: &mut ScanState, paths: &HashSet<PathBuf>) {
        retain_heads(state.of::<Heads>(), paths);
    }

    /// The migrated store's precedence: a paginated thread hides its
    /// rollout files, and a rollout file hides any other store row.
    fn listed(&self, rows: &mut Vec<Discovered>) {
        let paginated: BTreeSet<_> = rows
            .iter()
            .filter(|r| crate::codex_history::is(r) && r.entrypoint.as_deref() == Some("paginated"))
            .map(|r| r.id.clone())
            .collect();
        let files: BTreeSet<_> = rows
            .iter()
            .filter(|r| r.provider == PROVIDER && !crate::codex_history::is(r))
            .map(|r| r.id.clone())
            .collect();
        rows.retain(|r| {
            if crate::codex_history::is(r) {
                paginated.contains(&r.id) || !files.contains(&r.id)
            } else {
                r.provider != PROVIDER || !paginated.contains(&r.id)
            }
        });
    }

    /// The thread history asked to be read again once its recency settles.
    fn due(&self, config: &crate::AgentConfig, state: &mut ScanState) -> Option<PathBuf> {
        let home = config.codex_home.as_ref()?;
        let history = state.of::<RecencyCache>();
        history
            .deadline
            .is_some_and(|at| at <= std::time::Instant::now())
            .then(|| {
                history.deadline = None;
                home.join("thread_history_1.sqlite")
            })
    }

    fn hooks(&self) -> Option<&'static dyn Hooks> {
        Some(&HOOKS)
    }

    fn home<'a>(&self, config: &'a crate::AgentConfig) -> Option<&'a PathBuf> {
        config.codex_home.as_ref()
    }

    fn display_prompt<'a>(&self, text: &'a str) -> std::borrow::Cow<'a, str> {
        display_prompt(text)
    }

    fn after_scan(&self, _config: &crate::AgentConfig, rows: &mut Vec<Discovered>) {
        // Codex lists interactive threads, CLI ones included; `codex exec`
        // runs are never in its sidebar.
        for d in rows.iter_mut().filter(|d| d.provider == PROVIDER) {
            d.muster_archivable = d.launch == "exec";
        }
    }

    fn refresh_title(
        &self,
        d: &mut Discovered,
        cached: Option<&Discovered>,
        _known: Option<&Discovered>,
        _unchanged: Option<&Discovered>,
    ) {
        // Codex names come from its session index, read every scan.
        // Keep a title a viewer refined (first prompt) when it has none.
        if let Some(known) = cached
            && d.meta.title.starts_with("session ")
            && !known.meta.title.starts_with("session ")
        {
            d.meta.title = known.meta.title.clone();
        }
    }

    fn index_titles(&self) -> bool {
        true
    }

    fn queued(
        &self,
        config: &crate::AgentConfig,
        reader: &mut crate::queue::Reader,
        session: &Discovered,
    ) -> Result<Vec<crate::queue::QueuedMessage>, crate::Error> {
        let home = config
            .codex_home
            .as_ref()
            .ok_or_else(|| crate::Error::Unavailable("Codex queue unavailable".into()))?;
        crate::queue::read_session(reader, home, &session.id)
    }

    fn predicts(&self) -> bool {
        true
    }

    fn side_chat(&self) -> Option<crate::provider::SideChat> {
        let ask: crate::provider::SideChat = crate::side_chat::codex_answer;
        Some(ask)
    }

    fn sections(&self, config: &crate::AgentConfig) -> Option<crate::sections::Read> {
        crate::sections::codex_sections(config)
    }

    fn native_title(&self, config: &crate::AgentConfig, id: &str) -> Option<String> {
        crate::sections::codex_title(config, id)
    }

    fn creation_rank(&self) -> Option<u8> {
        Some(1)
    }

    fn organizer(&self) -> Option<&'static dyn crate::organization::Organizer> {
        Some(&crate::organization::CodexThreads)
    }
}

/// The rollout record grammar (`profiles/codex.toml`).
pub fn records() -> &'static Records {
    crate::profile::CODEX_APP
        .records
        .expect("the Codex profile describes a jsonl source")
}

pub fn home() -> Option<PathBuf> {
    crate::jsonl::home(records())
}

/// What the grammar cannot say about a rollout: the model's memory
/// citations are stripped from its text, bootstrap wrappers are not
/// prompts, and turn usage is Codex's token accounting.
pub struct CodexHooks;

pub static HOOKS: CodexHooks = CodexHooks;

/// Markdown hard breaks written by the rich-text composer. Leave ambiguous
/// code, escaped backslashes, and shell continuations verbatim. Only decode
/// an encoded boundary space beside a break that we actually recognized.
pub(crate) fn display_prompt(raw: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    if !raw.contains("\\\n") {
        return Cow::Borrowed(raw);
    }
    let mut out = String::with_capacity(raw.len());
    let mut after_break = false;
    let mut fence: Option<(u8, usize)> = None;
    let mut inline_ticks = 0;
    for line in raw.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        // A fence can start after up to three spaces. A closing fence has the
        // same marker, at least the opening width and no trailing info string.
        let trimmed = body.trim_start_matches(' ');
        let indented = body.len() - trimmed.len() >= 4 || body.starts_with('\t');
        let marker = trimmed.as_bytes().first().copied();
        let width = trimmed
            .bytes()
            .take_while(|byte| Some(*byte) == marker)
            .count();
        if let Some(mark @ (b'`' | b'~')) = marker
            && !indented
            && width >= 3
            && inline_ticks == 0
        {
            match fence {
                None => fence = Some((mark, width)),
                Some((start, size))
                    if mark == start && width >= size && trimmed[width..].trim().is_empty() =>
                {
                    fence = None
                }
                _ => {}
            }
            out.push_str(line);
            after_break = false;
            continue;
        }
        if fence.is_some() || indented {
            out.push_str(line);
            after_break = false;
            continue;
        }
        // Only a matching backtick run closes an inline span across a newline.
        let mut bytes = body.bytes().peekable();
        while let Some(byte) = bytes.next() {
            if byte == b'\\' && inline_ticks == 0 {
                bytes.next();
            } else if byte == b'`' {
                let mut ticks = 1;
                while bytes.next_if_eq(&b'`').is_some() {
                    ticks += 1;
                }
                if inline_ticks == 0 {
                    inline_ticks = ticks;
                } else if inline_ticks == ticks {
                    inline_ticks = 0;
                }
            }
        }
        let hard_break = line.ends_with('\n')
            && inline_ticks == 0
            && body
                .strip_suffix('\\')
                .is_some_and(|prefix| !prefix.ends_with(['\\', ' ', '\t']));
        let mut text = body;
        if after_break {
            while let Some(rest) = text.strip_prefix("&#x20;") {
                out.push(' ');
                text = rest;
            }
        }
        if hard_break {
            let mut content = &text[..text.len() - 1];
            let mut spaces = 0;
            while let Some(rest) = content.strip_suffix("&#x20;") {
                content = rest;
                spaces += 1;
            }
            out.push_str(content);
            out.extend(std::iter::repeat_n(' ', spaces));
        } else {
            out.push_str(text);
        }
        if line.ends_with('\n') {
            out.push('\n');
        }
        after_break = hard_break;
    }
    Cow::Owned(out)
}

impl Hooks for CodexHooks {
    fn compaction(&self, record: &Value) -> Option<bool> {
        if record["type"] == "compacted" {
            return Some(true);
        }
        let payload = &record["payload"];
        (record["type"] == "response_item"
            && payload["type"] == "message"
            && matches!(payload["role"].as_str(), Some("user" | "assistant")))
        .then_some(false)
    }

    /// The composer wraps bare URLs as links and serializes a multiline
    /// prompt with hard breaks.
    fn rewritten_prompt(&self, submitted: &str, observed: &str) -> bool {
        let links = crate::receipt::unwrap_url_links(observed);
        links == submitted
            || display_prompt(&links) == submitted
            || (submitted.contains('\n')
                && crate::native_runtime::first_prompt_matches("codex", observed, submitted))
    }

    fn questions(&self, bytes: &[u8], session: &str) -> crate::questions::Snapshot {
        crate::questions::input_requests(bytes, session)
    }

    fn image(&self, block: &Value, _attachment_home: Option<&Path>) -> Option<Vec<u8>> {
        crate::inline_image::codex(block, None)
    }

    fn text(&self, role: Role, raw: &str) -> String {
        let text = if role == Role::Assistant {
            strip_hidden_blocks(raw)
        } else if role == Role::User {
            display_prompt(raw).into_owned()
        } else {
            raw.to_string()
        };
        if is_wrapper(&text) {
            String::new()
        } else {
            text
        }
    }
    fn reasoning_summary(&self, record: &Value) -> Option<String> {
        let payload = &record["payload"];
        if record["type"] != "response_item" || payload["type"] != "reasoning" {
            return None;
        }
        let text = payload["summary"]
            .as_array()?
            .iter()
            .filter(|part| part["type"] == "summary_text")
            .filter_map(|part| part["text"].as_str())
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        (!text.is_empty()).then_some(text)
    }
    fn usage(
        &self,
        tracker: &mut crate::usage::Tracker,
        offset: u64,
        record: &Value,
    ) -> Option<Message> {
        tracker.codex(offset, record)
    }
}

/// The rollout viewer: the engine over the Codex grammar and hooks.
pub fn viewer(discovered: &Discovered) -> JsonlViewer {
    JsonlViewer::open(discovered, records(), &HOOKS)
}

const MAX_FILES: usize = 10_000;
const MAX_DEPTH: usize = 12;

/// The heads a provider's scans have read, kept between rescans.
#[derive(Default)]
pub struct Heads(HeadCache<Head>);

/// Every rollout under the two roots, with head metadata.
pub fn scan(home: &Path, heads: &mut Heads) -> Vec<Discovered> {
    let mut found = discover(home, &mut heads.0, None);
    crate::codex_history::merge(home, &mut found);
    heads.0.finish();
    found
}

pub(crate) fn retain_heads(heads: &mut Heads, paths: &std::collections::HashSet<PathBuf>) {
    heads.0.retain(paths);
}

pub(crate) fn scan_paths(home: &Path, heads: &mut Heads, paths: &[PathBuf]) -> Vec<Discovered> {
    if paths.is_empty() {
        return Vec::new();
    }
    discover(home, &mut heads.0, Some(paths))
}

fn discover(
    home: &Path,
    heads: &mut HeadCache<Head>,
    paths: Option<&[PathBuf]>,
) -> Vec<Discovered> {
    let titles = load_index(&home.join("session_index.jsonl"));
    let mut out = Vec::new();
    for (root, archived) in [
        (home.join("sessions"), false),
        (home.join("archived_sessions"), true),
    ] {
        let mut files = Vec::new();
        match paths {
            None => walk(&root, 0, &mut files),
            Some(paths) => {
                for path in paths {
                    if path.starts_with(&root) {
                        let Ok(kind) = std::fs::symlink_metadata(path).map(|m| m.file_type())
                        else {
                            continue;
                        };
                        if kind.is_symlink() {
                            continue;
                        }
                        if kind.is_dir() {
                            walk(path, 0, &mut files);
                        } else if path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))
                        {
                            files.push(path.clone());
                        }
                    } else if root.starts_with(path) {
                        walk(&root, 0, &mut files);
                    }
                }
            }
        }
        files.sort();
        files.dedup();
        for path in files {
            if out.len() >= MAX_FILES {
                break;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            let modified = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            let head = heads.get(&path, modified, meta.len(), Head::read);
            // Native CLI sessions are listed by the native CLI runtime. Their
            // Codex rollout is storage, not a second desktop session.
            if head.owned_by_muster {
                continue;
            }
            let Some(id) = head.id.clone().or_else(|| filename_id(&path)) else {
                continue;
            };
            let title = titles
                .get(&id)
                .cloned()
                .filter(|t| !t.trim().is_empty())
                .or(head.first_prompt.clone())
                .unwrap_or_else(|| format!("session {}", &id[..8.min(id.len())]));
            out.push(Discovered {
                id,
                provider: crate::codex::PROVIDER,
                modified,
                size: meta.len(),
                archived,
                hidden: head.hidden,
                parent_id: head.parent_id.clone(),
                relation: if head.hidden { "subagent" } else { "" },
                custom_title: false,
                meta: SessionMeta {
                    title,
                    cwd: head.cwd.clone().unwrap_or_default(),
                    updated_unix: 0,
                    archived,
                    state: SessionState::Idle,
                },
                entrypoint: None,
                launch: head.launch,
                muster_archivable: false,
                path,
            });
        }
    }
    out
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH || out.len() >= MAX_FILES {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            walk(&path, depth + 1, out);
        } else if kind.is_file() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("rollout-") && name.ends_with(".jsonl") {
                out.push(path);
            }
        }
    }
}

pub(crate) fn filename_id(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    if stem.len() < 36 {
        return None;
    }
    let tail = &stem[stem.len() - 36..];
    is_uuid(tail).then(|| tail.to_ascii_lowercase())
}

pub(crate) fn load_index(path: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(id) = v["id"].as_str() else { continue };
        if !is_uuid(id) {
            continue;
        }
        if let Some(name) = v["thread_name"].as_str() {
            out.insert(id.to_ascii_lowercase(), name.trim().to_string());
        }
    }
    out
}

#[derive(Clone, Default)]
struct Head {
    id: Option<String>,
    cwd: Option<PathBuf>,
    hidden: bool,
    owned_by_muster: bool,
    parent_id: Option<String>,
    first_prompt: Option<String>,
    launch: &'static str,
}

impl Head {
    fn read(path: &Path) -> Self {
        let mut head = Head::default();
        let mut after_turn_context = false;
        for record in head_records(path, 64) {
            let kind = record["type"].as_str().unwrap_or("");
            let payload = &record["payload"];
            if head.cwd.is_none() {
                if let Some(cwd) = record["cwd"].as_str().or_else(|| payload["cwd"].as_str()) {
                    head.cwd = Some(PathBuf::from(cwd));
                }
            }
            match kind {
                "session_meta" => {
                    head.owned_by_muster = payload["originator"].as_str() == Some("muster");
                    head.launch = crate::launch::codex(
                        payload["originator"].as_str(),
                        payload["source"].as_str(),
                    );
                    if let Some(id) = payload["id"]
                        .as_str()
                        .or_else(|| payload["session_id"].as_str())
                        && is_uuid(id)
                    {
                        head.id = Some(id.to_ascii_lowercase());
                    }
                    head.hidden = is_subagent(payload);
                    head.parent_id =
                        subagent_parent(payload).filter(|id| Some(id) != head.id.as_ref());
                }
                "turn_context" => after_turn_context = true,
                "response_item"
                    if after_turn_context
                        && head.first_prompt.is_none()
                        && payload["type"] == "message"
                        && payload["role"] == "user" =>
                {
                    for text in text_blocks(&payload["content"]) {
                        if !is_wrapper(&text) {
                            head.first_prompt = Some(title_from(&text));
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        head
    }
}

/// Forks alone are ordinary sessions. Only provider-declared subagents may
/// use a fork origin as the parent when an explicit parent is unavailable.
fn subagent_parent(payload: &Value) -> Option<String> {
    if !is_subagent(payload) {
        return None;
    }
    for key in ["parentThreadId", "parent_thread_id", "parentThreadID"] {
        if let Some(id) = payload[key].as_str().filter(|id| is_uuid(id)) {
            return Some(id.to_ascii_lowercase());
        }
    }
    for source in [
        "source",
        "thread_source",
        "threadSource",
        "session_source",
        "sessionSource",
    ] {
        for agent in ["subagent", "subAgent"] {
            for spawn in ["thread_spawn", "threadSpawn", "spawn"] {
                for key in ["parent_thread_id", "parentThreadId"] {
                    if let Some(id) = payload[source][agent][spawn][key]
                        .as_str()
                        .filter(|id| is_uuid(id))
                    {
                        return Some(id.to_ascii_lowercase());
                    }
                }
            }
        }
    }
    payload["forked_from_id"]
        .as_str()
        .filter(|id| is_uuid(id))
        .map(str::to_ascii_lowercase)
}

fn is_subagent(payload: &Value) -> bool {
    for key in ["parentThreadId", "parent_thread_id", "parentThreadID"] {
        if payload[key].as_str().is_some_and(|s| !s.is_empty()) {
            return true;
        }
    }
    for key in [
        "threadSource",
        "thread_source",
        "source",
        "sessionSource",
        "session_source",
    ] {
        match &payload[key] {
            Value::String(s) => {
                let normal: String = s
                    .chars()
                    .filter(|c| !matches!(c, '_' | '-' | ' '))
                    .collect::<String>()
                    .to_ascii_lowercase();
                if normal == "subagent" {
                    return true;
                }
            }
            Value::Object(map) if map.contains_key("subAgent") || map.contains_key("subagent") => {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn text_blocks(content: &Value) -> Vec<String> {
    match content {
        Value::String(s) => vec![s.clone()],
        Value::Array(items) => items
            .iter()
            .filter(|b| {
                matches!(
                    b["type"].as_str(),
                    Some("input_text" | "output_text" | "text")
                )
            })
            .filter_map(|b| b["text"].as_str().map(str::to_string))
            .filter(|t| !t.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewer::Viewer as _;
    use std::io::Write;

    #[test]
    fn multiline_user_display_and_receipts_follow_each_provider() {
        let plain = "第一行\nsecond line";
        let rich = "第一行\\\nsecond line";
        assert_eq!(HOOKS.text(Role::User, rich), plain);
        assert_eq!(HOOKS.text(Role::Assistant, rich), rich);
        let item =
            serde_json::json!({"type":"userMessage","content":[{"type":"text","text":rich}]});
        assert_eq!(
            crate::codex_history::item("fixture", &item.to_string(), 1000)
                .unwrap()
                .text,
            plain
        );
        let blocks = serde_json::json!({"type":"userMessage","content":[
            {"type":"text","text":"path\\"},{"type":"text","text":"next"}
        ]});
        assert_eq!(
            crate::codex_history::item("fixture", &blocks.to_string(), 1000)
                .unwrap()
                .text,
            "path\\\nnext"
        );
        assert!(crate::receipt::text_matches(
            crate::codex::PROVIDER,
            plain,
            rich
        ));
        assert!(!crate::receipt::text_matches(
            crate::claude::PROVIDER,
            plain,
            rich
        ));
        assert!(crate::receipt::text_matches(
            crate::claude::PROVIDER,
            plain,
            plain
        ));
        assert_eq!(crate::claude::HOOKS.text(Role::User, plain), plain);
        let indented = display_prompt("a&#x20;\\\n&#x20;b");
        assert_eq!(indented, "a \n b");
        assert_eq!(display_prompt(&indented), indented);
        for literal in [
            "echo x \\\nnext",
            "path\\\\\nend",
            "```sh\necho x\\\nnext\n```",
            "x\\nsecond",
        ] {
            assert_eq!(display_prompt(literal), literal);
        }
        let mixed = "See `example`\\\nagain\n~~~sh\necho x\\\nnext\n~~~\nend\\\nhere";
        assert_eq!(
            display_prompt(mixed),
            "See `example`\nagain\n~~~sh\necho x\\\nnext\n~~~\nend\nhere"
        );
        assert_eq!(
            display_prompt("See `inline\\\ncode` here\\\nnext"),
            "See `inline\\\ncode` here\nnext"
        );
        let queued = crate::queue::QueuedMessage::test("synthetic", rich);
        assert_eq!(queued.interaction("thread").prompt, plain);
        assert!(crate::queue::display_matches(
            Some(crate::codex::PROVIDER),
            plain,
            rich
        ));
        assert!(!crate::receipt::text_matches(
            crate::codex::PROVIDER,
            plain,
            "第一行\\\nsecond…"
        ));
    }

    #[test]
    fn native_muster_rollouts_are_not_discovered_as_desktop_sessions() {
        let dir = tempfile::tempdir().unwrap();
        for root in ["sessions", "archived_sessions"] {
            let folder = dir.path().join(root);
            std::fs::create_dir_all(&folder).unwrap();
            for (index, originator) in [Some("muster"), Some("codex_cli_rs"), None]
                .into_iter()
                .enumerate()
            {
                let id = format!("0f8d6b3a-2f0e-4c53-9d1a-3a4b5c6d7e8{index}");
                let record = serde_json::json!({
                    "type": "session_meta",
                    "payload": {"id": id, "originator": originator, "source": "vscode"}
                });
                std::fs::write(
                    folder.join(format!("rollout-{id}.jsonl")),
                    record.to_string(),
                )
                .unwrap();
            }
        }
        let found = scan(dir.path(), &mut Heads::default());
        assert_eq!(found.len(), 4);
        assert_eq!(found.iter().filter(|session| session.archived).count(), 2);
        assert!(found.iter().all(|session| !session.id.ends_with('0')));
    }

    #[test]
    fn scans_parses_and_hides_bootstrap() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let day = home.join("sessions/2026/09/24");
        std::fs::create_dir_all(&day).unwrap();
        let id = "0f8d6b3a-2f0e-4c53-9d1a-3a4b5c6d7e8f";
        let path = day.join(format!("rollout-2026-09-24T10-00-00-{id}.jsonl"));
        let mut f = std::fs::File::create(&path).unwrap();
        writeln!(f, r#"{{"timestamp":"2026-09-24T10:00:00Z","type":"session_meta","payload":{{"id":"{id}","cwd":"/repo"}}}}"#).unwrap();
        writeln!(f, r##"{{"type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"# AGENTS.md instructions"}}]}}}}"##).unwrap();
        writeln!(
            f,
            r#"{{"type":"turn_context","payload":{{"model":"gpt-test"}}}}"#
        )
        .unwrap();
        writeln!(f, r#"{{"timestamp":"2026-09-24T10:00:01Z","type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"<environment_context>x</environment_context>"}},{{"type":"input_text","text":"hello"}}]}}}}"#).unwrap();
        writeln!(
            f,
            r#"{{"type":"event_msg","payload":{{"type":"task_started"}}}}"#
        )
        .unwrap();
        writeln!(f, r#"{{"type":"response_item","payload":{{"type":"function_call","name":"shell","call_id":"c1","arguments":"{{\"cmd\":\"pwd\"}}"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"response_item","payload":{{"type":"function_call_output","call_id":"c1","output":"/repo"}}}}"#).unwrap();
        std::fs::write(
            home.join("session_index.jsonl"),
            format!(r#"{{"id":"{id}","thread_name":"Remote Coding"}}"#),
        )
        .unwrap();

        let found = scan(home, &mut Heads::default());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, id);
        assert_eq!(found[0].meta.title, "Remote Coding");
        assert_eq!(found[0].meta.cwd, PathBuf::from("/repo"));
        assert!(!found[0].hidden);

        let mut viewer = viewer(&found[0]);
        let polled = viewer.poll().unwrap();
        let texts: Vec<_> = polled.messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["hello", "shell {\"cmd\":\"pwd\"}", "shell: /repo"]
        );
        assert_eq!(polled.messages[0].role, Role::User);
        assert_eq!(
            polled.messages[2].kind,
            crate::model::MessageKind::ToolResult
        );
        assert_eq!(polled.messages[1].to_proto().tool_call_id, "c1");
        assert_eq!(polled.messages[2].to_proto().tool_call_id, "c1");
        assert_eq!(viewer.state(), SessionState::Running);

        for summary in [
            serde_json::json!([]),
            serde_json::json!([
                {"type":"summary_text","text":"Checking the fixtures."},
                {"type":"summary_text","text":"Two cases remain."}
            ]),
        ] {
            writeln!(
                f,
                "{}",
                serde_json::json!({"type":"response_item","payload":{
                    "type":"reasoning","summary":summary,"encrypted_content":"opaque fixture"
                }})
            )
            .unwrap();
        }
        let summaries = viewer.poll().unwrap().messages;
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].phase, "reasoning");
        assert_eq!(
            summaries[0].text,
            "Checking the fixtures.\nTwo cases remain."
        );

        writeln!(f, r#"{{"type":"response_item","payload":{{"type":"message","role":"assistant","content":[{{"type":"output_text","text":"done `\n<oai-mem-citation>p</oai-mem-citation>`"}}]}}}}"#).unwrap();
        writeln!(
            f,
            r#"{{"type":"event_msg","payload":{{"type":"task_complete"}}}}"#
        )
        .unwrap();
        let polled = viewer.poll().unwrap();
        assert_eq!(polled.messages.len(), 2);
        assert_eq!(
            polled.messages[1].kind,
            crate::model::MessageKind::TurnSummary
        );
        assert_eq!(polled.messages[0].text, "done ``");
        assert_eq!(viewer.state(), SessionState::Idle);
    }

    #[test]
    fn subagent_parent_uses_declared_ancestry_not_ordinary_forks() {
        use serde_json::json;
        let parent = "11111111-1111-4111-8111-111111111111";
        for metadata in [
            json!({"parent_thread_id":parent}),
            json!({"source":{"subagent":{"thread_spawn":{"parent_thread_id":parent}}}}),
            json!({"source":{"subAgent":{"spawn":{"parentThreadId":parent}}}}),
            json!({"source":{"subagent":{"other":"review"}},"forked_from_id":parent}),
        ] {
            assert_eq!(subagent_parent(&metadata).as_deref(), Some(parent));
        }
        assert!(subagent_parent(&json!({"source":"desktop","forked_from_id":parent})).is_none());
        assert!(subagent_parent(&json!({"parent_thread_id":"invalid"})).is_none());
    }

    #[test]
    fn subagent_rollouts_are_hidden_and_archived_flagged() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::create_dir_all(home.join("archived_sessions")).unwrap();
        let id = "1f8d6b3a-2f0e-4c53-9d1a-3a4b5c6d7e8f";
        std::fs::write(
            home.join(format!("archived_sessions/rollout-2026-09-24T10-00-00-{id}.jsonl")),
            format!(r#"{{"type":"session_meta","payload":{{"id":"{id}","source":{{"subagent":{{"kind":"review"}}}}}}}}"#),
        )
        .unwrap();
        let found = scan(home, &mut Heads::default());
        assert_eq!(found.len(), 1);
        assert!(found[0].archived);
        assert!(found[0].hidden);
        assert_eq!(found[0].meta.title, "session 1f8d6b3a");
    }
}
