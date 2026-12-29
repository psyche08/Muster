//! Codex: rollout files under `$CODEX_HOME/sessions` (and
//! `archived_sessions`), `session_index.jsonl` for titles. How a rollout's
//! records become messages is the grammar in `profiles/codex.toml`, read by
//! the engine in `crate::jsonl`; this module keeps discovery, the head
//! metadata and the [`Hooks`] the grammar cannot express.

use std::collections::HashMap;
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

fn homes(config: &crate::AgentConfig) -> impl Iterator<Item = &PathBuf> {
    let own = config.codex_home.as_ref();
    own.into_iter()
        .chain(
            config
                .orca_codex_home
                .as_ref()
                .filter(move |h| Some(*h) != own),
        )
        .chain(
            config
                .orca_runtime_codex_home
                .as_ref()
                .filter(move |h| Some(*h) != own && Some(*h) != config.orca_codex_home.as_ref()),
        )
}

type Histories = HashMap<PathBuf, RecencyCache>;

impl crate::provider::AppDriver for Driver {
    fn watch_roots(&self, config: &crate::AgentConfig) -> Vec<WatchRoot> {
        homes(config)
            .flat_map(|home| {
                [
                    WatchRoot::flat(home.clone()),
                    WatchRoot::tree(home.join("sessions")),
                    WatchRoot::tree(home.join("archived_sessions")),
                ]
            })
            .collect()
    }

    fn sessions_changed(&self, config: &crate::AgentConfig, changes: &Changes) -> bool {
        homes(config).any(|home| {
            changes.touches(&home.join("sessions"))
                || changes.touches(&home.join("archived_sessions"))
                || store_changed(changes, home, "thread_history_1.sqlite")
        })
    }

    fn metadata_changed(&self, config: &crate::AgentConfig, changes: &Changes) -> bool {
        homes(config).any(|home| {
            store_changed(changes, home, "state_5.sqlite")
                || changes.touches(&home.join("session_index.jsonl"))
                || crate::codex_global_state::files(home)
                    .iter()
                    .any(|path| changes.touches(path))
        })
    }

    fn scan(
        &self,
        config: &crate::AgentConfig,
        changes: &Changes,
        rows: &mut Vec<Discovered>,
        state: &mut ScanState,
    ) {
        for home in homes(config) {
            if !changes.touches(home) {
                continue;
            }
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
                for row in rows
                    .iter_mut()
                    .filter(|r| r.provider == PROVIDER && r.path.starts_with(home))
                {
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
                let history = state.of::<Histories>().entry(home.clone()).or_default();
                if changes.full {
                    *history = Default::default();
                }
                if let Ok(found) = history.scan(home) {
                    rows.retain(|r| {
                        !crate::codex_history::is(r) || r.path.parent() != Some(home.as_path())
                    });
                    rows.extend(found);
                }
            }
        }
    }

    fn retain(&self, state: &mut ScanState, paths: &crate::discovery::LivePaths<'_>) {
        retain_heads(state.of::<Heads>(), paths);
    }

