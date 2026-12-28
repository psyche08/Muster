//! Filesystem invalidation for the read-only session catalog. File events carry
//! paths, not session authority. Shared stores invalidate their own snapshot.
use crate::{AgentConfig, model::Provider, provider::ScanState, viewer::Discovered};
use std::{
    collections::{BTreeSet, HashSet},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// FSEvents uses physical paths (for example /private/var), while callers may
/// configure symlink aliases. Resolve the existing ancestor even after deletion.
pub(crate) fn canonical_path(path: &Path) -> PathBuf {
    for ancestor in path.ancestors() {
        if let Ok(canonical) = std::fs::canonicalize(ancestor) {
            if let Ok(relative) = path.strip_prefix(ancestor) {
                return canonical.join(relative);
            }
        }
    }
    path.to_owned()
}

#[derive(Clone, Default)]
pub(crate) struct Changes {
    pub full: bool,
    pub paths: BTreeSet<PathBuf>,
}
impl Changes {
    pub fn full() -> Self {
        Self {
            full: true,
            ..Default::default()
        }
    }
    pub fn is_empty(&self) -> bool {
        !self.full && self.paths.is_empty()
    }
    pub fn merge(&mut self, other: Self) {
        self.full |= other.full;
        if !self.full {
            self.paths.extend(other.paths);
        }
        // A lost/oversized batch is explicit recovery, never silent loss.
        if self.paths.len() > 4096 {
            self.full = true;
        }
        if self.full {
            self.paths.clear();
        }
    }
    pub fn metadata_changed(&self, config: &AgentConfig) -> bool {
        self.full
            || Provider::all().any(|provider| provider.driver().metadata_changed(config, self))
    }
    pub fn provider_metadata_changed(&self, config: &AgentConfig, provider: &str) -> bool {
        self.full
            || Provider::parse(provider)
                .is_some_and(|provider| provider.driver().metadata_changed(config, self))
    }
    pub fn watch_root_changed(&self, config: &AgentConfig) -> bool {
        let roots: Vec<PathBuf> = Provider::all()
            .flat_map(|provider| provider.driver().watch_roots(config))
            .map(|root| root.path)
            .collect();
        self.paths
            .iter()
            .any(|path| roots.iter().any(|root| root.starts_with(path)))
    }
    pub fn retain_relevant(&mut self, config: &AgentConfig) {
        if self.full {
            return;
        }
        self.paths.retain(|path| {
            if path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().ends_with("-shm"))
            {
                return false;
            }
            let one = Self {
                full: false,
                paths: [path.clone()].into(),
            };
            one.metadata_changed(config)
                || Provider::all().any(|provider| provider.driver().sessions_changed(config, &one))
        });
    }
    pub fn touches(&self, path: &Path) -> bool {
        self.full
            || self
                .paths
                .iter()
                .any(|p| p.starts_with(path) || path.starts_with(p))
    }
}

/// The rows every scan keeps, and what the drivers keep between scans.
#[derive(Default)]
pub(crate) struct Sources {
    rows: Vec<Discovered>,
    state: ScanState,
    pub(crate) tails: crate::recency::TailCache,
}
/// Only for evicting head and tail cache entries. Borrow the exact OS
/// strings for this pass. A different spelling can only force a reread.
pub(crate) type LivePaths<'a> = HashSet<&'a std::ffi::OsStr>;

impl Sources {
    pub fn update(&mut self, config: &AgentConfig, changes: &Changes) -> Vec<Discovered> {
        for provider in Provider::all() {
            provider
                .driver()
                .scan(config, changes, &mut self.rows, &mut self.state);
        }
        let paths: LivePaths = self.rows.iter().map(|r| r.path.as_os_str()).collect();
        for provider in Provider::all() {
            provider.driver().retain(&mut self.state, &paths);
        }
        self.tails.retain(&paths);
        // Keep all source candidates so deleting the newest one exposes an
        // older segment; each driver chooses what its output lists.
        let mut rows = self.rows.clone();
        for provider in Provider::all() {
            provider.driver().listed(config, &mut rows);
        }
        rows
    }

