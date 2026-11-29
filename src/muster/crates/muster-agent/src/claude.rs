//! Claude Code: transcripts under `$CLAUDE_CONFIG_DIR/projects/<project>/<uuid>.jsonl`,
//! `sessions-index.json` per project for archived flags. How a transcript's
//! records become messages is the grammar in `profiles/claude.toml`, read by
//! the engine in `crate::jsonl`; this module keeps discovery, the head
//! metadata, the desktop registry and the [`Hooks`] the grammar cannot
//! express (titles, pasted content, the prompt queue, usage).

use crate::ax_engine::sidebar::nested::NestedSession;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::discovery::{Changes, replace_paths, scoped_paths};
use crate::jsonl::{Hooks, JsonlViewer};
use crate::model::{Message, Provider, Role, SessionMeta, SessionState, title_from};
use crate::profile::Records;
use crate::provider::{ScanState, WatchRoot};
use crate::text::{is_wrapper, strip_hidden_blocks};
use crate::viewer::{Discovered, HeadCache, head_records, is_uuid};

/// Claude Code, as the provider of its sessions.
pub const PROVIDER: Provider = Provider::of(&crate::profile::CLAUDE_APP);

/// Claude Code's code: its hooks and its home.
pub struct Driver;

pub static DRIVER: Driver = Driver;

impl crate::provider::AppDriver for Driver {
    fn nested_session(&self, session: &str) -> Option<NestedSession> {
        desktop_nested_session(&desktop_registry()?, session)
    }

    fn watch_roots(&self, config: &crate::AgentConfig) -> Vec<WatchRoot> {
        let mut roots = Vec::new();
        if let Some(home) = &config.claude_home {
            roots.push(WatchRoot::tree(home.join("projects")));
        }
        if let Some(root) = &config.claude_desktop {
            roots.push(WatchRoot::tree(root.clone()));
            if let Some(parent) = root.parent() {
                roots.push(WatchRoot::tree(parent.join("Local Storage/leveldb")));
            }
        }
        roots
    }

    fn sessions_changed(&self, config: &crate::AgentConfig, changes: &Changes) -> bool {
        config
            .claude_home
            .as_ref()
            .is_some_and(|home| changes.touches(&home.join("projects")))
    }

    fn metadata_changed(&self, config: &crate::AgentConfig, changes: &Changes) -> bool {
        config.claude_desktop.as_ref().is_some_and(|root| {
            changes.touches(root)
                || root
                    .parent()
                    .is_some_and(|p| changes.touches(&p.join("Local Storage/leveldb")))
        })
    }

    fn scan(
        &self,
        config: &crate::AgentConfig,
        changes: &Changes,
        rows: &mut Vec<Discovered>,
        state: &mut ScanState,
    ) {
        let Some(home) = &config.claude_home else {
            return;
        };
        let mut changes = changes.clone();
        for path in changes.paths.clone() {
            if path.file_name().is_some_and(|n| n == "sessions-index.json") {
                if let Some(parent) = path.parent() {
                    changes.paths.insert(parent.to_owned());
                }
            }
        }
        let paths = scoped_paths(&changes, &[home.join("projects")]);
        replace_paths(
            rows,
            PROVIDER,
            &paths,
            scan_paths(home, state.of::<Heads>(), &paths),
        );
    }

    fn retain(&self, state: &mut ScanState, paths: &HashSet<PathBuf>) {
        retain_heads(state.of::<Heads>(), paths);
    }

    /// One row per session: the newest of its transcript files.
    fn listed(&self, rows: &mut Vec<Discovered>) {
        let own = newest(
            rows.iter()
                .filter(|r| r.provider == PROVIDER)
                .cloned()
                .collect(),
        );
        rows.retain(|r| r.provider != PROVIDER);
        rows.extend(own);
    }

    /// Claude Desktop hands the text to Claude Code, which runs the command.
    fn typed_commands(&self) -> bool {
        true
    }

    fn hooks(&self) -> Option<&'static dyn Hooks> {
        Some(&HOOKS)
    }

    fn home<'a>(&self, config: &'a crate::AgentConfig) -> Option<&'a PathBuf> {
        config.claude_home.as_ref()
    }

    fn after_scan(&self, config: &crate::AgentConfig, rows: &mut Vec<Discovered>) {
        if let Some(root) = &config.claude_desktop {
            let mut found: Vec<_> = rows
                .iter()
                .filter(|r| r.provider == PROVIDER)
                .cloned()
                .collect();
            apply_desktop_relationships(root, &mut found);
            let (known, archived) = desktop_sessions(root);
            for d in &mut found {
                if archived.contains(&d.id) {
                    d.archived = true;
                    d.meta.archived = true;
                }
                d.muster_archivable = d.launch != "desktop" && !known.contains(&d.id);
            }
            rows.retain(|r| r.provider != PROVIDER);
            rows.extend(found);
        } else {
            for d in rows.iter_mut().filter(|d| d.provider == PROVIDER) {
                d.muster_archivable = d.launch != "desktop";
            }
        }
    }

    fn refresh_title(
        &self,
        d: &mut Discovered,
        _cached: Option<&Discovered>,
        known: Option<&Discovered>,
        unchanged: Option<&Discovered>,
    ) {
        // A Claude name lives in its transcript, and the head holds
        // only the first one. Start from what a scan or a viewer last
        // knew about this file, then look for a later rename.
        if let Some(known) = unchanged {
            d.meta.title = known.meta.title.clone();
            d.custom_title = known.custom_title;
            return;
        }
        let mut prior = (d.meta.title.clone(), d.custom_title);
        if let Some(known) = known
            && !(d.custom_title && !known.custom_title)
            && !known.meta.title.starts_with("session ")
        {
            prior = (known.meta.title.clone(), known.custom_title);
        }
        (d.meta.title, d.custom_title) = refreshed_title(&d.path, prior);
    }

    fn navigates_by_title(&self) -> bool {
        // Local Claude navigates only through UUID mapping, including when
        // titles are duplicated, renamed, absent, or unreadable.
        false
    }

    fn queued(
        &self,
        _config: &crate::AgentConfig,
        reader: &mut crate::queue::Reader,
        session: &Discovered,
    ) -> Result<Vec<crate::queue::QueuedMessage>, crate::Error> {
        crate::queue::read_claude(reader, &session.path, &session.id)
    }

    fn queue_follows_desktop_input(&self) -> bool {
        true
    }

    fn question_reader(
        &self,
        path: &Path,
        session: &str,
    ) -> Option<crate::provider::QuestionReader> {
        let mut file = crate::claude_cards::TrackedFile::new(path, session);
        let session = session.to_owned();
        Some(Box::new(move |path: &Path| file.read(path, &session)))
    }

    fn delivered_file(
        &self,
        transcript: &Path,
        link: &str,
    ) -> Option<Result<PathBuf, crate::Error>> {
        Some(crate::claude_cards::delivered_file(transcript, link))
    }

    fn controller_knows_process(&self) -> bool {
        // The worker registers itself; see `observe`.
        false
    }

    fn desktop_input(
        &self,
        session: &str,
        entrypoint: Option<&str>,
        archived: bool,
    ) -> Result<(), crate::Error> {
        if archived {
            return Err(crate::Error::Unavailable(format!(
                "Claude Code session {} is archived, so Claude.app no longer lists it; unarchive it there first. Nothing was sent.",
                &session[..8.min(session.len())]
            )));
        }
        desktop_input(session, entrypoint, || {
            desktop_registry().is_some_and(|root| desktop_registry_knows(&root, session))
        })
    }

    fn side_chat(&self) -> Option<crate::provider::SideChat> {
        let ask: crate::provider::SideChat = crate::side_chat::claude_answer;
        Some(ask)
    }

    fn sections(&self, config: &crate::AgentConfig) -> Option<crate::sections::Read> {
        crate::sections::claude_sections(config)
    }

    fn native_title(&self, config: &crate::AgentConfig, id: &str) -> Option<String> {
        crate::sections::claude_title(config, id)
    }

    fn creation_rank(&self) -> Option<u8> {
        Some(0)
    }

    fn organizer(&self) -> Option<&'static dyn crate::organization::Organizer> {
        Some(&crate::organization::ClaudeRegistry)
    }
}

