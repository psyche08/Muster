//! File watching over the providers' homes.

use crate::*;

/// Coalesce paths before waking the loop so a full channel cannot lose changes.
pub(crate) fn watch_homes(
    config: &AgentConfig,
    tx: mpsc::Sender<()>,
    pending: Arc<Mutex<discovery::Changes>>,
) -> (Option<notify::RecommendedWatcher>, bool) {
    use notify::event::EventKind;
    use notify::{RecursiveMode, Watcher};
    let roots = [
        (config.codex_home.clone(), RecursiveMode::NonRecursive),
        (
            config.codex_home.as_ref().map(|h| h.join("sessions")),
            RecursiveMode::Recursive,
        ),
        (
            config
                .codex_home
                .as_ref()
                .map(|h| h.join("archived_sessions")),
            RecursiveMode::Recursive,
        ),
        (
            config.claude_home.as_ref().map(|h| h.join("projects")),
            RecursiveMode::Recursive,
        ),
        (config.claude_desktop.clone(), RecursiveMode::Recursive),
        (
            config
                .claude_desktop
                .as_ref()
                .and_then(|p| p.parent())
                .map(|p| p.join("Local Storage/leveldb")),
            RecursiveMode::Recursive,
        ),
        (config.catdesk_home.clone(), RecursiveMode::Recursive),
        // Not all of ~/.dsh: its profiles hold installed packages.
        (
            config.deepseek_home.as_ref().map(|h| h.join("sessions")),
            RecursiveMode::Recursive,
        ),
        (
            config.deepseek_home.as_ref().map(|h| h.join("storages")),
            RecursiveMode::Recursive,
        ),
    ];
    let aliases: Vec<_> = roots
        .iter()
        .filter_map(|(root, _)| root.as_ref())
        .map(|root| (discovery::canonical_path(root), root.clone()))
        .collect();
    let watched_config = config.clone();
    let watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        let mut changes = match result {
            Ok(event) if event.need_rescan() => discovery::Changes::full(),
            Ok(event)
                if matches!(
                    event.kind,
                    EventKind::Create(_)
                        | EventKind::Remove(_)
                        | EventKind::Modify(_)
                        | EventKind::Any
                        | EventKind::Other
                ) =>
            {
                if event.paths.is_empty() {
                    discovery::Changes::full()
                } else {
                    discovery::Changes {
                        paths: event
                            .paths
                            .into_iter()
                            .flat_map(|path| {
                                let path = discovery::canonical_path(&path);
                                aliases.iter().filter_map(move |(canonical, configured)| {
                                    if let Ok(relative) = path.strip_prefix(canonical) {
                                        Some(configured.join(relative))
                                    } else if canonical.starts_with(&path) {
                                        Some(configured.clone())
                                    } else {
                                        None
                                    }
                                })
                            })
                            .filter(|p| {
                                !p.file_name()
                                    .is_some_and(|n| n.to_string_lossy().ends_with("-shm"))
                            })
                            .collect(),
                        full: false,
                    }
                }
            }
            Ok(_) => return,
            Err(error) => {
                log::warn!("session watcher lost coverage: {error}");
                discovery::Changes::full()
            }
        };
        changes.retain_relevant(&watched_config);
        if !changes.is_empty() {
            pending.lock().unwrap().merge(changes);
            let _ = tx.try_send(());
        }
    });
    let mut watcher = match watcher {
        Ok(watcher) => watcher,
        Err(error) => {
            log::info!("file watcher unavailable, polling only: {error}");
            return (None, false);
        }
    };
    let mut complete = true;
    for (root, mode) in roots {
        let Some(mut root) = root else { continue };
        let mut mode = mode;
        if !root.is_dir() {
            if let Some(parent) = root.parent().filter(|p| p.is_dir()) {
                root = parent.to_owned();
                mode = RecursiveMode::Recursive;
            } else {
                complete = false;
                continue;
            }
        }
        match watcher.watch(&root, mode) {
            Ok(()) => {
                log::info!("watching {}", root.display());
            }
            Err(error) => {
                complete = false;
                log::info!("watch {}: {error}", root.display());
            }
        }
    }
    (Some(watcher), complete)
}