    /// The migrated store's precedence: a paginated thread hides its
    /// rollout files, and a rollout file hides any other store row.
    fn listed(&self, config: &crate::AgentConfig, rows: &mut Vec<Discovered>) {
        // Most IDs have only one source. Borrow the IDs and classify only
        // collisions. Keep every tied segment in input order for scan_all.
        let mut first = HashMap::with_capacity(rows.len());
        let mut duplicates = HashMap::new();
        for (i, row) in rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.provider == PROVIDER)
        {
            if let Some(previous) = first.insert(row.id.as_str(), i) {
                duplicates
                    .entry(row.id.as_str())
                    .or_insert_with(|| vec![previous])
                    .push(i);
            }
        }
        if duplicates.is_empty() {
            return;
        }
        let mut keep = vec![true; rows.len()];
        for indices in duplicates.into_values() {
            // Resolve homes before formats. A paginated mirror must not
            // displace a rollout in a higher-priority home.
            let rank = |i: usize| {
                let row = &rows[i];
                let runtime = config
                    .orca_runtime_codex_home
                    .as_ref()
                    .is_some_and(|h| row.path.starts_with(h));
                let isolated =
                    config.orca_codex_home.is_some() && config.in_orca_codex_home(&row.path);
                let format = if !crate::codex_history::is(row) {
                    1
                } else if row.entrypoint.as_deref() == Some("paginated") {
                    2
                } else {
                    0
                };
                (!runtime, !isolated, format)
            };
            let best = indices.iter().copied().map(rank).max().unwrap();
            for i in indices {
                let r = rank(i);
                // A paginated candidate selects the store, including any
                // other segment of that store, just as before.
                keep[i] = (r.0, r.1, r.2 == 1) == (best.0, best.1, best.2 == 1);
            }
        }
        let mut keep = keep.into_iter();
        rows.retain(|_| keep.next().unwrap());
    }

    /// The thread history asked to be read again once its recency settles.
    fn due(&self, config: &crate::AgentConfig, state: &mut ScanState) -> Option<PathBuf> {
        let histories = state.of::<Histories>();
        homes(config).find_map(|home| {
            let history = histories.get_mut(home)?;
            (history.deadline? <= std::time::Instant::now()).then(|| {
                history.deadline = None;
                home.join("thread_history_1.sqlite")
            })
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

    fn after_scan(&self, config: &crate::AgentConfig, rows: &mut Vec<Discovered>) {
        // Codex lists interactive threads, CLI ones included; `codex exec`
        // runs are never in its sidebar.
        for d in rows.iter_mut().filter(|d| d.provider == PROVIDER) {
            d.muster_archivable = d.launch == "exec" || config.in_orca_codex_home(&d.path);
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
        pass: &mut crate::queue::Poll,
    ) -> Result<Vec<crate::queue::QueuedMessage>, crate::Error> {
        let home = homes(config)
            .find(|home| session.path.starts_with(home))
            .ok_or_else(|| {
                crate::Error::Unavailable(crate::display!(agent_errors::CODEX_QUEUE_UNAVAILABLE))
            })?;
        crate::queue::read_in_pass(reader, home, &session.id, pass)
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

/// The text a rich-composer record stands for, for comparison only (display
/// keeps [`display_prompt`]). The composer serializes plain text as Markdown:
/// a line break is a backslash before LF, ASCII punctuation that could start
/// a construct is backslash-escaped (a literal backslash before punctuation
/// is itself escaped), and a space or tab Markdown would drop is a numeric
/// character reference. Undo exactly these; any other text stays as written.
pub(crate) fn composer_plain(raw: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    if !raw.contains(['\\', '&']) {
        return Cow::Borrowed(raw);
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find(['\\', '&']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if let Some(after) = tail.strip_prefix('\\') {
            match after.chars().next() {
                Some(c) if c == '\n' || c.is_ascii_punctuation() => {
                    out.push(c);
                    rest = &after[1..];
                }
                _ => {
                    out.push('\\');
                    rest = after;
                }
            }
        } else if let Some((c, len)) = numeric_reference(tail) {
            out.push(c);
            rest = &tail[len..];
        } else {
            out.push('&');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// `&#x20;` or `&#32;` at the start of `text`: the character and its length.
fn numeric_reference(text: &str) -> Option<(char, usize)> {
    let body = text.strip_prefix("&#")?;
    let (digits, radix, prefix) = match body.strip_prefix(['x', 'X']) {
        Some(hex) => (hex, 16, 3),
        None => (body, 10, 2),
    };
    let len = digits
        .bytes()
        .take_while(|b| char::from(*b).is_digit(radix))
        .count();
    if len == 0 || len > 6 || digits.as_bytes().get(len) != Some(&b';') {
        return None;
    }
    let c = u32::from_str_radix(&digits[..len], radix)
        .ok()
        .and_then(char::from_u32)
        .filter(|c| *c != '\0')?;
    Some((c, prefix + len + 1))
}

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
    // The rollout can record the actual submitted prompt separately from
    // a model-facing response_item with injected context. Receipt only:
    // never add a duplicate message to the visible transcript.
    fn queued_text(&self, record: &Value) -> Option<String> {
        let payload = &record["payload"];
        if record["type"] == "event_msg" && payload["type"] == "user_message" {
            return payload["message"].as_str().map(str::to_owned);
        }
        None
    }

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

    /// The composer wraps bare URLs as links and serializes its text as
    /// Markdown: hard breaks, escaped punctuation, encoded edge spaces.
    fn rewritten_prompt(&self, submitted: &str, observed: &str) -> bool {
        let links = crate::receipt::unwrap_url_links(observed);
        let plain = composer_plain(observed);
        links == submitted
            || display_prompt(&links) == submitted
            || plain.trim_end() == submitted
            || crate::receipt::unwrap_url_links(&plain).trim_end() == submitted
            || (submitted.contains('\n')
                && crate::native_runtime::first_prompt_matches("codex", observed, submitted))
    }

    fn questions(&self, bytes: &[u8], session: &str) -> crate::questions::Snapshot {
        crate::questions::input_requests(bytes, session)
    }

    fn image(
        &self,
        block: &Value,
        _attachment_home: Option<&Path>,
    ) -> Option<crate::model::Preview> {
        crate::inline_image::codex(block, None)
    }

    fn text(&self, role: Role, raw: &str) -> String {
        // The person's answer to async questions is the app's tags.
        if role == Role::User
            && let Some(answer) = crate::questions::reply_text(raw)
        {
            return answer;
        }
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
    /// A rollout's `item_completed` event: the item as the app's history
    /// shows it (`codex_history::project_all`).
    fn structured_item(
        &self,
        offset: u64,
        record: &Value,
        cwd: &Path,
    ) -> Option<(String, Vec<Message>)> {
        let payload = &record["payload"];
        if record["type"] != "event_msg" || payload["type"] != "item_completed" {
            return None;
        }
        let item = &payload["item"];
        let ts = payload["completed_at_ms"]
            .as_i64()
            .unwrap_or_else(|| crate::jsonl::timestamp(records(), record) as i64 * 1000);
        let cwd = (!cwd.as_os_str().is_empty()).then_some(cwd);
        let shown = thread_item(item)
            .and_then(|item| crate::codex_history::project_all(&offset.to_string(), &item, ts, cwd))
            .unwrap_or_default()
            .into_iter()
            .map(|mut message| {
                // Named by the record's offset, as the rollout's other messages.
                if let Some(id) = message.id.strip_prefix("sqlite:") {
                    message.id = id.to_owned();
                }
                message
            })
            .collect();
        Some((item["id"].as_str().unwrap_or("").to_owned(), shown))
    }
    /// Code mode's `exec` runs JavaScript whose commands, edits and tool
    /// calls the rollout records as items.
    fn code_call(&self, call: &Value) -> bool {
        call["type"] == "custom_tool_call" && call["name"] == "exec"
    }
    fn tool_namespace<'a>(&self, call: &'a Value) -> Option<&'a str> {
        call["namespace"].as_str()
    }
}

/// A rollout's `item_completed` item in the shape the app-server's history
/// stores (`codex_history::project_all`): its type and top-level keys
/// camelCase, a command line as one string, file changes as a list, an
/// extension item as the item it stands for. `None` for the messages,
/// reasoning and tool outputs the rollout's own records show, and for an
/// item it cannot convert.
fn thread_item(item: &Value) -> Option<Value> {
    let kind = item["type"].as_str()?;
    if matches!(
        kind,
        "UserMessage" | "AgentMessage" | "Reasoning" | "FunctionCallOutput"
    ) {
        return None;
    }
    let mut out = serde_json::Map::new();
    for (key, value) in item.as_object()? {
        // A generated image's own bytes, base64: never copied.
        if !(kind == "ImageGeneration" && key == "result") {
            out.insert(camel_case(key), value.clone());
        }
    }
    let mut first = kind.chars();
    let kind_camel = first
        .next()
        .map(|c| c.to_ascii_lowercase().to_string() + first.as_str())?;
    out.insert("type".into(), Value::String(kind_camel));
    match kind {
        "CommandExecution" => {
            if let Some(argv) = item["command"].as_array() {
                out.insert("command".into(), Value::String(command_line(argv)));
            }
        }
        "FileChange" => {
            if let Some(changes) = item["changes"].as_object() {
                let list = changes
                    .iter()
                    .map(|(path, change)| {
                        serde_json::json!({
                            "path": path,
                            "kind": {"type": change["type"], "move_path": change["move_path"]},
                            "diff": change["unified_diff"]
                                .as_str()
                                .or_else(|| change["content"].as_str())
                                .unwrap_or(""),
                        })
                    })
                    .collect();
                out.insert("changes".into(), Value::Array(list));
            }
        }
        "Extension" => {
            let kind = match item["kind"].as_str()? {
                "web.search" => "webSearch",
                "clock.sleep" => "sleep",
                _ => return None,
            };
            out.insert("type".into(), Value::String(kind.into()));
        }
        _ => {}
    }
    Some(Value::Object(out))
}

/// `snake_case` as `camelCase`; a camelCase key stays as it is.
fn camel_case(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut upper = false;
    for c in key.chars() {
        if c == '_' {
            upper = !out.is_empty();
        } else if upper {
            out.push(c.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// A command's argv as the person reads it: the script of a shell's `-lc`
/// or `-c`, else the words joined.
fn command_line(argv: &[Value]) -> String {
    let words: Vec<&str> = argv.iter().filter_map(Value::as_str).collect();
    match words.as_slice() {
        [shell, "-lc" | "-c", script]
            if Path::new(shell)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| matches!(n, "bash" | "zsh" | "sh")) =>
        {
            (*script).to_owned()
        }
        _ => words.join(" "),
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

pub(crate) fn retain_heads(heads: &mut Heads, paths: &crate::discovery::LivePaths<'_>) {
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
    let registry = std::cell::OnceCell::new();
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
                            .is_some_and(is_rollout)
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
        // While Codex compresses a rollout both files can exist for a
        // moment: the plain one is the session.
        files.retain(|path| {
            !crate::transcript::compressed(path) || !path.with_extension("").is_file()
        });
        for path in files {
            if out.len() >= MAX_FILES {
                break;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            let modified = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            let head = heads.get(&path, modified, meta.len(), |path| {
                // Decoding even a compressed rollout's head means decoding
                // its first window (megabytes); the thread registry already
                // says what the head would.
                crate::transcript::compressed(path)
                    .then(|| filename_id(path))
                    .flatten()
                    .and_then(|id| {
                        registry
                            .get_or_init(|| registry_heads(home))
                            .get(&id)
                            .cloned()
                    })
                    .unwrap_or_else(|| Head::read(path))
            });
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
                relation: if head.hidden {
                    "subagent"
                } else if head.attached && head.parent_id.is_some() {
                    "sidechat"
                } else {
                    ""
                },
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

pub(crate) fn active_rollouts(home: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    walk(&home.join("sessions"), 0, &mut files);
    files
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
        } else if kind.is_file() && is_rollout(&entry.file_name().to_string_lossy()) {
            out.push(path);
        }
    }
}

/// A rollout file's name: `rollout-….jsonl`, or `rollout-….jsonl.zst` once
/// Codex has compressed the finished rollout (read through its frames).
fn is_rollout(name: &str) -> bool {
    name.starts_with("rollout-") && (name.ends_with(".jsonl") || name.ends_with(".jsonl.zst"))
}

pub(crate) fn filename_id(path: &Path) -> Option<String> {
    // A compressed rollout is named after the rollout it holds.
    let name = path.file_name()?.to_str()?;
    let stem = Path::new(name.strip_suffix(".zst").unwrap_or(name))
        .file_stem()?
        .to_str()?;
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
    /// A side chat the parent attached (`attached_thread`): the app lists
    /// it under its parent, never as a row of its own (ADR 0020).
    attached: bool,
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
                    let attached = attached_parent(payload).filter(|_| !head.hidden);
                    head.attached = attached.is_some();
                    head.parent_id = subagent_parent(payload)
                        .or(attached)
                        .filter(|id| Some(id) != head.id.as_ref());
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

/// The heads of the threads Codex's registry (`state_5.sqlite`) lists, by
/// thread id: what each rollout's own head says (the registry records its
/// `session_meta` and first prompt), for compressed rollouts that are not
/// decoded to read it. Empty without a readable registry.
fn registry_heads(home: &Path) -> HashMap<String, Head> {
    use rusqlite::{Connection, OpenFlags};
    let read = || -> rusqlite::Result<HashMap<String, Head>> {
        let db = Connection::open_with_flags(
            home.join("state_5.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        db.busy_timeout(std::time::Duration::from_millis(100))?;
        let mut query = db.prepare(
            "SELECT id, cwd, source, thread_source, originator, first_user_message
             FROM threads LIMIT 20000",
        )?;
        let mut rows = query.query([])?;
        let mut out = HashMap::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            if !is_uuid(&id) {
                continue;
            }
            let id = id.to_ascii_lowercase();
            let source: Option<String> = row.get(2)?;
            let originator: Option<String> = row.get(4)?;
            let first: Option<String> = row.get(5)?;
            // The rollout's metadata as `session_meta` carries it.
            let payload = serde_json::json!({
                "source": source.as_deref().map(|s| serde_json::from_str(s)
                    .unwrap_or_else(|_| Value::String(s.to_owned()))),
                "thread_source": row.get::<_, Option<String>>(3)?,
            });
            let head = Head {
                cwd: row
                    .get::<_, Option<String>>(1)?
                    .filter(|cwd| !cwd.is_empty())
                    .map(PathBuf::from),
                hidden: is_subagent(&payload),
                owned_by_muster: originator.as_deref() == Some("muster"),
                parent_id: subagent_parent(&payload).filter(|parent| *parent != id),
                first_prompt: first
                    .filter(|text| !text.trim().is_empty() && !is_wrapper(text))
                    .map(|text| title_from(&text)),
                launch: crate::launch::codex(originator.as_deref(), source.as_deref()),
                id: Some(id.clone()),
                attached: false,
            };
            out.insert(id, head);
        }
        // Older registries have no side-chat column; their rows keep no
        // parent rather than losing every head.
        if let Ok(mut query) = db.prepare(
            "SELECT id, attached_thread_parent_id FROM threads
             WHERE attached_thread_parent_id IS NOT NULL LIMIT 20000",
        ) {
            let mut rows = query.query([])?;
            while let Some(row) = rows.next()? {
                let (id, parent): (String, String) = (row.get(0)?, row.get(1)?);
                let (id, parent) = (id.to_ascii_lowercase(), parent.to_ascii_lowercase());
                if !is_uuid(&parent) || parent == id {
                    continue;
                }
                if let Some(head) = out.get_mut(&id).filter(|head| !head.hidden) {
                    head.attached = true;
                    head.parent_id = Some(parent);
                }
            }
        }
        Ok(out)
    };
    read().unwrap_or_default()
}

/// The thread a side chat was attached to. Codex Desktop forks its parent
/// for a side conversation and marks the fork `attached_thread`; the
/// registry records the same link as `attached_thread_parent_id`.
fn attached_parent(payload: &Value) -> Option<String> {
    (payload["attached_thread"] == true)
        .then(|| payload["forked_from_id"].as_str())
        .flatten()
        .filter(|id| is_uuid(id))
        .map(str::to_ascii_lowercase)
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
    fn home_precedes_format_and_all_winning_segments_survive() {
        use crate::provider::AppDriver;
        let config = crate::AgentConfig {
            codex_home: Some("desktop".into()),
            orca_codex_home: Some("private".into()),
            orca_runtime_codex_home: Some("runtime".into()),
            ..Default::default()
        };
        let row = |path: &str, paginated: bool| {
            let mut r = crate::app_rpc::row(PROVIDER, "same".into(), "test", Default::default(), 1);
            r.path = path.into();
            r.entrypoint = paginated.then(|| "paginated".into());
            r
        };
        let mut cases = vec![
            row("runtime/thread_history_1.sqlite", true),
            row("private/thread_history_1.sqlite", true),
            row("desktop/a.jsonl", false),
            row("desktop/thread_history_1.sqlite", false),
            row("desktop/b.jsonl", false),
        ];
        let mut other = row("other/file", false);
        other.provider = crate::claude::PROVIDER;
        cases.push(other);
        let check = |mut rows: Vec<Discovered>, expected: &[usize]| {
            let paths: Vec<_> = expected.iter().map(|&i| rows[i].path.clone()).collect();
            DRIVER.listed(&config, &mut rows);
            assert_eq!(rows.into_iter().map(|r| r.path).collect::<Vec<_>>(), paths);
        };
        check(cases.clone(), &[2, 4, 5]);
        cases.push(row("desktop/thread_history_1.sqlite", true));
        check(cases, &[3, 5, 6]);
    }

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

    /// Synthetic prompts in the shapes the composer wrote for real sends: a
    /// steered prompt with code ticks, a list after a blank line, encoded
    /// edge spaces, escaped literal backslashes and a typed reference.
    #[test]
    fn composer_markdown_records_match_only_the_prompt_they_encode() {
        use crate::receipt::text_matches;
        let codex = crate::codex::PROVIDER;
        let encoded = [
            (
                "Run `cargo test` in the `fixtures` folder",
                "Run \\`cargo test\\` in the \\`fixtures\\` folder\n",
            ),
            (
                "Plan:\n\nfirst\n- item\n* star\n# not a heading\n1. one\n> quote\nend.",
                "Plan:\\\n\\\nfirst\\\n\\- item\\\n\\* star\\\n\\# not a heading\\\n1\\. one\\\n\\> quote\\\nend.\n",
            ),
            ("a \n b", "a&#x20;\\\n&#x20;b"),
            ("tab\there", "tab&#9;here"),
            ("C:\\*.txt and \\_x", "C:\\\\\\*.txt and \\\\\\_x"),
            ("Use &#x20; here", "Use \\&#x20; here"),
            ("[a] <b> _c_ ~d~", "\\[a] \\<b> \\_c\\_ \\~d\\~"),
            (
                "open https://example.com/a_b now",
                "open [https://example.com/a\\_b](https://example.com/a_b) now",
            ),
        ];
        for (prompt, record) in encoded {
            assert!(text_matches(codex, prompt, record), "{record:?}");
            assert!(!text_matches(crate::claude::PROVIDER, prompt, record));
            assert!(crate::queue::display_matches(Some(codex), prompt, record));
        }
        for (prompt, record) in [
            // A different prompt, or one only partly written.
            ("Run cargo test now", "Run \\`cargo test\\` now"),
            ("Run `cargo test` now", "Run \\`cargo test\\`…"),
            // An escape is undone once: literal Markdown stays literal.
            ("Run `x`", "Run \\\\`x\\\\`"),
            ("Use   here", "Use \\&#x20; here"),
            // Only ASCII punctuation, LF and valid references are encodings.
            ("ab", "a\\b"),
            ("a 中", "a \\中"),
            ("x", "&#x78"),
            ("\0", "&#0;"),
            ("?", "&#x110000;"),
            ("x", "&#x0000078;"),
        ] {
            assert!(!text_matches(codex, prompt, record), "{record:?}");
        }
        for literal in ["a\\b", "&#xZZ;", "&#;", "&", "\\", "& #x20;"] {
            assert_eq!(composer_plain(literal), literal);
        }
        assert!(matches!(
            composer_plain("plain text"),
            std::borrow::Cow::Borrowed(_)
        ));

        // The steered record arrives in the running turn, after the press.
        let prompt = "Check `ls -la` output\n\n- then report";
        let record = |text: &str| serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":text}]}});
        let steered = record("Check \\`ls -la\\` output\\\n\\\n\\- then report\n");
        let mut file = tempfile::NamedTempFile::new().unwrap();
        writeln!(file, "{steered}").unwrap();
        let mut receipt = crate::receipt::Receipt::new(file.path(), codex, prompt).unwrap();
        assert!(
            !receipt.confirmed(),
            "an earlier equal steer is not this send"
        );
        writeln!(file, "{}", record("Check \\`ls -la\\` output\n")).unwrap();
        assert!(!receipt.confirmed(), "a partial prompt is not this send");
        writeln!(file, "{steered}").unwrap();
        assert!(receipt.confirmed());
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

/// Rollouts the reader used to miss or misread (synthetic fixtures).
#[cfg(test)]
mod rollout_gap_tests {
    use super::*;
    use crate::viewer::Viewer as _;
    use serde_json::json;

    const ID: &str = "2f8d6b3a-2f0e-4c53-9d1a-3a4b5c6d7e8f";

    fn rollout(answer: &str) -> String {
        let reply = format!(
            "<send_user_message_question_reply>{}</send_user_message_question_reply>",
            json!([{"questionItemId":"[\"request_user_input_async\",\"ask\",0]","question":"Which view?","answer":answer}])
        );
        let args = json!({"questions":[{"title":"Which view?","options":["Summary","Details"]}]});
        [
            json!({"type":"session_meta","payload":{"id":ID,"cwd":"/workspace/example"}}),
            json!({"type":"turn_context","payload":{"model":"gpt-test"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Report on the tests"}]}}),
            json!({"type":"response_item","payload":{"type":"function_call","name":"request_user_input_async","call_id":"ask","arguments":args.to_string()}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":reply}]}}),
        ]
        .iter()
        .map(|r| format!("{r}\n"))
        .collect()
    }

    #[test]
    fn a_question_answer_reads_as_the_persons_message_and_still_answers() {
        let dir = tempfile::tempdir().unwrap();
        let day = dir.path().join("sessions/2026/09/24");
        std::fs::create_dir_all(&day).unwrap();
        let log = rollout("Details");
        std::fs::write(
            day.join(format!("rollout-2026-09-24T10-00-00-{ID}.jsonl")),
            &log,
        )
        .unwrap();
        let found = scan(dir.path(), &mut Heads::default());
        let users: Vec<_> = viewer(&found[0])
            .poll()
            .unwrap()
            .messages
            .into_iter()
            .filter(|m| m.role == Role::User)
            .map(|m| m.text)
            .collect();
        assert_eq!(users, ["Report on the tests", "Details"]);
        // The question state reads the same record.
        let state = crate::questions::input_requests(log.as_bytes(), ID);
        assert!(state.pending.is_none());
        assert!(state.resolved.contains("question:ask"));
    }

    #[test]
    fn compressed_rollouts_are_discovered_and_read() {
        use ruzstd::encoding::{CompressionLevel, compress_to_vec};
        let dir = tempfile::tempdir().unwrap();
        let day = dir.path().join("archived_sessions");
        std::fs::create_dir_all(&day).unwrap();
        let name = format!("rollout-2026-09-24T10-00-00-{ID}.jsonl");
        let log = rollout("Summary");
        std::fs::write(
            day.join(format!("{name}.zst")),
            compress_to_vec(log.as_bytes(), CompressionLevel::Fastest),
        )
        .unwrap();
        let found = scan(dir.path(), &mut Heads::default());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, ID);
        assert!(found[0].archived);
        assert_eq!(found[0].meta.title, "Report on the tests");
        assert_eq!(found[0].meta.cwd, PathBuf::from("/workspace/example"));
        let mut reader = viewer(&found[0]);
        let texts: Vec<_> = reader
            .poll()
            .unwrap()
            .messages
            .into_iter()
            .map(|m| m.text)
            .collect();
        assert_eq!(
            texts.first().map(String::as_str),
            Some("Report on the tests")
        );
        assert_eq!(texts.last().map(String::as_str), Some("Summary"));
        // Its name alone gives the thread when the head does not.
        assert_eq!(
            filename_id(&day.join(format!("{name}.zst"))).as_deref(),
            Some(ID)
        );
        // While both exist, the plain rollout is the session.
        std::fs::write(day.join(&name), &log).unwrap();
        let found = scan(dir.path(), &mut Heads::default());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, day.join(&name));
        // A changed compressed file is found on its own.
        std::fs::remove_file(day.join(&name)).unwrap();
        let changed = scan_paths(
            dir.path(),
            &mut Heads::default(),
            &[day.join(format!("{name}.zst"))],
        );
        assert_eq!(changed.len(), 1);
    }
    /// The registry already says what a compressed rollout's head would:
    /// the walker takes it from there instead of decoding the rollout.
    #[test]
    fn compressed_rollout_heads_come_from_the_thread_registry() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("archived_sessions");
        std::fs::create_dir_all(&root).unwrap();
        let parent = "11111111-1111-4111-8111-111111111111";
        let child = "5f8d6b3a-2f0e-4c53-9d1a-3a4b5c6d7e8f";
        let owned = "6f8d6b3a-2f0e-4c53-9d1a-3a4b5c6d7e8f";
        for id in [ID, child, owned] {
            // Not a readable frame: only the registry can describe it.
            std::fs::write(
                root.join(format!("rollout-2026-09-24T10-00-00-{id}.jsonl.zst")),
                b"not zstd",
            )
            .unwrap();
        }
        let state = rusqlite::Connection::open(dir.path().join("state_5.sqlite")).unwrap();
        state
            .execute_batch("CREATE TABLE threads(id TEXT,cwd TEXT,source TEXT,thread_source TEXT,originator TEXT,first_user_message TEXT)")
            .unwrap();
        let spawn = json!({"subagent":{"thread_spawn":{"parent_thread_id":parent}}}).to_string();
        for (id, source, originator, first) in [
            (ID, "vscode", "Codex Desktop", "Summarize the release notes"),
            (
                child,
                spawn.as_str(),
                "Codex Desktop",
                "<environment_context>x</environment_context>",
            ),
            (owned, "vscode", "muster", "Owned elsewhere"),
        ] {
            state
                .execute(
                    "INSERT INTO threads VALUES(?1,'/workspace/example',?2,'user',?3,?4)",
                    (id, source, originator, first),
                )
                .unwrap();
        }
        let mut found = scan(dir.path(), &mut Heads::default());
        found.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(
            found.len(),
            2,
            "a Muster-owned rollout is not a desktop session"
        );
        assert_eq!(found[0].id, ID);
        assert_eq!(found[0].meta.title, "Summarize the release notes");
        assert_eq!(found[0].meta.cwd, PathBuf::from("/workspace/example"));
        assert_eq!(found[0].launch, "desktop");
        assert!(!found[0].hidden && found[0].archived);
        assert_eq!(found[1].id, child);
        assert!(found[1].hidden);
        assert_eq!(found[1].parent_id.as_deref(), Some(parent));
        assert_eq!(found[1].meta.title, "session 5f8d6b3a");
    }

    #[test]
    fn completed_items_replace_code_mode_exec_and_name_namespaced_tools() {
        let event = |payload: Value| json!({"type":"event_msg","payload":payload});
        let response = |payload: Value| json!({"type":"response_item","payload":payload});
        let item = |item: Value| {
            event(
                json!({"type":"item_completed","thread_id":ID,"turn_id":"t1",
                "started_at_ms":1000,"completed_at_ms":2000,"item":item}),
            )
        };
        let records = [
            json!({"type":"session_meta","payload":{"id":ID,"cwd":"/workspace/example"}}),
            json!({"type":"turn_context","payload":{"model":"gpt-test"}}),
            event(json!({"type":"task_started"})),
            response(json!({"type":"message","role":"user",
                "content":[{"type":"input_text","text":"List the files"}]})),
            item(json!({"type":"UserMessage","id":"u1",
                "content":[{"type":"text","text":"List the files"}]})),
            response(
                json!({"type":"custom_tool_call","name":"exec","call_id":"x1","status":"completed",
                "input":"text(await tools.exec_command({cmd: 'ls'}))"}),
            ),
            item(
                json!({"type":"CommandExecution","id":"c1","command":["/bin/zsh","-lc","ls"],
                "cwd":"/workspace/example","aggregated_output":"a","exit_code":0,
                "status":"completed","source":"unified_exec_startup","process_id":"1",
                "parsed_cmd":[],"duration":{"secs":0,"nanos":1}}),
            ),
            response(json!({"type":"custom_tool_call_output","call_id":"x1",
                "output":[{"type":"input_text","text":"a"}]})),
            response(
                json!({"type":"function_call","namespace":"collaboration","name":"send_message",
                "call_id":"m1","arguments":"{\"target\":\"helper\",\"message\":\"Check a\"}"}),
            ),
            response(json!({"type":"function_call_output","call_id":"m1","output":"sent"})),
            // The same call as an item: shown once.
            item(
                json!({"type":"SubAgentActivity","id":"m1","agent_path":"/root/helper",
                "agent_thread_id":"t2","kind":"interacted","model":null,"reasoning_effort":null}),
            ),
            item(
                json!({"type":"FileChange","id":"f1","status":"completed","stdout":"","stderr":"",
                "changes":{"/workspace/example/a.txt":{"type":"update","move_path":null,
                    "unified_diff":"@@ -1 +1 @@\n-a\n+b\n"}}}),
            ),
            item(
                json!({"type":"ImageGeneration","id":"g1","status":"completed","revised_prompt":"A map",
                "saved_path":"/workspace/example/missing.png","result":"QUJD"}),
            ),
            item(
                json!({"type":"AgentMessage","id":"a1","phase":"final_answer",
                "content":[{"type":"Text","text":"Done"}]}),
            ),
            response(
                json!({"type":"message","role":"assistant","phase":"final_answer",
                "content":[{"type":"output_text","text":"Done"}]}),
            ),
            event(json!({"type":"task_complete"})),
            // A turn without items keeps its code call.
            event(json!({"type":"task_started"})),
            response(
                json!({"type":"custom_tool_call","name":"exec","call_id":"x2","input":"1 + 1"}),
            ),
            response(json!({"type":"custom_tool_call_output","call_id":"x2","output":"2"})),
            event(json!({"type":"task_complete"})),
        ];
        let dir = tempfile::tempdir().unwrap();
        let day = dir.path().join("archived_sessions");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(
            day.join(format!("rollout-2026-09-24T10-00-00-{ID}.jsonl")),
            records.iter().map(|r| format!("{r}\n")).collect::<String>(),
        )
        .unwrap();
        let found = scan(dir.path(), &mut Heads::default());
        use crate::model::MessageKind::{Text, ToolCall, ToolResult, TurnSummary};
        let messages: Vec<_> = viewer(&found[0])
            .poll()
            .unwrap()
            .messages
            .into_iter()
            .filter(|m| m.kind != TurnSummary)
            .collect();
        let rows: Vec<_> = messages
            .iter()
            .map(|m| (m.kind, m.tool_name.as_str(), m.text.as_str()))
            .collect();
        let patch = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-a\n+b\n";
        assert_eq!(
            rows,
            [
                (Text, "", "List the files"),
                (ToolCall, "shell", "ls\na"),
                (
                    ToolCall,
                    "collaboration.send_message",
                    "collaboration.send_message {\"target\":\"helper\",\"message\":\"Check a\"}"
                ),
                (
                    ToolResult,
                    "collaboration.send_message",
                    "collaboration.send_message: sent"
                ),
                (ToolCall, "diff", "Edited a.txt"),
                (ToolResult, "diff", patch),
                (
                    Text,
                    "",
                    "Generated image\nImage preview unavailable\nA map"
                ),
                (Text, "", "Done"),
                (ToolCall, "exec", "exec 1 + 1"),
                (ToolResult, "exec", "exec: 2"),
            ]
        );
        assert_eq!(messages[1].tool_status, "completed");
        assert!(messages.iter().all(|m| !m.text.contains("text(await")));
        let ids: std::collections::HashSet<_> = messages.iter().map(|m| &m.id).collect();
        assert_eq!(ids.len(), messages.len());
        assert_eq!(messages[4].tool_call_id, messages[5].tool_call_id);
    }
}