/// What the app's verified workers say about their sessions: each one
/// registers the session it serves and whether it is busy.
pub(crate) fn observe(
    registrations: Vec<(
        crate::claude_runtime::Registration,
        crate::controller::ProcessState,
    )>,
    catalog: &HashMap<String, Discovered>,
    reader: &mut crate::recency::ActivityReader,
    observed: &mut HashMap<String, crate::RuntimeObservation>,
) {
    for (registration, process_state) in registrations {
        let Some(d) = catalog
            .get(&registration.session)
            .filter(|d| d.provider == PROVIDER)
        else {
            continue;
        };
        let (transcript, timestamp) = reader.read(
            &registration.session,
            &d.path,
            d.provider,
            registration.process.start,
            false,
        );
        // An assistant end_turn finishes its reply, not the worker's
        // lifecycle: Stop hooks, queued continuations and approvals can
        // still be active. A verified busy/waiting worker owns that phase.
        let active_after_reply = transcript == SessionState::Idle
            && matches!(
                registration.activity,
                SessionState::Running | SessionState::WaitingApproval
            );
        let activity = if active_after_reply
            || (registration.status_unix >= timestamp
                && registration.activity != SessionState::Unknown)
        {
            registration.activity
        } else {
            transcript
        };
        // Claude's inline subagents share this verified worker, but not its
        // turn state: a parent can be idle while background work continues.
        // Only provider-declared children and records from this launch count.
        for child in catalog.values().filter(|child| {
            child.provider == PROVIDER
                && child.hidden
                && !child.archived
                && child.parent_id.as_deref() == Some(registration.session.as_str())
        }) {
            observed.insert(
                child.id.clone(),
                crate::RuntimeObservation {
                    observed: std::time::Instant::now(),
                    activity: reader
                        .read(
                            &child.id,
                            &child.path,
                            child.provider,
                            registration.process.start,
                            true,
                        )
                        .0,
                    process_state,
                },
            );
        }
        observed.insert(
            registration.session,
            crate::RuntimeObservation {
                observed: std::time::Instant::now(),
                activity,
                process_state,
            },
        );
    }
}

/// The transcript record grammar (`profiles/claude.toml`).
pub fn records() -> &'static Records {
    crate::profile::CLAUDE_APP
        .records
        .expect("the Claude profile describes a jsonl source")
}

pub fn home() -> Option<PathBuf> {
    crate::jsonl::home(records())
}

/// What the grammar cannot say about a transcript.
pub struct ClaudeHooks;

pub static HOOKS: ClaudeHooks = ClaudeHooks;

