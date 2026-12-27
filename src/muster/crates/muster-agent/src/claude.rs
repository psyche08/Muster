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
        let mut roots: Vec<_> = homes(config)
            .map(|home| WatchRoot::tree(home.join("projects")))
            .collect();
        if let Some(root) = &config.claude_desktop {
            roots.push(WatchRoot::tree(root.clone()));
            if let Some(parent) = root.parent() {
                roots.push(WatchRoot::tree(parent.join("Local Storage/leveldb")));
            }
        }
        roots
    }

    fn sessions_changed(&self, config: &crate::AgentConfig, changes: &Changes) -> bool {
        homes(config).any(|home| changes.touches(&home.join("projects")))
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
        let mut changes = changes.clone();
        for path in changes.paths.clone() {
            if path.file_name().is_some_and(|n| n == "sessions-index.json") {
                if let Some(parent) = path.parent() {
                    changes.paths.insert(parent.to_owned());
                }
            }
        }
        for home in homes(config) {
            let paths = scoped_paths(&changes, &[home.join("projects")]);
            replace_paths(
                rows,
                PROVIDER,
                &paths,
                scan_paths(home, state.of::<Heads>(), &paths),
            );
        }
    }

    fn retain(&self, state: &mut ScanState, paths: &HashSet<PathBuf>) {
        retain_heads(state.of::<Heads>(), paths);
    }

    /// One row per session: the newest of its transcript files.
    fn listed(&self, _config: &crate::AgentConfig, rows: &mut Vec<Discovered>) {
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
            return Err(crate::Error::Unavailable(crate::display!(
                agent_errors::CLAUDE_SESSION_ARCHIVED,
                session = &session[..8.min(session.len())]
            )));
        }
        desktop_input(session, entrypoint, || {
            desktop_registry().is_some_and(|root| desktop_registry_knows(&root, session))
        })
    }

    /// Claude Desktop keeps its suggestion in memory only; a watched
    /// session gets one from a fork Muster never persists (ADR 0010).
    fn predicts(&self) -> bool {
        true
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
        // What End process needs of this worker (ADR 0008); whether
        // anything else holds the session is read by `observe_runtime`.
        let claude = crate::ClaudeWorker {
            interactive: registration.own_interactive(),
            idle_since: registration.idle_since(),
            quiet_children: registration.quiet_children,
            unheld: false,
        };
        // Claude's inline subagents share this verified worker, but not its
        // turn state: `AgentService::observe_runtime` reads theirs.
        observed.insert(
            registration.session,
            crate::RuntimeObservation {
                observed: std::time::Instant::now(),
                activity,
                process_state,
                start: registration.process.start,
                claude: Some(claude),
            },
        );
    }
}

/// The config folders whose transcripts are listed: this host's own, then
/// the one Orca starts its terminal agents with (ADR 0011), when it differs.
fn homes(config: &crate::AgentConfig) -> impl Iterator<Item = &PathBuf> {
    let own = config.claude_home.as_ref();
    own.into_iter().chain(
        config
            .orca_claude_home
            .as_ref()
            .filter(move |orca| Some(*orca) != own),
    )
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

    /// Claude Code closes a turn the person stopped, or a tool call they
    /// rejected without saying what to do instead, with a user text of its
    /// own: `[Request interrupted by user]` or `[Request interrupted by user
    /// for tool use]`. Nothing follows it in a subagent's transcript.
    fn child_interrupted(&self, record: &Value) -> bool {
        let marker = |text: &str| text.starts_with("[Request interrupted by user");
        let content = &record["message"]["content"];
        record["type"] == "user"
            && (content.as_str().is_some_and(marker)
                || content.as_array().is_some_and(|blocks| {
                    blocks.first().is_some_and(|b| {
                        b["type"] == "text" && b["text"].as_str().is_some_and(marker)
                    })
                }))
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

    fn image(
        &self,
        block: &Value,
        _attachment_home: Option<&Path>,
    ) -> Option<crate::model::Preview> {
        crate::inline_image::claude(block)
    }

    fn cards(&self) -> bool {
        true
    }

    /// A model fallback notice.
    fn other_block(&self, kind: &str, block: &Value) -> Option<String> {
        (kind == "fallback").then(|| crate::claude_cards::fallback(block))
    }

    /// A user's text with reminders stripped, pasted content unwrapped,
    /// the commands the person typed as typed and other wrappers hidden;
    /// the assistant's with reminders stripped.
    fn text(&self, role: Role, raw: &str) -> String {
        if role == Role::User {
            shown_user_text(raw)
        } else {
            strip_hidden_blocks(raw)
        }
    }

    /// A prompt absorbed into the running turn (the `queued_command`
    /// delivery, not the queue's acceptance), as the person's message.
    fn delivered_prompt(&self, record: &Value) -> Option<String> {
        if record["type"] != "attachment" {
            return None;
        }
        let text = user_text(&queued_text(record)?);
        (!text.trim().is_empty()).then_some(text)
    }

    fn command_output(&self, raw: &str) -> Option<(&'static str, String)> {
        command_output(raw)
    }

    fn notice(&self, record: &Value) -> Option<String> {
        system_notice(record)
    }
    fn app_reply(&self, record: &Value) -> Option<Option<String>> {
        synthetic_reply(record)
    }
    /// A local slash command's output Claude Code records as a `system`
    /// record instead of a user one.
    fn system_command(&self, record: &Value) -> Option<(&'static str, String)> {
        if record["type"] != "system" || record["subtype"] != "local_command" {
            return None;
        }
        let content = record["content"].as_str()?;
        command_output(content).or_else(|| {
            // Plain text is the output itself; tags without output show nothing.
            let text = strip_hidden_blocks(content);
            if tagged(&text).is_some() {
                return None;
            }
            let output = strip_ansi(text.trim_matches(['\r', '\n']));
            (!output.trim().is_empty()).then_some(("Command", output))
        })
    }
    /// The summary that continues a compacted conversation is no prompt.
    fn message_phase(&self, record: &Value) -> Option<&'static str> {
        (record["isCompactSummary"] == true).then_some("summary")
    }
    fn relocated<'a>(&self, record: &'a Value) -> Option<&'a str> {
        if record["type"] != "relocated" {
            return None;
        }
        record["relocatedCwd"].as_str()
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

