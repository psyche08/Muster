//! Bounded, disposable display rows. Never install these in Inner::catalog:
//! watches, history and every action still require a live provider discovery.
use crate::{AgentConfig, AgentService, Inner, discovery, viewer::is_uuid};
use muster_proto::v1::AgentSession;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

const LIMIT: usize = crate::catalog::PAGE_SIZE * 2;
const MAX_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Row {
    id: String,
    provider: String,
    title: String,
    updated: u64,
    pinned: bool,
    source: PathBuf,
}

// Only native, independently listed roots in the configured store. A hint
// selects a file to rediscover, never a directory or an arbitrary path.
impl Row {
    fn home_and_path<'a>(&self, config: &'a AgentConfig) -> Option<(&'a Path, PathBuf)> {
        let home = match self.provider.as_str() {
            "codex" => config.codex_home.as_deref()?,
            "claude" => config.claude_home.as_deref()?,
            _ => return None,
        };
        let path = &self.source;
        if !is_uuid(&self.id) || !path.components().all(|c| matches!(c, Component::Normal(_))) {
            return None;
        }
        let name = path.file_name()?.to_str()?;
        let allowed = match self.provider.as_str() {
            "codex" => {
                path == Path::new("thread_history_1.sqlite")
                    || (path.starts_with("sessions")
                        && name.contains(&self.id)
                        && (name.ends_with(".jsonl") || name.ends_with(".jsonl.zst")))
            }
            "claude" => path.starts_with("projects") && name == format!("{}.jsonl", self.id),
            _ => false,
        };
        allowed.then(|| (home, home.join(path)))
    }

    fn display(&self) -> AgentSession {
        AgentSession {
            id: self.id.clone(),
            provider: self.provider.clone(),
            title: self.title.clone(),
            updated_unix: self.updated,
            pinned: self.pinned,
            mode: "code".into(),
            state: "unknown".into(),
            process_state: "unknown".into(),
            controller: "none".into(),
            read_only: true,
            ..Default::default()
        }
    }
}

fn db(config: &AgentConfig) -> Option<rusqlite::Connection> {
    let root = config.history_cache.as_ref()?;
    let db = crate::history_store::private_file(&root.join("catalog/first-page.sqlite"))?;
    db.busy_timeout(std::time::Duration::from_millis(20)).ok()?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS preview (id INTEGER PRIMARY KEY, content BLOB NOT NULL)",
    )
    .ok()?;
    Some(db)
}

fn scope(config: &AgentConfig) -> (&Option<PathBuf>, &Option<PathBuf>) {
    (&config.codex_home, &config.claude_home)
}

pub(crate) fn restore(config: &AgentConfig) -> Option<Vec<Row>> {
    let db = db(config)?;
    let body: Vec<u8> = db
        .query_row(
            "SELECT content FROM preview WHERE id=1 AND length(content)<=?1",
            [MAX_BYTES as i64],
            |r| r.get(0),
        )
        .ok()?;
    let (version, roots, mut rows): (u8, (Option<PathBuf>, Option<PathBuf>), Vec<Row>) =
        serde_json::from_slice(&body).ok()?;
    if version != 1 || (&roots.0, &roots.1) != scope(config) || rows.len() > 2 * LIMIT {
        return None;
    }
    rows.retain(|r| {
        r.home_and_path(config).is_some_and(|(home, path)| {
            path.is_file()
                && std::fs::canonicalize(home).ok().is_some_and(|root| {
                    std::fs::canonicalize(&path).is_ok_and(|p| p.starts_with(root))
                })
        })
    });
    (!rows.is_empty()).then_some(rows)
}

pub(crate) fn save(config: &AgentConfig, rows: &[Row]) -> Option<()> {
    let body = serde_json::to_vec(&(1, scope(config), rows)).ok()?;
    let db = db(config)?;
    if rows.is_empty() || body.len() > MAX_BYTES {
        db.execute("DELETE FROM preview", []).ok()?;
    } else {
        db.execute("INSERT INTO preview VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET content=excluded.content WHERE content != excluded.content", [body])
            .ok()?;
    }
    Some(())
}