impl Hooks for ClaudeHooks {
    fn compaction(&self, record: &Value) -> Option<bool> {
        if (record["type"] == "system" && record["subtype"] == "compact_boundary")
            || record["isCompactSummary"] == true
        {
            return Some(true);
        }
        if record["isMeta"] == true || record["isSidechain"] == true {
            return None;
        }
        let message = &record["message"];
        match message["role"].as_str()? {
            "assistant" => Some(false),
            "user" => {
                let content = &message["content"];
                let text = match content {
                    Value::String(text) => text.clone(),
                    Value::Array(parts) => {
                        if parts.iter().any(|p| p["type"] == "tool_result") {
                            return Some(false);
                        }
                        parts
                            .iter()
                            .filter(|p| p["type"] == "text")
                            .filter_map(|p| p["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                    _ => return None,
                };
                // `/compact` and its output are recorded as command tags.
                (!crate::claude::user_text(&text).is_empty()).then_some(false)
            }
            _ => None,
        }
    }

    /// A subagent's own records are all sidechain records.
    fn child_record(&self, record: &Value) -> Option<Value> {
        (record["isSidechain"] == true).then(|| {
            let mut own = record.clone();
            own["isSidechain"] = Value::Bool(false);
            own
        })
    }

    /// A slash command is recorded as the tags of the command it ran.
    fn typed_text(&self, text: &str) -> Option<String> {
        crate::receipt::slash_command(text)
    }

    fn prompt_preamble(&self, record: &Value, texts: &[String]) -> usize {
        // Claude Desktop 2.1.299 prepends linked-session notifications as separate
        // text blocks to a human prompt. Keep exact matching for the remaining
        // prompt, and do not treat quoted text or an automatic event as a receipt.
        let human_desktop = record["origin"]["kind"] == "human"
            && record["turnOrigin"] == "human"
            && record["entrypoint"] == "claude-desktop";
        if human_desktop {
            texts
                .iter()
                .take_while(|text| {
                    let text = text.trim();
                    text.starts_with("<system-reminder>\n")
                        && text.ends_with("\n</system-reminder>")
                })
                .count()
        } else {
            0
        }
    }

    fn questions(&self, bytes: &[u8], session: &str) -> crate::questions::Snapshot {
        crate::claude_cards::snapshot(bytes, session)
    }

    fn child_sidechain(&self) -> bool {
        true
    }

    fn image(&self, block: &Value, _attachment_home: Option<&Path>) -> Option<Vec<u8>> {
        crate::inline_image::claude(block)
    }

    fn cards(&self) -> bool {
        true
    }

    /// A model fallback notice.
    fn other_block(&self, kind: &str, block: &Value) -> Option<String> {
        (kind == "fallback").then(|| crate::claude_cards::fallback(block))
    }

    /// A user's text with reminders stripped, pasted content unwrapped and
    /// command wrappers hidden; the assistant's with reminders stripped.
    fn text(&self, role: Role, raw: &str) -> String {
        if role == Role::User {
            user_text(raw)
        } else {
            strip_hidden_blocks(raw)
        }
    }
    fn title(&self, record: &Value) -> Option<(String, bool)> {
        title_record(record)
    }
    fn usage(
        &self,
        tracker: &mut crate::usage::Tracker,
        offset: u64,
        record: &Value,
    ) -> Option<Message> {
        tracker.claude(offset, record)
    }
    fn queued_text(&self, record: &Value) -> Option<String> {
        queued_text(record)
    }
}

/// The transcript viewer: the engine over the Claude grammar and hooks.
pub fn viewer(discovered: &Discovered) -> JsonlViewer {
    JsonlViewer::open(discovered, records(), &HOOKS)
}

/// A prompt submitted while a turn is running is not written as a `user`
/// record. Claude Code first persists it in its prompt queue
/// (`queue-operation` / `enqueue`: the provider accepted it, like a Codex
/// queue item) and then delivers it into the running turn as a
/// `queued_command` attachment. Both carry the exact prompt. Task
/// notifications, messages from peers, other command modes, sidechains and
/// other queue operations are not the user's submission.
pub(crate) fn queued_text(record: &Value) -> Option<String> {
    match record["type"].as_str()? {
        "queue-operation" if record["operation"] == "enqueue" => {
            record["content"].as_str().map(str::to_owned)
        }
        "attachment" if record["isSidechain"] != true => {
            let attachment = &record["attachment"];
            if attachment["type"] != "queued_command"
                || attachment["commandMode"] != "prompt"
                || attachment["origin"]["kind"]
                    .as_str()
                    .is_some_and(|kind| kind != "human")
            {
                return None;
            }
            match &attachment["prompt"] {
                Value::String(text) => Some(text.clone()),
                Value::Array(parts) => Some(
                    parts
                        .iter()
                        .filter(|p| p["type"] == "text")
                        .filter_map(|p| p["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
                _ => None,
            }
        }
        _ => None,
    }
}

pub(crate) const MAX_FILES: usize = 10_000;

#[path = "claude_sessions.rs"]
mod sessions;
pub use sessions::apply_desktop_relationships;

/// The heads a provider's scans have read, kept between rescans.
#[derive(Default)]
pub struct Heads(HeadCache<Head>);

pub fn scan(home: &Path, heads: &mut Heads) -> Vec<Discovered> {
    let found = discover(home, &mut heads.0, None);
    heads.0.finish();
    newest(found)
}

pub(crate) fn newest(found: Vec<Discovered>) -> Vec<Discovered> {
    let mut by_id: HashMap<String, Discovered> = HashMap::new();
    for row in found {
        if by_id
            .get(&row.id)
            .is_none_or(|old| (row.modified, &row.path) > (old.modified, &old.path))
        {
            by_id.insert(row.id.clone(), row);
        }
    }
    by_id.into_values().collect()
}

pub(crate) fn retain_heads(heads: &mut Heads, paths: &std::collections::HashSet<PathBuf>) {
    heads.0.retain(paths);
}

pub(crate) fn scan_paths(home: &Path, heads: &mut Heads, paths: &[PathBuf]) -> Vec<Discovered> {
    discover(home, &mut heads.0, Some(paths))
}

fn discover(
    home: &Path,
    heads: &mut HeadCache<Head>,
    paths: Option<&[PathBuf]>,
) -> Vec<Discovered> {
    let projects = home.join("projects");
    let dirs: HashSet<PathBuf> = match paths {
        None => std::fs::read_dir(&projects)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect(),
        Some(paths) => paths
            .iter()
            .flat_map(|path| {
                if projects.starts_with(path) {
                    std::fs::read_dir(&projects)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                        .map(|e| e.path())
                        .collect::<Vec<_>>()
                } else {
                    path.strip_prefix(&projects)
                        .ok()
                        .and_then(|p| p.components().next())
                        .map(|part| vec![projects.join(part)])
                        .unwrap_or_default()
                }
            })
            .collect(),
    };
    let mut found = Vec::new();
    for dir in dirs {
        let archived = load_index(&dir.join("sessions-index.json"));
        let mut candidates = Vec::new();
        match paths {
            None => collect_candidates(&dir, &dir, &mut candidates),
            Some(paths) => {
                for path in paths {
                    if dir.starts_with(path) {
                        collect_candidates(&dir, &dir, &mut candidates);
                        break;
                    }
                    if path.starts_with(&dir) {
                        collect_candidates(&dir, path, &mut candidates);
                    }
                }
            }
        }
        candidates.sort();
        candidates.dedup();
        for (path, id, parent_id) in candidates {
            if paths.is_some_and(|paths| !paths.iter().any(|changed| path.starts_with(changed))) {
                continue;
            }
            if found.len() >= MAX_FILES {
                break;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            let modified = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            let head = heads.get(&path, modified, meta.len(), Head::read);
            let title = head
                .title
                .clone()
                .or(head.first_prompt.clone())
                .unwrap_or_else(|| format!("session {}", &id[..8]));
            let archived = archived.contains(&id) || head.archived;
            found.push(Discovered {
                id,
                provider: crate::claude::PROVIDER,
                modified,
                size: meta.len(),
                archived,
                hidden: head.sidechain || parent_id.is_some(),
                relation: if parent_id.is_some() { "subagent" } else { "" },
                parent_id,
                custom_title: head.custom_title && head.title.is_some(),
                meta: SessionMeta {
                    title,
                    cwd: head.cwd.clone().unwrap_or_default(),
                    updated_unix: 0,
                    archived,
                    state: SessionState::Idle,
                },
                entrypoint: head.entrypoint.clone(),
                launch: crate::launch::claude(head.entrypoint.as_deref()),
                muster_archivable: false,
                path,
            });
        }
    }
    found
}

/// A changed file is inspected directly; a created/moved directory is walked
/// only through the provider's project/session/subagents layout.
fn collect_candidates(
    project: &Path,
    path: &Path,
    out: &mut Vec<(PathBuf, String, Option<String>)>,
) {
    if out.len() >= MAX_FILES {
        return;
    }
    let Ok(relative) = path.strip_prefix(project) else {
        return;
    };
    let parts: Vec<_> = relative.iter().filter_map(|p| p.to_str()).collect();
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() {
        let allowed = parts.is_empty()
            || (parts.len() == 1 && is_uuid(parts[0]))
            || (parts.len() == 2 && is_uuid(parts[0]) && parts[1] == "subagents");
        if allowed {
            for entry in std::fs::read_dir(path)
                .into_iter()
                .flatten()
                .flatten()
                .take(MAX_FILES)
            {
                collect_candidates(project, &entry.path(), out);
            }
        }
    } else if meta.is_file() && path.extension().is_some_and(|s| s == "jsonl") {
        if parts.len() == 1 {
            if let Some(id) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| is_uuid(s))
            {
                out.push((path.to_owned(), id.to_ascii_lowercase(), None));
            }
        } else if parts.len() == 3 && is_uuid(parts[0]) && parts[1] == "subagents" {
            if let Some(agent) = parts[2]
                .strip_prefix("agent-")
                .and_then(|s| s.strip_suffix(".jsonl"))
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 128
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                })
            {
                let parent = parts[0].to_ascii_lowercase();
                out.push((
                    path.to_owned(),
                    format!("claude-subagent:{parent}:{agent}"),
                    Some(parent),
                ));
            }
        }
    }
}

/// Claude.app records every Code conversation it can show under
/// `claude-code-sessions/<org>/<user>/<id>.json`, naming the Claude Code
/// session it drives as `cliSessionId`.
pub fn desktop_registry() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Claude/claude-code-sessions"))
    }
    #[cfg(not(windows))]
    {
        std::env::home_dir()
            .map(|home| home.join("Library/Application Support/Claude/claude-code-sessions"))
    }
}

/// A registry file's modification time and size, and the session it drives
/// with its archived flag.
type ArchiveEntry = (std::time::SystemTime, u64, Option<(String, bool)>);

static ARCHIVE_CACHE: std::sync::LazyLock<std::sync::Mutex<HashMap<PathBuf, ArchiveEntry>>> =
    std::sync::LazyLock::new(Default::default);

/// The Claude Code sessions Claude.app has archived: every desktop
/// conversation in the registry that drives them is archived, so the app
/// lists none of them (its Recents skip archived conversations). A file is
/// parsed again only when it changes; bounded like
/// [`desktop_registry_knows`], at most 4 MiB a file.
pub fn desktop_archived(root: &Path) -> HashSet<String> {
    desktop_sessions(root).1
}

/// Every Claude Code session a Claude.app conversation drives, and the ones
/// [`desktop_archived`] reports, from one cached pass over the registry.
pub fn desktop_sessions(root: &Path) -> (HashSet<String>, HashSet<String>) {
    let mut cache = ARCHIVE_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut present = HashSet::new();
    let mut entries = Vec::new();
    let mut seen = 0usize;
    let users = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|org| {
            std::fs::read_dir(org.path())
                .into_iter()
                .flatten()
                .flatten()
        });
    'files: for user in users {
        for file in std::fs::read_dir(user.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            seen += 1;
            if seen > MAX_FILES {
                break 'files;
            }
            let path = file.path();
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if path.extension().is_none_or(|e| e != "json")
                || !meta.is_file()
                || meta.len() > 4 << 20
            {
                continue;
            }
            let stamp = (
                meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH),
                meta.len(),
            );
            let entry = match cache.get(&path) {
                Some((modified, len, entry)) if (*modified, *len) == stamp => entry.clone(),
                _ => {
                    let entry = std::fs::read(&path)
                        .ok()
                        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                        .and_then(|v| {
                            let id = v["cliSessionId"].as_str().filter(|id| is_uuid(id))?;
                            Some((
                                id.to_ascii_lowercase(),
                                v["isArchived"].as_bool().unwrap_or(false),
                            ))
                        });
                    cache.insert(path.clone(), (stamp.0, stamp.1, entry.clone()));
                    entry
                }
            };
            entries.extend(entry);
            present.insert(path);
        }
    }
    cache.retain(|path, _| present.contains(path));
    let known = entries.iter().map(|(id, _)| id.clone()).collect();
    (known, archived_sessions(entries))
}