    /// The paths to treat as changed now because a driver asked to look
    /// again at this time.
    pub fn due(&mut self, config: &AgentConfig) -> Vec<PathBuf> {
        Provider::all()
            .filter_map(|provider| provider.driver().due(config, &mut self.state))
            .collect()
    }
}

pub(crate) fn store_changed(changes: &Changes, home: &Path, name: &str) -> bool {
    [name.to_owned(), format!("{name}-wal")]
        .iter()
        .any(|n| changes.touches(&home.join(n)))
}

/// What changes when an SQLite store does: a write lands in the WAL first
/// and reaches the main file only at a checkpoint, so both count.
pub(crate) fn sqlite_stamp(db: &Path) -> std::io::Result<(SystemTime, u64)> {
    let main = std::fs::metadata(db)?;
    let mut modified = main.modified().unwrap_or(UNIX_EPOCH);
    let mut len = main.len();
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    if let Ok(wal) = std::fs::metadata(PathBuf::from(wal)) {
        modified = modified.max(wal.modified().unwrap_or(UNIX_EPOCH));
        len = len.wrapping_add(wal.len());
    }
    Ok((modified, len))
}
pub(crate) fn scoped_paths(changes: &Changes, roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut paths = BTreeSet::new();
    for root in roots {
        if changes.full {
            paths.insert(root.clone());
            continue;
        }
        for path in &changes.paths {
            if path.starts_with(root) {
                paths.insert(path.clone());
            } else if root.starts_with(path) {
                paths.insert(root.clone());
            }
        }
    }
    let mut minimal: Vec<PathBuf> = Vec::new();
    for path in paths {
        if !minimal.iter().any(|p| path.starts_with(p)) {
            minimal.push(path);
        }
    }
    minimal
}
pub(crate) fn replace_paths(
    rows: &mut Vec<Discovered>,
    provider: Provider,
    paths: &[PathBuf],
    found: Vec<Discovered>,
) {
    rows.retain(|r| r.provider != provider || !paths.iter().any(|p| r.path.starts_with(p)));
    rows.extend(found);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config(root: &Path) -> AgentConfig {
        AgentConfig {
            codex_home: Some(root.join("codex")),
            claude_home: Some(root.join("claude")),
            claude_desktop: None,
            deepseek_home: None,
            orca: Default::default(),
            ..Default::default()
        }
    }
    fn change(path: &Path) -> Changes {
        Changes {
            full: false,
            paths: [path.to_owned()].into(),
        }
    }
    fn claude_file(path: &Path, title: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            format!(
                "{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":\"{title}\"}}}}\n"
            ),
        )
        .unwrap();
    }
    #[test]
    fn sqlite_wal_and_native_metadata_are_relevant_but_runtime_noise_is_not() {
        let temp = tempfile::tempdir().unwrap();
        let mut cfg = config(temp.path());
        cfg.claude_desktop = Some(temp.path().join("desktop/claude-code-sessions"));
        let home = cfg.codex_home.as_ref().unwrap();
        for name in [
            "state_5.sqlite-wal",
            "thread_history_1.sqlite-wal",
            "session_index.jsonl",
            ".codex-global-state.json",
            ".codex-global-state.sqlite",
            ".codex-global-state.sqlite-wal",
        ] {
            let mut c = change(&home.join(name));
            c.retain_relevant(&cfg);
            assert!(!c.is_empty(), "{name}");
        }
        for name in [
            "state_5.sqlite-shm",
            ".codex-global-state.sqlite-shm",
            "logs/app.log",
            "shell_snapshots/current",
        ] {
            let mut c = change(&home.join(name));
            c.retain_relevant(&cfg);
            assert!(c.is_empty(), "{name}");
        }
        assert!(
            change(&temp.path().join("desktop/Local Storage/leveldb/000001.log"))
                .metadata_changed(&cfg)
        );
        assert!(!change(&home.join("sessions/day/rollout.jsonl")).metadata_changed(&cfg));
        assert!(change(&home.join("sessions")).watch_root_changed(&cfg));
    }

    #[cfg(unix)]
    #[test]
    fn event_aliases_remain_stable_when_the_notified_file_has_been_deleted() {
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let alias = temp.path().join("alias");
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        std::fs::write(real.join("transcript"), "text").unwrap();
        let before = canonical_path(&alias.join("transcript"));
        std::fs::remove_file(real.join("transcript")).unwrap();
        assert_eq!(canonical_path(&alias.join("transcript")), before);
        assert_eq!(before, canonical_path(&real).join("transcript"));
    }

    #[test]
    fn claude_conversations_in_orcas_own_config_folder_are_listed_beside_the_hosts() {
        let temp = tempfile::tempdir().unwrap();
        let mut cfg = config(temp.path());
        let orca = temp.path().join("orca-claude");
        cfg.orca_claude_home = Some(orca.clone());
        let own = cfg.claude_home.as_ref().unwrap().join("projects");
        let a = own.join("alpha/11111111-1111-4111-8111-111111111111.jsonl");
        let b = orca.join("projects/beta/22222222-2222-4222-8222-222222222222.jsonl");
        claude_file(&a, "host");
        claude_file(&b, "orca");
        let mut sources = Sources::default();
        let rows = sources.update(&cfg, &Changes::full());
        let mut found: Vec<_> = rows.iter().map(|r| r.path.clone()).collect();
        found.sort();
        assert_eq!(found, vec![a.clone(), b.clone()]);
        assert!(cfg.in_orca_claude_home(&b));
        assert!(!cfg.in_orca_claude_home(&a));

        // A change in Orca's folder is relevant and rescans only that file.
        let c = orca.join("projects/beta/33333333-3333-4333-8333-333333333333.jsonl");
        claude_file(&c, "orca new");
        let mut changed = change(&c);
        changed.retain_relevant(&cfg);
        assert!(!changed.is_empty());
        let rows = sources.update(&cfg, &changed);
        assert_eq!(rows.len(), 3);
        assert!(change(&orca.join("projects")).watch_root_changed(&cfg));

        // The same folder as the host's own is scanned once.
        cfg.orca_claude_home = cfg.claude_home.clone();
        let rows = Sources::default().update(&cfg, &Changes::full());
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn deleting_a_claude_duplicate_recovers_the_other_project_source() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config(temp.path());
        let root = cfg.claude_home.as_ref().unwrap().join("projects");
        let name = "11111111-1111-4111-8111-111111111111.jsonl";
        let a = root.join("alpha").join(name);
        let b = root.join("beta").join(name);
        claude_file(&a, "alpha");
        claude_file(&b, "beta");
        let mut sources = Sources::default();
        let initial = sources.update(&cfg, &Changes::full());
        assert_eq!(initial.len(), 1);
        let chosen = initial[0].path.clone();
        std::fs::remove_file(&chosen).unwrap();
        let remaining = sources.update(&cfg, &change(&chosen));
        assert_eq!(remaining.len(), 1);
        assert_ne!(remaining[0].path, chosen);
    }

    #[test]
    fn updates_only_changed_sources_and_handles_move_delete_and_new_directory() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config(temp.path());
        let root = cfg.claude_home.as_ref().unwrap().join("projects");
        let a = root.join("alpha/11111111-1111-4111-8111-111111111111.jsonl");
        let b = root.join("beta/22222222-2222-4222-8222-222222222222.jsonl");
        claude_file(&a, "alpha");
        claude_file(&b, "beta");
        let mut sources = Sources::default();
        assert_eq!(sources.update(&cfg, &Changes::full()).len(), 2);
        // A path event must not read a different source, even if that file changed.
        claude_file(&a, "alpha changed");
        claude_file(&b, "beta unseen");
        let rows = sources.update(&cfg, &change(&a));
        assert_eq!(
            rows.iter().find(|r| r.path == a).unwrap().meta.title,
            "alpha changed"
        );
        assert_eq!(
            rows.iter().find(|r| r.path == b).unwrap().meta.title,
            "beta"
        );
        let moved = root.join("gamma").join(a.file_name().unwrap());
        std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
        std::fs::rename(&a, &moved).unwrap();
        let mut changes = change(&a);
        changes.merge(change(moved.parent().unwrap()));
        let rows = sources.update(&cfg, &changes);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|r| r.path == moved));
        std::fs::remove_dir_all(moved.parent().unwrap()).unwrap();
        let rows = sources.update(&cfg, &change(moved.parent().unwrap()));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, b);
        // Explicit lost-event recovery repairs the unreported edit.
        let rows = sources.update(&cfg, &Changes::full());
        assert_eq!(rows[0].meta.title, "beta unseen");
    }
    #[test]
    fn transcript_write_does_not_walk_other_codex_sources_and_delete_keeps_duplicate() {
        let temp = tempfile::tempdir().unwrap();
        let cfg = config(temp.path());
        let home = cfg.codex_home.as_ref().unwrap();
        let id = "11111111-1111-4111-8111-111111111111";
        let a = home.join(format!("sessions/day-a/rollout-{id}.jsonl"));
        let b = home.join(format!("sessions/day-b/rollout-{id}.jsonl"));
        let write = |path: &Path, title: &str| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\"}}}}\n{{\"type\":\"turn_context\",\"payload\":{{}}}}\n{{\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"{title}\"}}]}}}}\n")).unwrap();
        };
        write(&a, "older");
        write(&b, "newer");
        let mut sources = Sources::default();
        assert_eq!(sources.update(&cfg, &Changes::full()).len(), 2);
        write(&a, "changed");
        write(&b, "unreported");
        let rows = sources.update(&cfg, &change(&a));
        assert_eq!(
            rows.iter().find(|r| r.path == b).unwrap().meta.title,
            "newer"
        );
        std::fs::remove_file(&a).unwrap();
        let rows = sources.update(&cfg, &change(&a));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, b);
        std::fs::write(
            home.join("session_index.jsonl"),
            format!("{{\"id\":\"{id}\",\"thread_name\":\"renamed\"}}\n"),
        )
        .unwrap();
        let rows = sources.update(&cfg, &change(&home.join("session_index.jsonl")));
        assert_eq!(rows[0].meta.title, "renamed");
    }
    #[tokio::test]
    async fn runtime_codex_needs_its_local_link_and_keeps_home_precedence() {
        use crate::orca_ide::identity::{
            self,
            tests::{link, record},
        };
        let temp = tempfile::tempdir().unwrap();
        let mut cfg = config(temp.path());
        let own = cfg.codex_home.clone().unwrap();
        let orca = temp.path().join("orca");
        let runtime = orca.join("codex-runtime-home/home");
        let private = temp.path().join("isolated");
        cfg.orca.home = Some(orca.clone());
        cfg.orca_codex_home = Some(private.clone());
        cfg.orca_runtime_codex_home = Some(runtime.clone());
        let id = "33333333-3333-4333-8333-333333333333";
        let write = |home: &Path, title: &str| {
            let path = home.join(format!("sessions/day/rollout-{id}.jsonl"));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let head = serde_json::json!({"type":"session_meta","payload":{"id":id,"cwd":title,"source":"cli","originator":"codex_cli_rs"}});
            std::fs::write(&path, format!("{head}\n")).unwrap();
            path
        };
        let db = record(&orca);
        link(&db, "other-provider", "claude", id, "local");
        link(&db, "other-host", "codex", id, "remote");
        let path = write(&runtime, "/runtime");
        let mut event = change(&path);
        event.retain_relevant(&cfg);
        assert!(!event.is_empty());
        let agent = crate::AgentService::start(cfg.clone());
        agent.rescan().await;
        assert!(agent.session(id).is_none());
        link(&db, "local-agent", "codex", id, "local");
        let mut wal = change(&orca.join(format!("{}-wal", identity::DB)));
        wal.retain_relevant(&cfg);
        assert!(!wal.is_empty());
        agent.refresh_sources(wal).await;
        assert_eq!(agent.session(id).unwrap().cwd, "/runtime");
        assert!(agent.orca_only(id));
        assert!(agent.require_desktop_input(id).is_err());
        let isolated = write(&private, "/private-cli");
        agent.refresh_sources(change(&isolated)).await;
        assert_eq!(agent.session(id).unwrap().cwd, "/private-cli");
        let primary = write(&own, "/original");
        agent.refresh_sources(change(&primary)).await;
        assert_eq!(agent.session(id).unwrap().cwd, "/original");
        assert!(agent.orca_only(id));
        for file in [&primary, &isolated] {
            std::fs::remove_file(file).unwrap();
            agent.refresh_sources(change(file)).await;
        }
        assert_eq!(agent.session(id).unwrap().cwd, "/runtime");
    }

    #[test]
    fn isolated_codex_titles_wal_and_deletes_stay_in_their_home() {
        let temp = tempfile::tempdir().unwrap();
        let mut cfg = config(temp.path());
        let own = cfg.codex_home.clone().unwrap();
        let isolated = temp.path().join("isolated");
        cfg.orca_codex_home = Some(isolated.clone());
        let a = "11111111-1111-4111-8111-111111111111";
        let b = "22222222-2222-4222-8222-222222222222";
        for (home, id) in [(&own, a), (&isolated, b)] {
            std::fs::create_dir_all(home).unwrap();
            let db = rusqlite::Connection::open(home.join("state_5.sqlite")).unwrap();
            db.execute_batch("CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,updated_at INTEGER,source TEXT,thread_source TEXT,originator TEXT,history_mode TEXT,attached_thread_parent_id TEXT,archived INTEGER);").unwrap();
            db.execute("INSERT INTO threads VALUES(?1,'Initial','/work',10,'cli','user','codex','paginated',NULL,0)",[id]).unwrap();
            let hist = rusqlite::Connection::open(home.join("thread_history_1.sqlite")).unwrap();
            hist.execute_batch("CREATE TABLE thread_items(thread_id TEXT,turn_id TEXT,item_id TEXT,item_json TEXT,created_at_ms INTEGER,rollout_ordinal INTEGER,item_type TEXT);").unwrap();
            hist.execute(
                "INSERT INTO thread_items VALUES(?1,'turn','item','{}',1000,1,'userMessage')",
                [id],
            )
            .unwrap();
        }
        let mut sources = Sources::default();
        assert_eq!(sources.update(&cfg, &Changes::full()).len(), 2);
        let index = isolated.join("session_index.jsonl");
        std::fs::write(&index, format!("{{\"id\":\"{a}\",\"thread_name\":\"wrong\"}}\n{{\"id\":\"{b}\",\"thread_name\":\"separate\"}}\n")).unwrap();
        let rows = sources.update(&cfg, &change(&index));
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows.iter().find(|r| r.id == a).unwrap().meta.title,
            "Initial"
        );
        assert_eq!(
            rows.iter().find(|r| r.id == b).unwrap().meta.title,
            "separate"
        );
        let db = rusqlite::Connection::open(isolated.join("state_5.sqlite")).unwrap();
        db.execute("UPDATE threads SET id=?1", [a]).unwrap();
        let mut wal = change(&isolated.join("state_5.sqlite-wal"));
        wal.retain_relevant(&cfg);
        assert!(!wal.is_empty());
        let rows = sources.update(&cfg, &wal);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].path.starts_with(&own));
        db.execute("DELETE FROM threads", []).unwrap();
        assert_eq!(sources.update(&cfg, &wal).len(), 1);
        cfg.orca_codex_home = Some(own.clone());
        assert_eq!(Sources::default().update(&cfg, &Changes::full()).len(), 1);
    }

    #[test]
    fn bursts_coalesce_without_losing_paths_and_overflow_requests_recovery() {
        let mut changes = Changes::default();
        for i in 0..100 {
            changes.merge(change(Path::new(&format!("/synthetic/{i}"))));
        }
        assert_eq!(changes.paths.len(), 100);
        assert!(!changes.full);
        changes.merge(change(Path::new("/synthetic/1")));
        assert_eq!(changes.paths.len(), 100);
        for i in 100..4100 {
            changes.merge(change(Path::new(&format!("/synthetic/{i}"))));
        }
        assert!(changes.full);
        assert!(changes.paths.is_empty());
    }
}