pub(crate) fn capture(config: &AgentConfig, inner: &Inner) -> Vec<Row> {
    let mut saved = Vec::new();
    for provider in [crate::codex::PROVIDER, crate::claude::PROVIDER] {
        let Some(home) = config.home(provider) else {
            continue;
        };
        let mut roots: Vec<_> = inner
            .catalog
            .values()
            .filter(|d| {
                d.provider == provider
                    && !d.archived
                    && !d.hidden
                    && d.parent_id.is_none()
                    && d.path.starts_with(home)
                    && !inner.desktop_excluded(config, d)
            })
            .collect();
        roots.sort_unstable_by_key(|d| (std::cmp::Reverse(d.meta.updated_unix), &d.id));
        saved.extend(
            roots
                .into_iter()
                .filter_map(|d| {
                    let key = (provider.as_str().to_owned(), d.id.clone());
                    let pinned = inner.sections.pinned.contains(&key);
                    let row = Row {
                        id: key.1,
                        provider: key.0,
                        title: AgentService::title_locked(inner, d)
                            .chars()
                            .take(512)
                            .collect(),
                        updated: d.meta.updated_unix,
                        pinned,
                        source: d.path.strip_prefix(home).ok()?.to_owned(),
                    };
                    row.home_and_path(config)?;
                    Some(row)
                })
                .take(LIMIT),
        );
    }
    saved
}

/// File modification time chooses a few first-pass candidates only. The
/// normal provider readers still determine recency, titles and eligibility.
fn add_recent(changes: &mut discovery::Changes, mut paths: Vec<PathBuf>) {
    paths.sort_by_cached_key(|p| std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()));
    changes.paths.extend(paths.into_iter().take(LIMIT));
}

fn first_paths(config: &AgentConfig, rows: &[Row]) -> discovery::Changes {
    let mut changes = discovery::Changes::default();
    for row in rows {
        if let Some((_, path)) = row.home_and_path(config) {
            changes.paths.insert(path);
        }
    }
    if let Some(home) = &config.codex_home {
        // The paginated history store takes precedence over the rollouts.
        let db = home.join("thread_history_1.sqlite");
        if db.is_file() {
            changes.paths.insert(db);
        } else if !rows.iter().any(|r| r.provider == "codex") {
            add_recent(&mut changes, crate::codex::active_rollouts(home));
        }
    }
    if let Some(home) = &config.claude_home
        && !rows.iter().any(|r| r.provider == "claude")
    {
        add_recent(&mut changes, crate::claude::project_roots(home));
    }
    if changes.is_empty() {
        return discovery::Changes::full();
    }
    // An early desktop row must go through the ordinary ownership check.
    if let Some(home) = &config.orca.home {
        changes
            .paths
            .insert(home.join(crate::orca_ide::identity::DB));
    }
    changes
}

impl AgentService {
    pub(super) fn catalog_preview(&self, inner: &Inner) -> Option<Vec<AgentSession>> {
        let rows = inner.startup.as_ref()?;
        Some(
            rows.iter()
                .filter(|r| {
                    !inner.catalog.contains_key(&r.id) && !self.archive.hides(&r.id, r.updated)
                })
                .map(Row::display)
                .collect(),
        )
    }

    /// Only the catalog can expose these hints. The handler uses one to
    /// decide whether to wait before the normal live authorization check.
    pub fn pending_catalog_label(&self, id: &str) -> Option<AgentSession> {
        let inner = self.inner.lock().unwrap();
        let rows = inner.startup.as_ref()?;
        if inner.catalog.contains_key(id) {
            return None;
        }
        rows.iter()
            .find(|row| row.id == id && !self.archive.hides(id, row.updated))
            .map(Row::display)
    }

    pub(super) async fn first_scan(&self) -> discovery::Changes {
        let Some(rows) = self.inner.lock().unwrap().startup.clone() else {
            return discovery::Changes::full();
        };
        let cfg = self.config.clone();
        tokio::task::spawn_blocking(move || first_paths(&cfg, &rows))
            .await
            .unwrap_or_else(|_| discovery::Changes::full())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Duration};

    const A: &str = "11111111-1111-4111-8111-111111111111";
    const B: &str = "22222222-2222-4222-8222-222222222222";

    fn config(temp: &Path) -> AgentConfig {
        AgentConfig {
            history_cache: Some(temp.join("cache")),
            codex_home: Some(temp.join("codex")),
            claude_home: Some(temp.join("claude")),
            claude_desktop: None,
            deepseek_home: None,
            offline_app_fixtures: true,
            poll: Duration::from_millis(20),
            ..Default::default()
        }
    }

    fn write_source(config: &AgentConfig, id: &str, title: &str) -> PathBuf {
        let folder = config.claude_home.as_ref().unwrap().join("projects/-repo");
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join(format!("{id}.jsonl"));
        let text = serde_json::json!({"type":"user","message":{"role":"user","content":"private transcript body"}});
        let name = serde_json::json!({"type":"custom-title","customTitle":title});
        fs::write(&path, format!("{text}\n{name}\n")).unwrap();
        path
    }

