//! DeepSeek Harness (bundle com.deepseek.dsh) sessions, read only.
//!
//! The app keeps one append-only event log per session under `~/.dsh`
//! (`DSH_HOME`): `sessions/--<project>--/<session id>/session.v4.jsonl.zstd`,
//! a stream of Zstandard frames, one per flush; a log kept uncompressed is
//! `session.v4.jsonl`. Its first record is the session's header (id, cwd,
//! parent). The one JSONL engine reads the events over the profile's record
//! grammar (`profiles/deepseek.toml`) and the hooks here. The app also keeps
//! the titles it shows (`storages/session_projcache`) and the sessions it
//! archived (`storages/workspace.json`). Nothing here writes to the app or
//! drives it: its profile records no controls.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::discovery::{Changes, replace_paths, scoped_paths};
use crate::jsonl::Hooks;
use crate::model::{Message, MessageKind, Provider, Role, SessionMeta, title_from};
use crate::provider::{ScanState, WatchRoot};
use crate::viewer::{Discovered, is_uuid};

/// DeepSeek Harness, as the provider of its sessions.
pub const PROVIDER: Provider = Provider::of(&crate::profile::DEEPSEEK_APP);

/// DeepSeek Harness's code: its hooks and its home.
pub struct Driver;

pub static DRIVER: Driver = Driver;

impl crate::provider::AppDriver for Driver {
    /// Not all of the home: its profiles hold installed packages.
    fn watch_roots(&self, config: &crate::AgentConfig) -> Vec<WatchRoot> {
        let Some(home) = &config.deepseek_home else {
            return Vec::new();
        };
        vec![
            WatchRoot::tree(home.join("sessions")),
            WatchRoot::tree(home.join("storages")),
        ]
    }

    fn sessions_changed(&self, config: &crate::AgentConfig, changes: &Changes) -> bool {
        config
            .deepseek_home
            .as_ref()
            .is_some_and(|home| changes.touches(&home.join("sessions")))
    }

    fn metadata_changed(&self, config: &crate::AgentConfig, changes: &Changes) -> bool {
        config
            .deepseek_home
            .as_ref()
            .is_some_and(|home| changes.touches(&home.join("storages")))
    }

    fn scan(
        &self,
        config: &crate::AgentConfig,
        changes: &Changes,
        rows: &mut Vec<Discovered>,
        _state: &mut ScanState,
    ) {
        let Some(home) = &config.deepseek_home else {
            return;
        };
        let mut paths = scoped_paths(changes, &[home.join("sessions")]);
        // Native projection metadata may rename/archive any session.
        if changes.touches(&home.join("storages")) {
            paths = vec![home.join("sessions")];
        }
        // The source can rotate between plain and compressed generations.
        let root = home.join("sessions");
        for path in &mut paths {
            if let Ok(relative) = path.strip_prefix(&root) {
                let parts: Vec<_> = relative.components().take(2).collect();
                *path = parts.iter().fold(root.clone(), |p, c| p.join(c));
            }
        }
        replace_paths(rows, PROVIDER, &paths, scan_paths(home, &paths));
    }

    /// Its sessions are driven through the plugin, never by a prompt typed
    /// into its window, and its log is not a raw transcript to tail.
    fn receipt(
        &self,
        _session: &Discovered,
        _text: &str,
    ) -> Option<std::io::Result<crate::receipt::Receipt>> {
        Some(Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "DeepSeek Harness sessions take no prompts",
        )))
    }

    fn hooks(&self) -> Option<&'static dyn Hooks> {
        Some(&HOOKS)
    }

    fn home<'a>(&self, config: &'a crate::AgentConfig) -> Option<&'a PathBuf> {
        config.deepseek_home.as_ref()
    }

    fn sections(&self, config: &crate::AgentConfig) -> Option<crate::sections::Read> {
        crate::sections::deepseek_sections(config)
    }

    fn link(
        &self,
        config: &crate::AgentConfig,
    ) -> Option<std::sync::Arc<dyn crate::app_link::AppLink>> {
        let socket = crate::deepseek_app::socket(config.deepseek_home.as_deref()?)?;
        Some(crate::deepseek_app::Link::new(socket))
    }

    fn route(&self) -> crate::route::Route {
        // Muster's plugin inside the app serves its sessions; its windows
        // are never driven.
        crate::route::Route::Plugin
    }
}

/// The session format this build reads; another generation is skipped.
const FORMAT: u64 = 4;