/// Sessions every one of whose conversations is archived.
fn archived_sessions(entries: impl IntoIterator<Item = (String, bool)>) -> HashSet<String> {
    let mut all: HashMap<String, bool> = HashMap::new();
    for (id, archived) in entries {
        *all.entry(id).or_insert(true) &= archived;
    }
    all.into_iter()
        .filter_map(|(id, archived)| archived.then_some(id))
        .collect()
}

/// Whether any desktop conversation in the registry drives `session`.
/// Bounded: two directory levels, at most 10,000 files of at most 1 MiB.
pub fn desktop_registry_knows(root: &Path, session: &str) -> bool {
    let mut seen = 0usize;
    let Ok(orgs) = std::fs::read_dir(root) else {
        return false;
    };
    for org in orgs.flatten() {
        let Ok(users) = std::fs::read_dir(org.path()) else {
            continue;
        };
        for user in users.flatten() {
            let Ok(files) = std::fs::read_dir(user.path()) else {
                continue;
            };
            for file in files.flatten() {
                seen += 1;
                if seen > MAX_FILES {
                    return false;
                }
                let path = file.path();
                if path.extension().is_none_or(|e| e != "json")
                    || std::fs::metadata(&path).map_or(true, |m| !m.is_file() || m.len() > 1 << 20)
                {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&path) else {
                    continue;
                };
                if serde_json::from_slice::<Value>(&bytes).is_ok_and(|v| {
                    v["cliSessionId"]
                        .as_str()
                        .is_some_and(|id| id.eq_ignore_ascii_case(session))
                }) {
                    return true;
                }
            }
        }
    }
    false
}

/// Inverse of the desktop-to-CLI surface identity. A complete registry scan
/// must identify exactly one active desktop entry, never the first title match.
pub fn desktop_navigation_id(root: &Path, session: &str) -> Option<String> {
    crate::claude_identity::desktop_for_cli(root, session)
}