/// Candidate roots for the first page. Do not descend into subagent
/// transcripts or parse message bodies to choose which files to read first.
pub(crate) fn project_roots(home: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(home.join("projects"))
        .into_iter()
        .flatten()
        .flatten()
        .take(MAX_FILES)
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .flat_map(|dir| {
            std::fs::read_dir(dir.path())
                .into_iter()
                .flatten()
                .flatten()
        })
        .take(MAX_FILES)
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|s| s == "jsonl")
                && path
                    .file_stem()
                    .and_then(|id| id.to_str())
                    .is_some_and(is_uuid)
        })
        .collect()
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
    let subagents = parts.len() >= 2 && is_uuid(parts[0]) && parts[1] == "subagents";
    // A workflow run keeps its agents one level further down:
    // `<session>/subagents/workflows/<run>/agent-*.jsonl` (its
    // `journal.jsonl` is the run's own log, not an agent).
    let run = |at: usize| {
        parts.get(2) == Some(&"workflows") && parts.get(at).is_some_and(|r| safe_name(r))
    };
    if meta.is_dir() {
        let allowed = parts.is_empty()
            || (parts.len() == 1 && is_uuid(parts[0]))
            || (subagents && parts.len() == 2)
            || (subagents && parts.len() == 3 && parts[2] == "workflows")
            || (subagents && parts.len() == 4 && run(3));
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
        } else if subagents && (parts.len() == 3 || (parts.len() == 5 && run(3))) {
            if let Some(agent) = parts[parts.len() - 1]
                .strip_prefix("agent-")
                .and_then(|s| s.strip_suffix(".jsonl"))
                .filter(|s| safe_name(s))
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

/// A name Claude Code gives an agent or a workflow run: a short ASCII
/// identifier, never a path.
fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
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
pub fn desktop_navigation_title(
    root: &Path,
    session: &str,
) -> Option<(String, bool, Option<String>)> {
    let entries = navigation_entries(root, false)?;
    let mut matching = entries
        .iter()
        .filter(|e| !e.archived && !e.title.trim().is_empty() && e.cli.as_deref() == Some(session));
    let first = matching.next()?;
    let single = matching.clone().next().is_none();
    if matching.any(|e| e.title != first.title) {
        return None;
    }
    let unique = entries
        .iter()
        .all(|e| e.archived || e.title != first.title || e.cli.as_deref() == Some(session));
    let workspace = if unique && single {
        first.workspace.clone()
    } else {
        None
    };
    Some((first.title.clone(), unique, workspace))
}

struct NavigationEntry {
    account: PathBuf,
    desktop: String,
    cli: Option<String>,
    title: String,
    workspace: Option<String>,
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
                    workspace: v["cwd"]
                        .as_str()
                        .filter(|_| v["sessionId"].as_str() == Some(stem))
                        .map(Path::new)
                        .filter(|path| path.is_absolute())
                        .and_then(Path::file_name)
                        .and_then(|name| name.to_str())
                        .filter(|name| !name.chars().any(char::is_control))
                        .map(str::to_owned),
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
            Err(crate::Error::Unavailable(crate::display!(
                agent_errors::CLAUDE_SESSION_FROM_COMMAND_LINE,
                session = &session[..8.min(session.len())],
                client = client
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
    // A title record must contain one of these literal types or an escaped
    // Unicode spelling. Avoid decoding every tool payload in every transcript.
    let mut generated = None;
    let custom = crate::recency::last_line_within(path, TITLE_TAIL, |line| {
        let contains = |needle: &[u8]| memchr::memmem::find(line, needle).is_some();
        if !contains(br#""custom-title""#)
            && !contains(br"\u")
            && (prior.1
                || generated.is_some()
                || (!contains(br#""ai-title""#) && !contains(br#""summary""#)))
        {
            return None;
        }
        let record: Value = serde_json::from_slice(line).ok()?;
        let title = title_record(&record)?;
        if title.1 {
            return Some(title);
        }
        if !prior.1 && generated.is_none() {
            generated = Some(title);
        }
        None
    });
    match custom {
        Ok(found) => found.or(generated).unwrap_or(prior),
        Err(_) => prior,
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

/// What a user record shows in the transcript: the prompt ([`user_text`]),
/// else the command the person typed when the record is only Claude Code's
/// tags for it: `! <command>` for a shell command (`<bash-input>`),
/// `/<name> <args>` for a slash command (`<command-name>`…). Every other
/// wrapper (task notifications, side-session and cross-session events,
/// scheduled tasks, reminders, a command's caveat) stays hidden.
pub(crate) fn shown_user_text(raw: &str) -> String {
    let text = user_text(raw);
    if !text.is_empty() {
        return text;
    }
    let tags = strip_hidden_blocks(raw);
    if let Some(command) = crate::receipt::slash_command(&tags) {
        return command;
    }
    match tagged(&tags).as_deref() {
        Some([("bash-input", command)]) if !command.trim().is_empty() => {
            format!("! {}", command.trim())
        }
        _ => String::new(),
    }
}

/// The output Claude Code records for a command the person ran: a shell
/// command's (`<bash-stdout>`, `<bash-stderr>`) or a local slash command's
/// (`<local-command-stdout>`, `<local-command-stderr>`), with terminal
/// styling removed. `None` for anything else, and for empty output.
pub(crate) fn command_output(raw: &str) -> Option<(&'static str, String)> {
    let tags = strip_hidden_blocks(raw);
    let parts = tagged(&tags)?;
    let all = |names: &[&str]| parts.iter().all(|(tag, _)| names.contains(tag));
    let tool = if all(&["bash-stdout", "bash-stderr"]) {
        "Bash"
    } else if all(&["local-command-stdout", "local-command-stderr"]) {
        "Command"
    } else {
        return None;
    };
    let output = parts
        .iter()
        .map(|(_, body)| strip_ansi(body.trim_matches(['\r', '\n'])))
        .filter(|body| !body.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    (!output.is_empty()).then_some((tool, output))
}

/// A text made only of tagged elements (`<tag>body</tag>`, whitespace
/// between them): each tag with its body, in order. `None` for anything
/// else, such as a tag followed by prose.
fn tagged(text: &str) -> Option<Vec<(&str, &str)>> {
    let mut rest = text.trim();
    let mut out = Vec::new();
    while !rest.is_empty() {
        let inner = rest.strip_prefix('<')?;
        let end = inner.find('>')?;
        let tag = &inner[..end];
        if tag.is_empty()
            || !tag
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return None;
        }
        let after = &inner[end + 1..];
        let close = format!("</{tag}>");
        let stop = after.find(close.as_str())?;
        out.push((tag, &after[..stop]));
        rest = after[stop + close.len()..].trim_start();
    }
    (!out.is_empty()).then_some(out)
}

/// Text without terminal control sequences (colors, cursor moves).
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.next_if_eq(&'[').is_some() {
            // Parameters, then one final byte in @..~.
            for c in chars.by_ref() {
                if ('\u{40}'..='\u{7e}').contains(&c) {
                    break;
                }
            }
        }
    }
    out
}

/// The notice a `system` record stands for, compactly: an API error and the
/// retry it caused, the errors of the hooks that ran when a turn stopped
/// (none: nothing to show), a refusal that made Claude Code retry with
/// another model, a compaction and its token counts, an informational
/// line. Transcripts name fields in camelCase; `--output-format
/// stream-json` frames name the same ones in snake_case (ADR 0008).
pub(crate) fn system_notice(record: &Value) -> Option<String> {
    if record["type"] != "system" {
        return None;
    }
    let line =
        |text: &str| crate::text::clip(&text.split_whitespace().collect::<Vec<_>>().join(" "), 300);
    let tokens = |n: u64| {
        if n >= 1000 {
            format!("{}k", (n + 500) / 1000)
        } else {
            n.to_string()
        }
    };
    match record["subtype"].as_str()? {
        "compact_boundary" => {
            let meta = if record["compact_metadata"].is_object() {
                &record["compact_metadata"]
            } else {
                &record["compactMetadata"]
            };
            let count = |snake: &str, camel: &str| meta[snake].as_u64().or(meta[camel].as_u64());
            let mut detail = Vec::new();
            if let Some(trigger) = meta["trigger"].as_str().map(line).filter(|s| !s.is_empty()) {
                detail.push(trigger);
            }
            match (
                count("pre_tokens", "preTokens"),
                count("post_tokens", "postTokens"),
            ) {
                (Some(pre), Some(post)) => {
                    detail.push(format!("{} → {} tokens", tokens(pre), tokens(post)))
                }
                (Some(pre), None) => detail.push(format!("{} tokens before", tokens(pre))),
                _ => {}
            }
            Some(if detail.is_empty() {
                "Context compacted".into()
            } else {
                format!("Context compacted ({})", detail.join(", "))
            })
        }
        // A stream-json retry notice: the attempt, the limit and the error
        // that caused it, which may be only an HTTP status.
        "api_retry" => {
            let head = match (record["attempt"].as_u64(), record["max_retries"].as_u64()) {
                (Some(attempt), Some(max)) => format!("API error, retry {attempt}/{max}"),
                _ => "API error, retrying".to_string(),
            };
            let error = &record["error"];
            let detail = error["message"]
                .as_str()
                .or_else(|| error.as_str())
                .map(line)
                .filter(|s| !s.is_empty())
                .or_else(|| record["error_status"].as_u64().map(|s| format!("HTTP {s}")));
            Some(match detail {
                Some(detail) => format!("{head}: {detail}"),
                None => head,
            })
        }
        "informational" => record["content"]
            .as_str()
            .map(line)
            .filter(|s| !s.is_empty()),
        "api_error" => {
            let error = &record["error"];
            let detail = error["formatted"]
                .as_str()
                .or_else(|| error["message"].as_str())
                .or_else(|| error.as_str())
                .map(line)
                .filter(|s| !s.is_empty());
            let head = match (
                record["retryAttempt"].as_u64(),
                record["maxRetries"].as_u64(),
            ) {
                (Some(attempt), Some(max)) => format!("API error, retry {attempt}/{max}"),
                _ => "API error".to_string(),
            };
            Some(match detail {
                Some(detail) => format!("{head}: {detail}"),
                None => head,
            })
        }
        "stop_hook_summary" => {
            let errors: Vec<String> = record["hookErrors"]
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .map(line)
                .filter(|s| !s.is_empty())
                .collect();
            let first = errors.first()?;
            Some(match errors.len() {
                1 => format!("Stop hook error: {first}"),
                n => format!("Stop hook errors ({n}): {first}"),
            })
        }
        "model_refusal_fallback" => {
            let model = |key: &str| {
                record[key]
                    .as_str()
                    .map(line)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "unknown model".into())
            };
            Some(format!(
                "Model refusal fallback: {} → {}",
                model("originalModel"),
                model("fallbackModel")
            ))
        }
        _ => None,
    }
}

/// An assistant record Claude Code wrote itself (model `<synthetic>`), not
/// the model's reply: an API error or a rate limit is a notice line like
/// [`system_notice`]'s; "No response requested." is nothing to show.
/// `None` for any other record.
pub(crate) fn synthetic_reply(record: &Value) -> Option<Option<String>> {
    let message = &record["message"];
    if record["type"] != "assistant" || message["model"] != "<synthetic>" {
        return None;
    }
    let text = text_blocks(&message["content"]).join("\n");
    if record["isApiErrorMessage"] == true {
        let line = |text: &str| {
            crate::text::clip(&text.split_whitespace().collect::<Vec<_>>().join(" "), 300)
        };
        let text = text.trim();
        let detail = Some(line(text.strip_prefix("API Error:").unwrap_or(text)))
            .filter(|s| !s.is_empty())
            .or_else(|| record["error"].as_str().map(line))
            .filter(|s| !s.is_empty());
        return Some(Some(match detail {
            Some(detail) => format!("API error: {detail}"),
            None => "API error".to_string(),
        }));
    }
    (text.trim() == "No response requested.").then_some(None)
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
    fn title_scan_keeps_custom_priority_and_accepts_escaped_types() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let title = |prior| super::refreshed_title(file.path(), prior);
        std::fs::write(
            file.path(),
            concat!(
                r#"{"type":"custom\u002dtitle","customTitle":"Edited"}"#,
                "\n",
                r#"{"type":"ai-title","aiTitle":"Later"}"#,
                "\n",
                r#"{"type":"custom-title","customTitle":"Incomplete"}"#
            ),
        )
        .unwrap();
        assert_eq!(title((String::new(), false)), ("Edited".into(), true));
        std::fs::write(
            file.path(),
            concat!(
                r#"{"type":"summary","summary":"Old"}"#,
                "\n",
                r#"{"type":"ai-title","aiTitle":"New"}"#,
                "\n"
            ),
        )
        .unwrap();
        assert_eq!(title((String::new(), false)), ("New".into(), false));
        assert_eq!(title(("Mine".into(), true)), ("Mine".into(), true));
    }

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
        assert_eq!(polled.messages[1].role, Role::User);
        assert_eq!(polled.messages[2].phase, "reasoning");
        assert_eq!(polled.messages[3].to_proto().tool_call_id, "tool-1");
        assert_eq!(polled.messages[4].to_proto().tool_call_id, "tool-1");
        assert_eq!(
            texts,
            vec![
                "hello",
                // The slash command the person typed, not its tags.
                "/clear",
                "hmm",
                "Read {\"file_path\":\"/repo/a\"}",
                "Read: contents"
            ]
        );
        assert!(polled.messages[3].id.ends_with(":1"));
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
                "title":"DeepSeek harness 支持","cwd":crate::local_path::fixture::absolute("/projects/sample")})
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
            Some(("DeepSeek harness 支持".into(), true, Some("sample".into())))
        );
        // Its title is a sidebar row like any other.
        write_other(
            serde_json::json!({"sessionId":other,"isArchived":false,"title":"DeepSeek harness 支持"}),
        );
        assert_eq!(
            desktop_navigation_title(dir.path(), CLI),
            Some(("DeepSeek harness 支持".into(), false, None))
        );
        // An untitled conversation collides with no title.
        write_other(serde_json::json!({"sessionId":other,"isArchived":false}));
        assert_eq!(
            desktop_navigation_title(dir.path(), CLI),
            Some(("DeepSeek harness 支持".into(), true, Some("sample".into())))
        );
        // A malformed entry still withholds the title: its own title is not
        // known, so no other title is proven unique.
        write_other(serde_json::json!(null));
        std::fs::write(user.join(format!("{other}.json")), "{").unwrap();
        assert_eq!(desktop_navigation_title(dir.path(), CLI), None);
        // It hides its own session and no other (archived ADR 0343 D13).
        assert_eq!(
            desktop_navigation_id(dir.path(), CLI).as_deref(),
            Some(DESKTOP)
        );
    }
}

/// Records Claude Code writes that the reader used to drop or misread
/// (synthetic fixtures; every value is invented).
#[cfg(test)]
mod record_gap_tests {
    use super::*;
    use crate::model::MessageKind;
    use crate::viewer::Viewer as _;
    use serde_json::json;
    use std::io::Write;

    const ID: &str = "d1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d";

    /// A transcript with `records`, the file to append to, and its viewer.
    fn session(records: &[Value]) -> (tempfile::TempDir, std::fs::File, JsonlViewer) {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("projects/-workspace-example");
        std::fs::create_dir_all(&project).unwrap();
        let mut file = std::fs::File::create(project.join(format!("{ID}.jsonl"))).unwrap();
        for record in records {
            writeln!(file, "{record}").unwrap();
        }
        let found = scan(dir.path(), &mut Heads::default());
        let viewer = viewer(found.iter().find(|d| d.id == ID).unwrap());
        (dir, file, viewer)
    }

    fn user(content: Value) -> Value {
        json!({"type":"user","cwd":"/workspace/example","message":{"role":"user","content":content}})
    }

    fn assistant(stop: Value, content: Value) -> Value {
        json!({"type":"assistant","message":{"role":"assistant","stop_reason":stop,"content":content}})
    }

    fn queued(prompt: &str) -> Value {
        json!({"type":"attachment","attachment":{"type":"queued_command","commandMode":"prompt","origin":{"kind":"human"},"prompt":prompt}})
    }

    #[test]
    fn a_prompt_delivered_mid_turn_is_shown_once() {
        let (_dir, mut file, mut viewer) = session(&[
            user(json!("Start the build")),
            assistant(
                json!("tool_use"),
                json!([{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"make"}}]),
            ),
            // The queue's acceptance is not the delivery.
            json!({"type":"queue-operation","operation":"enqueue","content":"Also run the linter"}),
            queued("Also run the linter"),
            // Not the person's prompt.
            json!({"type":"attachment","attachment":{"type":"queued_command","commandMode":"prompt","origin":{"kind":"peer"},"prompt":"From a peer"}}),
            json!({"type":"attachment","attachment":{"type":"queued_command","commandMode":"task-notification","prompt":"Task done"}}),
        ]);
        let shown: Vec<_> = viewer
            .poll()
            .unwrap()
            .messages
            .into_iter()
            .filter(|m| m.role == Role::User)
            .map(|m| m.text)
            .collect();
        assert_eq!(shown, ["Start the build", "Also run the linter"]);
        assert_eq!(viewer.state(), SessionState::Running);
        // A user record of the same prompt in the same turn is that prompt.
        writeln!(file, "{}", user(json!("Also run the linter"))).unwrap();
        let again = viewer.poll().unwrap().messages;
        assert!(again.iter().all(|m| m.role != Role::User), "{again:?}");
        // After the turn ends the same words are a new prompt.
        writeln!(
            file,
            "{}",
            assistant(json!("end_turn"), json!([{"type":"text","text":"Built."}]))
        )
        .unwrap();
        writeln!(file, "{}", user(json!("Also run the linter"))).unwrap();
        let next = viewer.poll().unwrap().messages;
        assert_eq!(next.last().unwrap().text, "Also run the linter");
        assert_eq!(next.last().unwrap().role, Role::User);
        // A delivery with no user record after it stays shown.
        writeln!(
            file,
            "{}",
            queued("<pasted_content id=\"p1\">\nCheck the docs\n</pasted_content id=\"p1\">")
        )
        .unwrap();
        assert_eq!(viewer.poll().unwrap().messages[0].text, "Check the docs");
    }

    #[test]
    fn typed_commands_show_as_typed_and_their_output_follows() {
        let (_dir, _file, mut viewer) = session(&[
            user(json!("<bash-input>ls -la</bash-input>")),
            user(json!(
                "<bash-stdout>a.txt\nb.txt\n</bash-stdout><bash-stderr></bash-stderr>"
            )),
            user(json!(
                "<command-message>model</command-message>\n<command-name>/model</command-name>\n<command-args>example-model</command-args>"
            )),
            user(json!(
                "<local-command-stdout>Set model to \u{1b}[1mexample-model\u{1b}[22m</local-command-stdout>"
            )),
            user(json!([{"type":"text","text":"<bash-input>pwd</bash-input>"}])),
            user(
                json!([{"type":"text","text":"<bash-stdout></bash-stdout><bash-stderr>no such file\n</bash-stderr>"}]),
            ),
            // Still hidden.
            user(json!(
                "<task-notification><task-id>t1</task-id></task-notification>"
            )),
            user(json!("<side-sessions-event>linked</side-sessions-event>")),
            user(json!(
                "<cross-session-message>hello</cross-session-message>"
            )),
            user(json!("<scheduled-task>nightly</scheduled-task>")),
            user(json!("<system-reminder>internal</system-reminder>")),
            user(json!(
                "<local-command-caveat>Caveat.</local-command-caveat>"
            )),
            user(json!(
                "<bash-stdout></bash-stdout><bash-stderr></bash-stderr>"
            )),
        ]);
        let shown: Vec<_> = viewer
            .poll()
            .unwrap()
            .messages
            .into_iter()
            .map(|m| (m.role, m.kind, m.tool_name, m.text))
            .collect();
        let row =
            |role, kind, tool: &str, text: &str| (role, kind, tool.to_string(), text.to_string());
        assert_eq!(
            shown,
            [
                row(Role::User, MessageKind::Text, "", "! ls -la"),
                row(
                    Role::Tool,
                    MessageKind::ToolResult,
                    "Bash",
                    "Bash: a.txt\nb.txt"
                ),
                row(Role::User, MessageKind::Text, "", "/model example-model"),
                row(
                    Role::Tool,
                    MessageKind::ToolResult,
                    "Command",
                    "Command: Set model to example-model"
                ),
                row(Role::User, MessageKind::Text, "", "! pwd"),
                row(
                    Role::Tool,
                    MessageKind::ToolResult,
                    "Bash",
                    "Bash: no such file"
                ),
            ]
        );
        // Compaction and receipts read the record as before.
        assert_eq!(user_text("<bash-input>ls</bash-input>"), "");
        assert!(command_output("<bash-stdout>x</bash-stdout> and prose").is_none());
    }

    #[test]
    fn system_records_show_compact_notices() {
        let (_dir, _file, mut viewer) = session(&[
            user(json!("Summarize the notes")),
            json!({"type":"system","subtype":"api_error","level":"error","retryAttempt":2,"maxRetries":10,"retryInMs":1200,
                "error":{"message":"fallback text","formatted":"Connection error:\n  socket closed","status":null}}),
            json!({"type":"system","subtype":"api_error","level":"error","error":{"message":"Overloaded"}}),
            json!({"type":"system","subtype":"stop_hook_summary","hookCount":1,"hookErrors":[],"hookInfos":[{"command":"check.sh"}]}),
            json!({"type":"system","subtype":"stop_hook_summary","hookCount":2,"hookErrors":["check.sh failed: exit 1","lint.sh failed"],"hookInfos":[]}),
            json!({"type":"system","subtype":"model_refusal_fallback","level":"warning","direction":"retry","trigger":"refusal",
                "originalModel":"model-large","fallbackModel":"model-small","content":"retrying"}),
            json!({"type":"system","subtype":"api_error","isSidechain":true,"error":{"message":"hidden"}}),
            json!({"type":"system","subtype":"turn_duration","durationMs":5}),
            json!({"type":"system","subtype":"compact_boundary","content":"Conversation compacted",
                "compactMetadata":{"trigger":"auto","preTokens":151_234,"postTokens":9_800,"durationMs":40}}),
            json!({"type":"system","subtype":"informational","level":"notice","content":"Session  resumed\nafter  a pause"}),
        ]);
        let notices: Vec<_> = viewer
            .poll()
            .unwrap()
            .messages
            .into_iter()
            .filter(|m| m.role == Role::System && m.kind != MessageKind::TurnSummary)
            .map(|m| {
                assert_eq!(m.kind, MessageKind::Text);
                m.text
            })
            .collect();
        assert_eq!(
            notices,
            [
                "API error, retry 2/10: Connection error: socket closed",
                "API error: Overloaded",
                "Stop hook errors (2): check.sh failed: exit 1",
                "Model refusal fallback: model-large → model-small",
                "Context compacted (auto, 151k → 10k tokens)",
                "Session resumed after a pause",
            ]
        );
        // The same notices as `--output-format stream-json` frames name them.
        for (frame, shown) in [
            (
                json!({"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"manual","pre_tokens":800}}),
                "Context compacted (manual, 800 tokens before)",
            ),
            (
                json!({"type":"system","subtype":"api_retry","attempt":1,"max_retries":10,"retry_delay_ms":500,"error_status":529,"error":"overloaded_error"}),
                "API error, retry 1/10: overloaded_error",
            ),
            (
                json!({"type":"system","subtype":"api_retry","attempt":3,"max_retries":10,"error_status":500}),
                "API error, retry 3/10: HTTP 500",
            ),
        ] {
            assert_eq!(system_notice(&frame).as_deref(), Some(shown));
        }
    }

    #[test]
    fn loaded_tool_references_are_named() {
        let (_dir, _file, mut viewer) = session(&[
            user(json!("Find the calendar tools")),
            assistant(
                json!("tool_use"),
                json!([{"type":"tool_use","id":"s1","name":"ToolSearch","input":{"query":"calendar"}}]),
            ),
            user(json!([{"type":"tool_result","tool_use_id":"s1","content":[
                {"type":"tool_reference","tool_name":"calendar_list"},
                {"type":"tool_reference","tool_name":"calendar_create"}
            ]}])),
        ]);
        let result = viewer.poll().unwrap().messages.pop().unwrap();
        assert_eq!(result.kind, MessageKind::ToolResult);
        assert_eq!(
            result.text,
            "ToolSearch: Loaded tools: calendar_list, calendar_create"
        );
        assert_eq!(result.tool_status, "completed");
    }

    #[test]
    fn a_refusal_ends_the_turn_and_a_null_stop_does_not() {
        let (_dir, mut file, mut viewer) = session(&[
            user(json!("First request")),
            // Streamed before the message finished: the same id follows.
            assistant(
                json!(null),
                json!([{"type":"thinking","thinking":"Considering."}]),
            ),
            assistant(json!(null), json!([{"type":"text","text":"Partial reply"}])),
        ]);
        let partial = viewer.poll().unwrap().messages;
        assert!(partial.iter().all(|m| m.phase != "final_answer"));
        assert_eq!(viewer.state(), SessionState::Running);
        writeln!(
            file,
            "{}",
            assistant(
                json!("refusal"),
                json!([{"type":"text","text":"I can't help with that."}])
            )
        )
        .unwrap();
        let ended = viewer.poll().unwrap().messages;
        let answer = ended.iter().find(|m| m.kind == MessageKind::Text).unwrap();
        assert_eq!(answer.phase, "final_answer");
        assert_eq!(viewer.state(), SessionState::Idle);
        // Receipts see the same turn end.
        assert!(crate::jsonl::ends_turn(
            records(),
            &assistant(json!("refusal"), json!([]))
        ));
    }

    #[test]
    fn workflow_agents_are_subagents_of_their_session() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("projects/-workspace-example");
        let run = project.join(ID).join("subagents/workflows/wf_run-01");
        std::fs::create_dir_all(&run).unwrap();
        let record = json!({"type":"user","isSidechain":true,"cwd":"/workspace/example","message":{"role":"user","content":"Review step"}});
        std::fs::write(
            project.join(format!("{ID}.jsonl")),
            format!("{}\n", user(json!("Run the workflow"))),
        )
        .unwrap();
        std::fs::write(run.join("agent-a1b2c3.jsonl"), format!("{record}\n")).unwrap();
        std::fs::write(run.join("journal.jsonl"), format!("{record}\n")).unwrap();
        // Not a run's name.
        let odd = project.join(ID).join("subagents/workflows/bad name");
        std::fs::create_dir_all(&odd).unwrap();
        std::fs::write(odd.join("agent-ffff.jsonl"), format!("{record}\n")).unwrap();

        let found = scan(dir.path(), &mut Heads::default());
        let agents: Vec<_> = found.iter().filter(|d| d.parent_id.is_some()).collect();
        assert_eq!(agents.len(), 1);
        let agent = agents[0];
        assert_eq!(agent.id, format!("claude-subagent:{ID}:a1b2c3"));
        assert_eq!(agent.parent_id.as_deref(), Some(ID));
        assert!(agent.hidden);
        assert_eq!(agent.relation, "subagent");
        // A changed agent file is found on its own.
        let changed = scan_paths(
            dir.path(),
            &mut Heads::default(),
            &[run.join("agent-a1b2c3.jsonl")],
        );
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].id, agent.id);
        // Its records are its own conversation.
        let messages = viewer(agent).poll().unwrap().messages;
        assert_eq!(messages[0].text, "Review step");
    }

    fn synthetic(api_error: bool, stop: &str, text: &str) -> Value {
        let mut record = json!({"type":"assistant","isApiErrorMessage":api_error,
            "message":{"role":"assistant","model":"<synthetic>","stop_reason":stop,
                "content":[{"type":"text","text":text}]}});
        if api_error {
            record["error"] = json!("server_error");
        }
        record
    }

    /// Shown messages other than turn summaries.
    fn shown(messages: Vec<crate::model::Message>) -> Vec<crate::model::Message> {
        messages
            .into_iter()
            .filter(|m| m.kind != MessageKind::TurnSummary)
            .collect()
    }

    #[test]
    fn synthetic_replies_are_notices_that_still_end_the_turn() {
        let (_dir, mut file, mut viewer) = session(&[
            user(json!("Check the build")),
            synthetic(
                true,
                "stop_sequence",
                "API Error: Connection error.\n  retry later",
            ),
        ]);
        let messages = shown(viewer.poll().unwrap().messages);
        assert_eq!(
            messages
                .iter()
                .map(|m| (m.role, m.text.as_str()))
                .collect::<Vec<_>>(),
            [
                (Role::User, "Check the build"),
                (Role::System, "API error: Connection error. retry later"),
            ]
        );
        assert!(messages.iter().all(|m| m.phase != "final_answer"));
        assert_eq!(viewer.state(), SessionState::Idle);

        writeln!(file, "{}", user(json!("Try again"))).unwrap();
        writeln!(
            file,
            "{}",
            synthetic(true, "refusal", "You've hit your limit · resets at noon")
        )
        .unwrap();
        writeln!(file, "{}", user(json!("Continue"))).unwrap();
        writeln!(
            file,
            "{}",
            synthetic(false, "stop_sequence", "No response requested.")
        )
        .unwrap();
        let messages = shown(viewer.poll().unwrap().messages);
        assert_eq!(
            messages
                .iter()
                .map(|m| (m.role, m.text.as_str()))
                .collect::<Vec<_>>(),
            [
                (Role::User, "Try again"),
                (
                    Role::System,
                    "API error: You've hit your limit · resets at noon"
                ),
                (Role::User, "Continue"),
            ]
        );
        assert_eq!(viewer.state(), SessionState::Idle);
        // An error record with no text still says what failed.
        let mut empty = synthetic(true, "stop_sequence", "");
        empty["error"] = json!("rate_limit");
        assert_eq!(
            synthetic_reply(&empty),
            Some(Some("API error: rate_limit".into()))
        );
        // A model's own reply is no synthetic record.
        let mut reply = synthetic(false, "end_turn", "No response requested.");
        reply["message"]["model"] = json!("model-large");
        assert_eq!(synthetic_reply(&reply), None);
    }

    #[test]
    fn local_command_records_show_their_output() {
        let local = |content: &str| json!({"type":"system","subtype":"local_command","level":"info","isMeta":false,"content":content});
        let (_dir, _file, mut viewer) = session(&[
            user(json!("<command-name>/context</command-name>")),
            local(
                "<local-command-stdout>\u{1b}[1mContext\u{1b}[0m: 12% used</local-command-stdout>",
            ),
            local("Remote control is on"),
            local("<local-command-stdout></local-command-stdout>"),
        ]);
        let outputs: Vec<_> = viewer
            .poll()
            .unwrap()
            .messages
            .into_iter()
            .filter(|m| m.role == Role::Tool)
            .map(|m| {
                assert_eq!(
                    (m.kind, m.tool_name.as_str()),
                    (MessageKind::ToolResult, "Command")
                );
                m.text
            })
            .collect();
        assert_eq!(
            outputs,
            [
                "Command: Context: 12% used",
                "Command: Remote control is on"
            ]
        );
    }

    #[test]
    fn a_compact_summary_is_compact_context_whatever_its_words() {
        let summary = json!({"type":"user","isCompactSummary":true,"cwd":"/workspace/example",
            "message":{"role":"user","content":"Earlier work: the parser now accepts empty files."}});
        let (_dir, _file, mut viewer) = session(&[user(json!("Fix the parser")), summary]);
        let messages = viewer.poll().unwrap().messages;
        let summary = messages
            .iter()
            .find(|m| m.text.starts_with("Earlier work"))
            .unwrap();
        assert_eq!(
            (summary.role, summary.phase.as_str()),
            (Role::User, "summary")
        );
        assert!(muster_proto::outline::is_compact_context(summary));
        let prompt = messages
            .iter()
            .find(|m| m.text == "Fix the parser")
            .unwrap();
        assert!(!muster_proto::outline::is_compact_context(prompt));
    }

    #[test]
    fn a_relocated_session_follows_its_new_directory() {
        let relocated = |cwd: &str| json!({"type":"relocated","sessionId":ID,"relocatedCwd":cwd});
        let (_dir, mut file, mut viewer) = session(&[
            user(json!("Start here")),
            // The directory it already has: nothing changes.
            relocated("/workspace/example"),
        ]);
        viewer.poll().unwrap();
        assert_eq!(viewer.meta().cwd, Path::new("/workspace/example"));
        // An absolute directory as the platform writes one.
        let moved = if cfg!(windows) {
            r"C:\workspace\moved"
        } else {
            "/workspace/moved"
        };
        writeln!(file, "{}", relocated(moved)).unwrap();
        let polled = viewer.poll().unwrap();
        assert!(polled.meta_changed);
        assert!(polled.messages.is_empty());
        assert_eq!(viewer.meta().cwd, Path::new(moved));
        // The same directory again, no directory, or a relative one,
        // changes nothing.
        writeln!(file, "{}", relocated(moved)).unwrap();
        writeln!(file, "{}", relocated("")).unwrap();
        writeln!(file, "{}", relocated("workspace/elsewhere")).unwrap();
        writeln!(file, "{}", json!({"type":"relocated","sessionId":ID})).unwrap();
        assert!(!viewer.poll().unwrap().meta_changed);
        assert_eq!(viewer.meta().cwd, Path::new(moved));
    }
}