/// How much of a log the scan reads for its header.
const HEAD: u64 = 1 << 20;

pub struct DeepseekHooks;

pub static HOOKS: DeepseekHooks = DeepseekHooks;

impl Hooks for DeepseekHooks {
    /// `sessions/<project>/<session>/session.v4.jsonl[.zstd]`: the
    /// attachments are kept beside `sessions`.
    fn attachment_home(&self, transcript: &Path) -> Option<PathBuf> {
        transcript
            .ancestors()
            .nth(3)
            .filter(|p| p.file_name().is_some_and(|n| n == "sessions"))
            .and_then(Path::parent)
            .map(Path::to_owned)
    }

    fn image(&self, block: &Value, attachment_home: Option<&Path>) -> Option<Vec<u8>> {
        attachment_home.and_then(|root| crate::inline_image::deepseek(block, root))
    }

    /// The app records a message as it was written; the grammar already
    /// leaves out the context the app adds for the model.
    fn text(&self, _role: Role, raw: &str) -> String {
        raw.trim().to_string()
    }
    /// `session/title`: the first prompt at once, then the model's title;
    /// one a person gave is never replaced by a generated one.
    fn title(&self, record: &Value) -> Option<(String, bool)> {
        if record["type"] != "session/title" {
            return None;
        }
        let data = &record["data"];
        let title = title_from(data["title"].as_str()?);
        (!title.is_empty()).then(|| (title, data["source"]["kind"] == "user"))
    }
    fn usage(
        &self,
        tracker: &mut crate::usage::Tracker,
        offset: u64,
        record: &Value,
    ) -> Option<Message> {
        tracker.deepseek(offset, record)
    }
    /// `turn/end` with a reason other than `completed`: a provider error,
    /// the person's stop, or the model's output limit.
    fn outcome(&self, offset: u64, record: &Value) -> Option<Message> {
        if record["type"] != "turn/end" {
            return None;
        }
        let reason = &record["data"]["reason"];
        let (status, text) = match reason["kind"].as_str()? {
            "completed" => return None,
            "error" => {
                let error = &reason["error"];
                let detail = match (error["code"].as_str(), error["message"].as_str()) {
                    (Some(code), Some(message)) => format!("{code}: {message}"),
                    (code, message) => code.or(message).unwrap_or("").to_string(),
                };
                (
                    "failed",
                    format!("Turn: failed\n{detail}").trim_end().to_string(),
                )
            }
            "aborted" => ("interrupted", "Turn: interrupted".to_string()),
            "max-tokens" => (
                "interrupted",
                "Turn: interrupted\nThe reply reached the model's output limit.".to_string(),
            ),
            other => ("", format!("Turn: ended ({other})")),
        };
        Some(Message {
            id: format!("{offset}:outcome"),
            role: Role::System,
            kind: MessageKind::TurnStatus,
            text,
            ts_unix: record["time"].as_u64().map_or(0, |ms| ms / 1000),
            usage: None,
            phase: String::new(),
            tool_name: String::new(),
            tool_call_id: String::new(),
            questions: Vec::new(),
            preview_jpegs: Vec::new(),
            text_text: None,
            tool_status: status.into(),
        })
    }
}

/// The app's state directory, when it holds sessions.
pub fn home() -> Option<PathBuf> {
    let records = crate::deepseek::PROVIDER.profile().records?;
    let home = crate::jsonl::home(records)?;
    home.join("sessions").is_dir().then_some(home)
}

/// Every session log under `home`.
pub fn scan(home: &Path) -> Vec<Discovered> {
    let archived = archived(home);
    let Ok(projects) = std::fs::read_dir(home.join("sessions")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for project in projects.flatten() {
        let Ok(sessions) = std::fs::read_dir(project.path()) else {
            continue;
        };
        for dir in sessions.flatten() {
            if let Some(found) = session(home, &dir.path(), &archived) {
                out.push(found);
            }
        }
    }
    out
}

pub(crate) fn scan_paths(home: &Path, paths: &[PathBuf]) -> Vec<Discovered> {
    let archived = archived(home);
    let root = home.join("sessions");
    let mut dirs = HashSet::new();
    for path in paths {
        if root.starts_with(path) {
            return scan(home);
        }
        let Ok(relative) = path.strip_prefix(&root) else {
            continue;
        };
        let mut parts = relative.components();
        let Some(project) = parts.next() else {
            continue;
        };
        if let Some(id) = parts.next() {
            dirs.insert(root.join(project).join(id));
        } else {
            dirs.extend(
                std::fs::read_dir(root.join(project))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path()),
            );
        }
    }
    dirs.iter()
        .filter_map(|dir| session(home, dir, &archived))
        .collect()
}