/// The desktop's current navigation title and its uniqueness, not the title
/// retained by an older transcript. A complete registry read is required:
/// partial evidence cannot establish that no other visible conversation has
/// the same title. Ambiguous desktop mappings fall back to the conservative
/// transcript lookup at the caller; the opened session ID is always verified.
/// A conversation no CLI session drives still shows its title in the
/// sidebar, so it counts against uniqueness without being a candidate; an
/// untitled one can collide with no title.
pub fn desktop_navigation_title(root: &Path, session: &str) -> Option<(String, bool)> {
    let entries = navigation_entries(root, false)?;
    let mut matching = entries
        .iter()
        .filter(|e| !e.archived && !e.title.trim().is_empty() && e.cli.as_deref() == Some(session));
    let first = matching.next()?;
    if matching.any(|e| e.title != first.title) {
        return None;
    }
    let unique = entries
        .iter()
        .all(|e| e.archived || e.title != first.title || e.cli.as_deref() == Some(session));
    Some((first.title.clone(), unique))
}

struct NavigationEntry {
    account: PathBuf,
    desktop: String,
    cli: Option<String>,
    title: String,
    archived: bool,
    parent: Option<String>,
    fork: bool,
}

/// Only one live child and parent record in the same account can name a
/// disclosure. An unregistered conversation still counts as a title collision.
pub fn desktop_nested_session(root: &Path, session: &str) -> Option<NestedSession> {
    let entries = navigation_entries(root, true)?;
    let mut children = entries.iter().filter(|e| e.cli.as_deref() == Some(session));
    let child = children.next()?;
    if children.next().is_some() {
        return None;
    }
    let parent_id = child.parent.as_deref()?;
    let mut parents = entries
        .iter()
        .filter(|e| e.desktop == parent_id && e.account == child.account);
    let parent = parents.next()?;
    let parent_cli = parent.cli.as_ref()?;
    if parents.next().is_some() || parent_cli == session {
        return None;
    }
    for row in [child, parent] {
        if row.archived
            || row.title.trim().is_empty()
            || entries.iter().any(|other| {
                !std::ptr::eq(row, other)
                    && (other.desktop == row.desktop
                        || other.cli == row.cli
                        || (!other.archived && other.title == row.title))
            })
        {
            return None;
        }
    }
    let from = if child.fork {
        "Forked from"
    } else {
        "Started by Claude from"
    };
    Some(NestedSession {
        child: session.to_owned(),
        parent: parent_cli.clone(),
        child_desktop: child.desktop.clone(),
        parent_desktop: parent.desktop.clone(),
        child_title: child.title.clone(),
        parent_title: parent.title.clone(),
        provenance: format!("{from} {}", parent.title),
    })
}

fn navigation_entries(root: &Path, require_identity: bool) -> Option<Vec<NavigationEntry>> {
    let mut entries = Vec::new();
    let mut seen = 0;
    for org in std::fs::read_dir(root).ok()? {
        let org = org.ok()?;
        if !org.file_type().ok()?.is_dir() {
            continue;
        }
        for user in std::fs::read_dir(org.path()).ok()? {
            let user = user.ok()?;
            if !user.file_type().ok()?.is_dir() {
                continue;
            }
            for file in std::fs::read_dir(user.path()).ok()? {
                let path = file.ok()?.path();
                if path.extension().is_none_or(|e| e != "json") {
                    continue;
                }
                // scheduled-tasks.json is shared metadata, not a sidebar
                // conversation. Desktop session files use local_<uuid> or
                // the older bare UUID, like the surface resolver.
                let stem = path.file_stem()?.to_str()?;
                if !is_uuid(stem.strip_prefix("local_").unwrap_or(stem)) {
                    continue;
                }
                seen += 1;
                let meta = std::fs::metadata(&path).ok()?;
                if seen > MAX_FILES || !meta.is_file() || meta.len() > 4 << 20 {
                    return None;
                }
                let v: Value = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
                if require_identity
                    && (v["sessionId"].as_str() != Some(stem)
                        || (!v["isArchived"].is_null() && !v["isArchived"].is_boolean())
                        || (!v["cliSessionId"].is_null()
                            && !v["cliSessionId"].as_str().is_some_and(is_uuid))
                        || (!v["title"].is_null() && !v["title"].is_string()))
                {
                    return None;
                }
                entries.push(NavigationEntry {
                    account: user.path(),
                    desktop: stem.to_owned(),
                    cli: v["cliSessionId"]
                        .as_str()
                        .filter(|id| is_uuid(id))
                        .map(str::to_ascii_lowercase),
                    title: v["title"].as_str().unwrap_or_default().to_owned(),
                    archived: v["isArchived"].as_bool().unwrap_or(false),
                    parent: v["spawnedFrom"]["sessionId"].as_str().map(str::to_owned),
                    fork: v["spawnedFrom"]["userFork"] == true,
                });
            }
        }
    }
    Some(entries)
}

/// Claude.app is the only input channel for a Claude Code session. A
/// transcript written by the command line (`cli`, `sdk-cli`, e.g. `claude -p`)
/// that no desktop conversation drives has no desktop surface, so it cannot
/// be controlled; never look for it by title in the app's sidebar. Desktop
/// transcripts, and transcripts that record no client, are left to the
/// desktop lookup as before.
pub fn desktop_input(
    session: &str,
    entrypoint: Option<&str>,
    registered: impl FnOnce() -> bool,
) -> Result<(), crate::Error> {
    match entrypoint {
        Some(client) if client != "claude-desktop" && !registered() => {
            Err(crate::Error::Unavailable(format!(
                "Claude Code session {} was started from the command line ({client}), not in Claude.app, and no Claude.app conversation drives it. Muster types only into conversations open in a desktop app, so this session cannot be controlled; nothing was sent.",
                &session[..8.min(session.len())]
            )))
        }
        _ => Ok(()),
    }
}

fn load_index(path: &Path) -> HashSet<String> {
    let mut out = HashSet::new();
    let Ok(meta) = std::fs::metadata(path) else {
        return out;
    };
    if !meta.is_file() || meta.len() > 16 * 1024 * 1024 {
        return out;
    }
    let Ok(text) = std::fs::read(path) else {
        return out;
    };
    let Ok(value) = serde_json::from_slice::<Value>(&text) else {
        return out;
    };
    let Some(entries) = value["entries"].as_array() else {
        return out;
    };
    for entry in entries {
        let archived = entry["archived"].as_bool().unwrap_or(false)
            || entry["isArchived"].as_bool().unwrap_or(false);
        if !archived {
            continue;
        }
        if let Some(id) = entry["sessionId"].as_str()
            && is_uuid(id)
        {
            out.insert(id.to_ascii_lowercase());
        }
    }
    out
}