    #[tokio::test]
    async fn restart_previews_before_first_poll_then_reconciles_and_discovers_new_roots() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config(temp.path());
        write_source(&cfg, A, "Saved name");
        let cold = AgentService::start(cfg.clone());
        assert!(cold.catalog_snapshot().preview.unwrap().is_empty());
        cold.rescan().await;
        assert_eq!(restore(&cfg).unwrap()[0].title, "Saved name");
        let bytes = fs::read(temp.path().join("cache/catalog/first-page.sqlite")).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("private transcript body"));

        // No yield: the new service's poll loop cannot have started yet.
        write_source(&cfg, A, "Renamed");
        write_source(&cfg, B, "New root");
        let warm = AgentService::start(cfg);
        let watch = warm.watch_catalog();
        let (generation, snapshot) = warm.watched_catalog(&watch);
        assert!(snapshot.sessions.is_empty());
        let preview = snapshot.preview.as_ref().unwrap();
        assert_eq!(preview.len(), 1);
        let label = &preview[0];
        assert_eq!(label.title, "Saved name");
        assert!(label.read_only && !label.process_endable && label.cwd.is_empty());
        assert_eq!(label.controller, "none");
        assert!(warm.session(A).is_none() && warm.session_provider(A).is_none());
        let first = first_paths(
            &warm.config,
            warm.inner.lock().unwrap().startup.as_ref().unwrap(),
        );
        assert!(!first.full);
        assert_eq!(first.paths.len(), 1);
        let mut events = warm.subscribe();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                events.recv().await.unwrap();
                let (newer, live) = warm.watched_catalog(&watch);
                if newer > generation && live.preview.is_none() {
                    assert!(
                        live.sessions
                            .iter()
                            .any(|s| s.id == A && s.title == "Renamed")
                    );
                    if live.sessions.iter().any(|s| s.id == B) {
                        break;
                    }
                }
            }
        })
        .await
        .expect("new files should arrive in the background");
    }

    #[tokio::test]
    async fn cache_misses_on_changed_root_missing_file_malformed_data_and_empty_catalog() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config(temp.path());
        let path = write_source(&cfg, A, "Cached");
        let agent = AgentService::start(cfg.clone());
        agent.rescan().await;
        let rows = restore(&cfg).unwrap();
        let mut other = cfg.clone();
        other.claude_home = Some(temp.path().join("other"));
        assert!(restore(&other).is_none());
        let mut invalid = rows.clone();
        invalid[0].source = PathBuf::from(format!("projects/../projects/-repo/{A}.jsonl"));
        save(&cfg, &invalid).unwrap();
        assert!(restore(&cfg).is_none());
        db(&cfg)
            .unwrap()
            .execute("UPDATE preview SET content=x'ff'", [])
            .unwrap();
        assert!(restore(&cfg).is_none());
        save(&cfg, &rows).unwrap();
        fs::remove_file(path).unwrap();
        assert!(restore(&cfg).is_none());
        agent.rescan().await;
        write_source(&cfg, A, "New");
        assert!(restore(&cfg).is_none());
    }

    #[tokio::test]
    async fn codex_preview_has_a_bounded_number_of_independent_roots() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config(temp.path());
        let dir = cfg.codex_home.as_ref().unwrap().join("sessions/2026/01/01");
        fs::create_dir_all(&dir).unwrap();
        for n in 0..LIMIT + 3 {
            let id = format!("11111111-1111-4111-8111-{n:012}");
            let meta =
                serde_json::json!({"type":"session_meta","payload":{"id":id,"cwd":"/workspace"}});
            fs::write(
                dir.join(format!("rollout-2026-01-01T10-00-00-{id}.jsonl")),
                format!("{meta}\n"),
            )
            .unwrap();
        }
        let service = AgentService::start(cfg.clone());
        service.rescan().await;
        let rows = restore(&cfg).unwrap();
        assert_eq!(rows.len(), LIMIT);
        assert!(rows.iter().all(|r| r.provider == "codex"));
        let warm = AgentService::start(cfg);
        assert_eq!(
            first_paths(&warm.config, &rows)
                .paths
                .iter()
                .filter(|p| p.extension().is_some_and(|s| s == "jsonl"))
                .count(),
            LIMIT
        );
    }
}