/// A session's id as the app writes it: `session-<uuid>` for a session a
/// person started, a bare `<uuid>` for a subagent's (its directory carries
/// the same name).
fn valid_id(id: &str) -> bool {
    is_uuid(id.strip_prefix("session-").unwrap_or(id))
}

/// The log the app reads in a session directory: the highest generation,
/// compressed or not. `None` when that is not the format this build reads.
fn log(dir: &Path) -> Option<PathBuf> {
    let mut best: Option<(u64, PathBuf)> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(rest) = name.strip_prefix("session") else {
            continue;
        };
        let rest = rest.strip_suffix(".zstd").unwrap_or(rest);
        let Some(version) = rest.strip_suffix(".jsonl") else {
            continue;
        };
        let version = match version {
            "" => 0,
            v => match v.strip_prefix(".v").and_then(|n| n.parse().ok()) {
                Some(n) => n,
                None => continue,
            },
        };
        // Of one generation, the compressed log is the canonical one.
        let better = best.as_ref().is_none_or(|(v, path)| {
            version > *v || (version == *v && path.extension().is_none_or(|e| e != "zstd"))
        });
        if better {
            best = Some((version, entry.path()));
        }
    }
    match best? {
        (FORMAT, path) => Some(path),
        (version, path) => {
            log::debug!(
                "deepseek: {} is session format {version}, not {FORMAT}; skipped",
                path.display()
            );
            None
        }
    }
}

fn session(home: &Path, dir: &Path, archived: &HashSet<String>) -> Option<Discovered> {
    let path = log(dir)?;
    let zstd = path.extension().is_some_and(|e| e == "zstd");
    let header = crate::transcript::first_record(&path, zstd, HEAD)?;
    if header["type"] != "session" || header["version"].as_u64() != Some(FORMAT) {
        return None;
    }
    let id = header["id"].as_str().filter(|id| valid_id(id))?.to_string();
    if dir.file_name().and_then(|n| n.to_str()) != Some(id.as_str()) {
        return None;
    }
    let stat = std::fs::metadata(&path).ok()?;
    let modified = stat.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
    // A subagent's session names its parent and stays out of lists; a
    // session forked from another names it too and is listed on its own.
    let subagent = header["origin"] == "subagent";
    let parent_id = header["parentSession"]
        .as_str()
        .filter(|parent| valid_id(parent) && *parent != id)
        .map(str::to_string);
    let relation = match (subagent, &parent_id) {
        (true, _) => "subagent",
        (false, Some(_)) => "fork",
        (false, None) => "",
    };
    let uuid = id.strip_prefix("session-").unwrap_or(&id);
    let title = title(home, &id).unwrap_or_else(|| format!("session {}", &uuid[..8]));
    let is_archived = archived.contains(&id);
    let mut found = Discovered {
        id,
        provider: crate::deepseek::PROVIDER,
        path,
        modified,
        size: stat.len(),
        archived: is_archived,
        hidden: subagent,
        parent_id,
        relation,
        meta: SessionMeta {
            title,
            cwd: header["cwd"]
                .as_str()
                .map(PathBuf::from)
                .unwrap_or_default(),
            archived: is_archived,
            ..Default::default()
        },
        custom_title: false,
        entrypoint: None,
        launch: "",
        muster_archivable: false,
    };
    found.meta.updated_unix = found.modified_unix();
    Some(found)
}

/// The title the app shows for a session, from its projection cache.
fn title(home: &Path, id: &str) -> Option<String> {
    let path = home
        .join("storages/session_projcache/sessions")
        .join(format!("{id}.json"));
    let cache: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let title = title_from(cache["record"]["rows"]["title"]["val"].as_str()?);
    (!title.is_empty()).then_some(title)
}

/// The sessions the app archived.
fn archived(home: &Path) -> HashSet<String> {
    let Ok(bytes) = std::fs::read(home.join("storages/workspace.json")) else {
        return HashSet::new();
    };
    let Ok(workspace) = serde_json::from_slice::<Value>(&bytes) else {
        return HashSet::new();
    };
    workspace["global"]["archivedSessionIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}