/// A title record's text, and whether the user gave it (`custom-title`).
/// Claude Desktop shows a user's name over generated titles.
fn title_record(record: &Value) -> Option<(String, bool)> {
    let (key, custom) = match record["type"].as_str()? {
        "custom-title" => ("customTitle", true),
        "ai-title" => ("aiTitle", false),
        "summary" => ("summary", false),
        _ => return None,
    };
    record[key]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| (title_from(t), custom))
}

/// How far back from the end a changed transcript is searched for a rename.
const TITLE_TAIL: u64 = 1 << 20;

/// The title a changed transcript should list, given what was known before
/// (`prior`: the previous scan's or a viewer's title, else the file head's).
/// A rename near the end wins; a generated title never replaces a user's.
/// Title records leave the tail window as the conversation grows, so a
/// window without one keeps the prior title rather than the head's.
pub fn refreshed_title(path: &Path, prior: (String, bool)) -> (String, bool) {
    let last = |custom_only: bool| {
        crate::recency::last_record_within(path, TITLE_TAIL, |record| {
            title_record(record).filter(|(_, custom)| *custom || !custom_only)
        })
        .ok()
        .flatten()
    };
    match last(true).or_else(|| if prior.1 { None } else { last(false) }) {
        Some((title, custom)) => (title, custom || prior.1),
        None => prior,
    }
}

#[derive(Clone, Default)]
struct Head {
    cwd: Option<PathBuf>,
    title: Option<String>,
    custom_title: bool,
    first_prompt: Option<String>,
    sidechain: bool,
    archived: bool,
    entrypoint: Option<String>,
}

impl Head {
    fn read(path: &Path) -> Self {
        let mut head = Head::default();
        for record in head_records(path, 128) {
            if head.cwd.is_none()
                && let Some(cwd) = record["cwd"].as_str()
            {
                head.cwd = Some(PathBuf::from(cwd));
            }
            if record["isSidechain"].as_bool() == Some(true) {
                head.sidechain = true;
            }
            if head.entrypoint.is_none()
                && let Some(entrypoint) = record["entrypoint"].as_str()
            {
                head.entrypoint = Some(entrypoint.to_owned());
            }
            if record["archived"].as_bool() == Some(true)
                || record["isArchived"].as_bool() == Some(true)
            {
                head.archived = true;
            }
            let kind = record["type"].as_str().unwrap_or("");
            if let Some((title, custom)) = title_record(&record)
                && (custom || head.title.is_none())
            {
                head.title = Some(title);
                head.custom_title |= custom;
            }
            if head.first_prompt.is_none()
                && kind == "user"
                && record["isMeta"].as_bool() != Some(true)
            {
                for text in text_blocks(&record["message"]["content"]) {
                    let text = user_text(&text);
                    if !text.trim().is_empty() {
                        head.first_prompt = Some(title_from(&text));
                        break;
                    }
                }
            }
        }
        head
    }
}

fn text_blocks(content: &Value) -> Vec<String> {
    match content {
        Value::String(s) => vec![s.clone()],
        Value::Array(items) => items
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

/// What a user record shows: reminder blocks stripped; text Claude Desktop
/// sent as pasted content unwrapped; slash-command wrappers
/// (`<command-name>`, `<local-command-stdout>`…) hidden. Empty = not a
/// prompt the user typed or pasted.
pub(crate) fn user_text(text: &str) -> String {
    let text = unwrap_pasted(&strip_hidden_blocks(text));
    if is_wrapper(&text) {
        String::new()
    } else {
        text
    }
}

/// Claude Desktop sends pasted text as `<pasted_content id="…">…` closed by
/// `</pasted_content>` (newer builds repeat the id there). The user pasted
/// it, so the reader sees the text without the tags.
fn unwrap_pasted(text: &str) -> String {
    const OPEN: &str = "<pasted_content";
    const CLOSE: &str = "</pasted_content";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(OPEN) {
        let tag = &rest[start + OPEN.len()..];
        let Some(end) = tag
            .find('>')
            .filter(|_| tag.starts_with(['>', ' ', '\t', '\n']))
        else {
            out.push_str(&rest[..start + OPEN.len()]);
            rest = tag;
            continue;
        };
        out.push_str(&rest[..start]);
        let body = &tag[end + 1..];
        let (pasted, after) = match body.find(CLOSE) {
            Some(close) => {
                let tail = &body[close..];
                (
                    &body[..close],
                    tail.find('>').map_or("", |i| &tail[i + 1..]),
                )
            }
            None => (body, ""),
        };
        out.push_str(pasted.trim_matches(['\r', '\n']));
        rest = after;
    }
    out.push_str(rest);
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewer::Viewer as _;
    use std::io::Write;

    /// Claude.app lists a session while any conversation driving it is not
    /// archived; a file that changes is read again.
    #[test]
    fn sessions_archived_in_the_desktop_registry() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("org").join("user");
        std::fs::create_dir_all(&user).unwrap();
        let hidden = "11111111-1111-4111-8111-111111111111";
        let shown = "22222222-2222-4222-8222-222222222222";
        let write = |name: &str, id: &str, archived: bool| {
            std::fs::write(
                user.join(name),
                format!(
                    r#"{{"cliSessionId":"{}","isArchived":{archived}}}"#,
                    id.to_uppercase()
                ),
            )
            .unwrap()
        };
        write("local_a.json", hidden, true);
        write("local_b.json", shown, true);
        write("local_c.json", shown, false);
        std::fs::write(user.join("notes.txt"), "not json").unwrap();
        assert_eq!(
            desktop_archived(dir.path()),
            HashSet::from([hidden.to_string()])
        );
        write("local_a.json", hidden, false);
        assert!(desktop_archived(dir.path()).is_empty());
        assert!(desktop_archived(&dir.path().join("missing")).is_empty());
    }

    #[test]
    fn command_line_sessions_without_a_desktop_conversation_cannot_be_controlled() {
        let dir = tempfile::tempdir().unwrap();
        let cli = "c86f6c98-b9c2-4d8c-9c4f-7291c03453c0";
        let user = dir.path().join("org").join("user");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(
            user.join("local_404ab842-58db-4bc7-a64e-81916f114fc0.json"),
            r#"{"cliSessionId":"93CE5C70-7289-48fd-8d80-26ff3e14cfbb"}"#,
        )
        .unwrap();
        let knows = |id: &str| desktop_registry_knows(dir.path(), id);
        assert!(knows("93ce5c70-7289-48fd-8d80-26ff3e14cfbb"));
        assert!(!knows(cli));
        for client in ["sdk-cli", "cli"] {
            let error = desktop_input(cli, Some(client), || knows(cli)).unwrap_err();
            assert!(
                matches!(&error, crate::Error::Unavailable(m) if m.contains("nothing was sent")),
                "{error}"
            );
        }
        // Desktop transcripts, unrecorded clients and registered sessions
        // keep the desktop lookup.
        assert!(desktop_input(cli, Some("claude-desktop"), || false).is_ok());
        assert!(desktop_input(cli, None, || false).is_ok());
        assert!(desktop_input(cli, Some("sdk-cli"), || true).is_ok());
    }

    #[test]
    fn scans_titles_archives_and_parses_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let project = home.join("projects/-Users-x-repo");
        std::fs::create_dir_all(&project).unwrap();
        let id = "a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d";
        let other = "b1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d";
        std::fs::write(
            project.join("sessions-index.json"),
            format!(r#"{{"version":1,"entries":[{{"sessionId":"{other}","isArchived":true}}]}}"#),
        )
        .unwrap();
        std::fs::write(project.join(format!("{other}.jsonl")), "{\"type\":\"user\",\"cwd\":\"/x\",\"message\":{\"role\":\"user\",\"content\":\"old\"}}\n").unwrap();
        let path = project.join(format!("{id}.jsonl"));
        let mut f = std::fs::File::create(&path).unwrap();
        writeln!(
            f,
            r#"{{"type":"custom-title","sessionId":"{id}","customTitle":"Muster migration"}}"#
        )
        .unwrap();
        writeln!(f, r#"{{"type":"user","uuid":"u1","cwd":"/repo","timestamp":"2026-08-26T10:00:00Z","message":{{"role":"user","content":"hello <system-reminder>secret</system-reminder>"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"user","uuid":"u1b","isMeta":true,"message":{{"role":"user","content":"meta"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"user","uuid":"u1c","message":{{"role":"user","content":"<command-name>/clear</command-name>"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"assistant","uuid":"a1","timestamp":"2026-08-26T10:00:01Z","message":{{"role":"assistant","stop_reason":"tool_use","content":[{{"type":"thinking","thinking":"hmm"}},{{"type":"tool_use","id":"tool-1","name":"Read","input":{{"file_path":"/repo/a"}}}}]}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"user","uuid":"u2","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"tool-1","content":"contents"}}]}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"user","uuid":"side","isSidechain":true,"message":{{"role":"user","content":"hidden"}}}}"#).unwrap();

        let found = scan(home, &mut Heads::default());
        assert_eq!(found.len(), 2);
        let main = found.iter().find(|d| d.id == id).unwrap();
        assert_eq!(main.meta.title, "Muster migration");
        assert_eq!(main.meta.cwd, PathBuf::from("/repo"));
        assert!(!main.archived);
        assert!(found.iter().find(|d| d.id == other).unwrap().archived);

        let mut viewer = viewer(main);
        let polled = viewer.poll().unwrap();
        let texts: Vec<_> = polled.messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(polled.messages[1].phase, "reasoning");
        assert_eq!(polled.messages[2].to_proto().tool_call_id, "tool-1");
        assert_eq!(polled.messages[3].to_proto().tool_call_id, "tool-1");
        assert_eq!(
            texts,
            vec![
                "hello",
                "hmm",
                "Read {\"file_path\":\"/repo/a\"}",
                "Read: contents"
            ]
        );
        assert!(polled.messages[2].id.ends_with(":1"));
        assert_eq!(viewer.state(), SessionState::Running);

        writeln!(f, r#"{{"type":"assistant","uuid":"a2","message":{{"role":"assistant","stop_reason":"end_turn","content":[{{"type":"text","text":"done"}}]}}}}"#).unwrap();
        let polled = viewer.poll().unwrap();
        assert_eq!(polled.messages.len(), 2);
        assert_eq!(
            polled.messages[1].kind,
            crate::model::MessageKind::TurnSummary
        );
        assert_eq!(polled.messages[0].text, "done");
        assert_eq!(polled.messages[0].phase, "final_answer");
        assert_eq!(viewer.state(), SessionState::Idle);
    }

    #[test]
    fn pasted_content_from_claude_desktop_is_the_users_prompt() {
        assert_eq!(
            user_text(
                "\n\n<pasted_content id=\"fe42\">\n请分析 Muster 多次发送失败。\n\n<b>keep</b>\n</pasted_content id=\"fe42\">\n"
            ),
            "请分析 Muster 多次发送失败。\n\n<b>keep</b>"
        );
        assert_eq!(
            user_text(
                "see <pasted_content>a</pasted_content> and <pasted_content id=\"x\">b</pasted_content>"
            ),
            "see a and b"
        );
        assert_eq!(
            user_text("<pasted_content id=\"x\">unterminated"),
            "unterminated"
        );
        assert_eq!(user_text("<pasted_contents>x"), "");
        assert_eq!(user_text("<command-name>/clear</command-name>"), "");
        assert_eq!(user_text("<system-reminder>r</system-reminder>"), "");

        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("projects/-Volumes-repo");
        std::fs::create_dir_all(&project).unwrap();
        let id = "c1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d";
        let mut f = std::fs::File::create(project.join(format!("{id}.jsonl"))).unwrap();
        writeln!(f, r#"{{"type":"user","uuid":"u1","cwd":"/repo","origin":{{"kind":"human"}},"entrypoint":"claude-desktop","message":{{"role":"user","content":"\n\n<pasted_content id=\"fe42\">\nAnalyze the failures.\n</pasted_content id=\"fe42\">\n"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"assistant","uuid":"a1","message":{{"role":"assistant","stop_reason":"tool_use","content":[{{"type":"text","text":"Reading the logs."}}]}}}}"#).unwrap();
        let found = scan(dir.path(), &mut Heads::default());
        let session = found.iter().find(|d| d.id == id).unwrap();
        assert_eq!(session.meta.title, "Analyze the failures.");
        let mut viewer = viewer(session);
        let polled = viewer.poll().unwrap();
        assert_eq!(polled.messages[0].role, Role::User);
        assert_eq!(polled.messages[0].text, "Analyze the failures.");
        assert!(polled.messages[1].phase.is_empty());
        assert_eq!(viewer.state(), SessionState::Running);
    }
}

#[cfg(test)]
mod navigation_identity_tests {
    use super::*;
    const CLI: &str = "11111111-1111-4111-8111-111111111111";
    const DESKTOP: &str = "local_22222222-2222-4222-8222-222222222222";

    #[test]
    fn inverse_mapping_is_unique_live_and_distinct_from_cli_identity() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("org/user");
        std::fs::create_dir_all(&user).unwrap();
        let file = user.join(format!("{DESKTOP}.json"));
        let write = |id: &str, archived: bool| {
            std::fs::write(
                &file,
                serde_json::json!({"sessionId":DESKTOP,"cliSessionId":id,"isArchived":archived})
                    .to_string(),
            )
            .unwrap()
        };
        write(CLI, false);
        std::fs::write(user.join("scheduled-tasks.json"), "unrelated metadata").unwrap();
        assert_eq!(
            desktop_navigation_id(dir.path(), CLI).as_deref(),
            Some(DESKTOP)
        );
        assert_eq!(desktop_navigation_id(dir.path(), DESKTOP), None);
        assert_eq!(desktop_navigation_id(dir.path(), "last"), None);
        write(CLI, true);
        assert_eq!(desktop_navigation_id(dir.path(), CLI), None);
        write("33333333-3333-4333-8333-333333333333", false);
        assert_eq!(desktop_navigation_id(dir.path(), CLI), None);
        write(CLI, false);
        let other = dir.path().join("org/other-user");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::copy(&file, other.join(format!("{DESKTOP}.json"))).unwrap();
        assert_eq!(desktop_navigation_id(dir.path(), CLI), None);
    }

    #[test]
    fn nested_navigation_needs_unique_same_account_relationship_and_titles() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("org/user");
        let other = dir.path().join("org/other");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let parent = "local_00000000-0000-4000-8000-000000000001";
        let child = "local_00000000-0000-4000-8000-000000000002";
        let parent_cli = &parent[6..];
        let child_cli = &child[6..];
        let file = |account: &Path, id: &str| account.join(format!("{id}.json"));
        let write = |account: &Path, id: &str, value: Value| {
            std::fs::write(file(account, id), value.to_string()).unwrap()
        };
        write(
            &user,
            child,
            serde_json::json!({"sessionId":child,"cliSessionId":child_cli,"title":"Child","spawnedFrom":{"sessionId":parent}}),
        );
        let record =
            serde_json::json!({"sessionId":parent,"cliSessionId":parent_cli,"title":"Parent"});
        write(&other, parent, record.clone());
        assert!(desktop_nested_session(dir.path(), child_cli).is_none());
        std::fs::rename(file(&other, parent), file(&user, parent)).unwrap();
        let bound = desktop_nested_session(dir.path(), child_cli).unwrap();
        assert_eq!(
            (bound.parent.as_str(), bound.provenance.as_str()),
            (parent_cli, "Started by Claude from Parent")
        );
        write(&other, parent, record);
        assert!(desktop_nested_session(dir.path(), child_cli).is_none());
        std::fs::remove_file(file(&other, parent)).unwrap();
        let extra = "local_00000000-0000-4000-8000-000000000003";
        write(
            &other,
            extra,
            serde_json::json!({"sessionId":child,"title":"Unrelated"}),
        );
        assert!(desktop_nested_session(dir.path(), child_cli).is_none());
        write(
            &other,
            extra,
            serde_json::json!({"sessionId":extra,"title":"Child"}),
        );
        assert!(desktop_nested_session(dir.path(), child_cli).is_none());
    }

    #[test]
    fn incomplete_or_malformed_registry_cannot_authorize_navigation() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("org/user");
        std::fs::create_dir_all(&user).unwrap();
        let file = user.join(format!("{DESKTOP}.json"));
        for value in [
            "{".into(),
            "{}".into(),
            serde_json::json!({"cliSessionId":CLI,"sessionId":"local_wrong"}).to_string(),
            " ".repeat((4 << 20) + 1),
        ] {
            std::fs::write(&file, value).unwrap();
            assert_eq!(desktop_navigation_id(dir.path(), CLI), None);
        }
        assert_eq!(
            desktop_navigation_id(&dir.path().join("missing"), CLI),
            None
        );
    }

    /// A desktop conversation no CLI session drives (observed 2026-10-31:
    /// one active entry without `cliSessionId`) is another sidebar row, not
    /// an unreadable registry: it must not hide every other session's
    /// desktop title and identity, yet its title still counts against
    /// uniqueness.
    #[test]
    fn a_conversation_without_a_cli_session_hides_no_other() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("org/user");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(
            user.join(format!("{DESKTOP}.json")),
            serde_json::json!({"sessionId":DESKTOP,"cliSessionId":CLI,"isArchived":false,
                "title":"DeepSeek harness 支持"})
            .to_string(),
        )
        .unwrap();
        let other = "local_44444444-4444-4444-8444-444444444444";
        let write_other = |value: serde_json::Value| {
            std::fs::write(user.join(format!("{other}.json")), value.to_string()).unwrap()
        };
        write_other(serde_json::json!({"sessionId":other,"isArchived":false,"title":"Handover"}));
        assert_eq!(
            desktop_navigation_id(dir.path(), CLI).as_deref(),
            Some(DESKTOP)
        );
        assert_eq!(
            desktop_navigation_title(dir.path(), CLI),
            Some(("DeepSeek harness 支持".into(), true))
        );
        // Its title is a sidebar row like any other.
        write_other(
            serde_json::json!({"sessionId":other,"isArchived":false,"title":"DeepSeek harness 支持"}),
        );
        assert_eq!(
            desktop_navigation_title(dir.path(), CLI),
            Some(("DeepSeek harness 支持".into(), false))
        );
        // An untitled conversation collides with no title.
        write_other(serde_json::json!({"sessionId":other,"isArchived":false}));
        assert_eq!(
            desktop_navigation_title(dir.path(), CLI),
            Some(("DeepSeek harness 支持".into(), true))
        );
        // A malformed entry still withholds the title: its own title is not
        // known, so no other title is proven unique.
        write_other(serde_json::json!(null));
        std::fs::write(user.join(format!("{other}.json")), "{").unwrap();
        assert_eq!(desktop_navigation_title(dir.path(), CLI), None);
        // It hides its own session and no other (ADR 0343 D13).
        assert_eq!(
            desktop_navigation_id(dir.path(), CLI).as_deref(),
            Some(DESKTOP)
        );
    }
}
