//! Discovering sessions and refreshing the catalog.

use crate::*;

impl AgentService {
    /// Refresh the native title on entry without waiting for history parsing or
    /// scanning unrelated transcripts. Missing native names retain the fallback.
    pub async fn refresh_session_metadata(&self, id: &str) {
        // Serialize targeted reads with each other, independently of slow scans.
        let _refresh = self.metadata_lock.lock().await;
        let Some(source) = self.inner.lock().unwrap().catalog.get(id).cloned() else {
            return;
        };
        let config = self.config.clone();
        let expected = source.clone();
        let target = id.to_owned();
        let Ok((title, time)) = tokio::task::spawn_blocking(move || {
            let title = sections::native_title(&config, source.provider.as_str(), &target);
            let time = if codex_history::is(&source) {
                codex_history::last_message_time(&source.path, &target).ok()
            } else if source.provider.file_transcripts() {
                recency::last_message_time_scoped(
                    &source.path,
                    source.provider,
                    source.parent_id.is_some(),
                )
                .ok()
            } else {
                None
            };
            (title, time)
        })
        .await
        else {
            return;
        };
        let state = {
            let mut inner = self.inner.lock().unwrap();
            let Some(current) = inner
                .catalog
                .get_mut(id)
                .filter(|d| d.provider == expected.provider && d.path == expected.path)
            else {
                return;
            };
            if let Some(time) = time {
                current.meta.updated_unix = time;
            }
            if let Some(title) = title {
                inner
                    .sections
                    .titles
                    .insert((expected.provider.as_str().into(), id.into()), title);
            }
            inner.metadata_generation = inner.metadata_generation.wrapping_add(1);
            Self::project_locked(&inner, id)
        };
        if let Some(state) = state {
            let _ = self.events.send(Event::State(state));
            let _ = self.events.send(Event::ListChanged);
        }
    }

    pub(crate) fn scan_all(
        config: &AgentConfig,
        archive: &muster_archive::Archive,
        cache: &HashMap<String, Discovered>,
        heads: &Mutex<(codex::Heads, claude::Heads)>,
        sources: &Mutex<discovery::Sources>,
        changes: &discovery::Changes,
    ) -> Vec<Discovered> {
        let mut out = sources
            .lock()
            .unwrap()
            .update(config, &mut heads.lock().unwrap(), changes);
        if let Some(root) = &config.claude_desktop {
            let mut found: Vec<_> = out
                .iter()
                .filter(|r| r.provider == Provider::Claude)
                .cloned()
                .collect();
            claude::apply_desktop_relationships(root, &mut found);
            let (known, archived) = claude::desktop_sessions(root);
            for d in &mut found {
                if archived.contains(&d.id) {
                    d.archived = true;
                    d.meta.archived = true;
                }
                d.muster_archivable = d.launch != "desktop" && !known.contains(&d.id);
            }
            out.retain(|r| r.provider != Provider::Claude);
            out.extend(found);
        } else {
            for d in out.iter_mut().filter(|d| d.provider == Provider::Claude) {
                d.muster_archivable = d.launch != "desktop";
            }
        }
        // Codex lists interactive threads, CLI ones included; `codex exec`
        // runs are never in its sidebar.
        for d in out.iter_mut().filter(|d| d.provider == Provider::Codex) {
            d.muster_archivable = d.launch == "exec";
        }
        for d in out
            .iter_mut()
            .filter(|d| d.muster_archivable && !d.archived)
        {
            if archive.hides(&d.id, d.modified_unix()) {
                d.archived = true;
                d.meta.archived = true;
            }
        }
        for d in &mut out {
            if !d.provider.file_transcripts() || codex_history::is(d) {
                // The store reports its own titles and message times; no file
                // to scan. Keep a project directory the running app reported,
                // and a title a viewer read when the app keeps none.
                if let Some(known) = cache.get(&d.id) {
                    if d.meta.cwd.as_os_str().is_empty() {
                        d.meta.cwd = known.meta.cwd.clone();
                    }
                    if d.meta.title.starts_with("session ")
                        && !known.meta.title.starts_with("session ")
                    {
                        d.meta.title = known.meta.title.clone();
                        d.custom_title = known.custom_title;
                    }
                }
                continue;
            }
            let known = cache.get(&d.id).filter(|known| known.path == d.path);
            let unchanged = known.filter(|k| k.modified == d.modified && k.size == d.size);
            d.meta.updated_unix = match unchanged {
                Some(known) => known.meta.updated_unix,
                None => {
                    recency::last_message_time_scoped(&d.path, d.provider, d.parent_id.is_some())
                        .unwrap_or(0)
                }
            };
            match d.provider {
                // Codex names come from its session index, read every scan.
                // Keep a title a viewer refined (first prompt) when it has none.
                Provider::Codex => {
                    if let Some(known) = cache.get(&d.id)
                        && d.meta.title.starts_with("session ")
                        && !known.meta.title.starts_with("session ")
                    {
                        d.meta.title = known.meta.title.clone();
                    }
                }
                // A Claude name lives in its transcript, and the head holds
                // only the first one. Start from what a scan or a viewer last
                // knew about this file, then look for a later rename.
                Provider::Claude => {
                    if let Some(known) = unchanged {
                        d.meta.title = known.meta.title.clone();
                        d.custom_title = known.custom_title;
                        continue;
                    }
                    let mut prior = (d.meta.title.clone(), d.custom_title);
                    if let Some(known) = known
                        && !(d.custom_title && !known.custom_title)
                        && !known.meta.title.starts_with("session ")
                    {
                        prior = (known.meta.title.clone(), known.custom_title);
                    }
                    (d.meta.title, d.custom_title) = claude::refreshed_title(&d.path, prior);
                }
                Provider::Catdesk | Provider::Deepseek => {}
            }
        }
        out
    }

    /// Rescans the transcript roots now.
    pub async fn rescan(&self) {
        self.refresh_sources(discovery::Changes::full()).await;
    }

    pub(crate) async fn refresh_sources(&self, changes: discovery::Changes) {
        // An older filesystem scan must never overwrite a newer native change.
        let _scan = self.scan_lock.lock().await;
        let config = self.config.clone();
        let (cache, metadata_generation, previous_sections) = {
            let inner = self.inner.lock().unwrap();
            (
                inner.catalog.clone(),
                inner.metadata_generation,
                inner.sections.clone(),
            )
        };
        let heads = self.heads.clone();
        let sources = self.sources.clone();
        let archive = self.archive.clone();
        let Ok((found, mut sections)) = tokio::task::spawn_blocking(move || {
            (
                Self::scan_all(&config, &archive, &cache, &heads, &sources, &changes),
                if changes.metadata_changed(&config) {
                    sections::read_changed(&config, &changes, &previous_sections)
                } else {
                    previous_sections
                },
            )
        })
        .await
        else {
            return;
        };
        let (changed, replaced) = {
            let mut inner = self.inner.lock().unwrap();
            // Desktop resumes may create multiple rollout files for one ID.
            // Directory iteration order must not select an obsolete segment.
            let mut new_catalog: HashMap<String, Discovered> = HashMap::new();
            for d in found {
                let rank = |d: &Discovered| (d.meta.updated_unix, d.modified, d.path.clone());
                if new_catalog
                    .get(&d.id)
                    .is_none_or(|old| rank(&d) > rank(old))
                {
                    new_catalog.insert(d.id.clone(), d);
                }
            }
            for (id, d) in new_catalog.iter_mut() {
                if d.meta.cwd.as_os_str().is_empty()
                    && let Some(project) = inner.projects.get(id)
                {
                    d.meta.cwd = project.clone();
                }
            }
            if inner.metadata_generation != metadata_generation {
                for (id, d) in &mut new_catalog {
                    if let Some(current) = inner.catalog.get(id)
                        && current.provider == d.provider
                        && current.path == d.path
                        && current.modified == d.modified
                        && current.size == d.size
                    {
                        d.meta.updated_unix = current.meta.updated_unix;
                    }
                }
            }
            sections.retain_unavailable(&inner.sections);
            // A sidebar can expose only the active Claude account. Retain a
            // UUID title refreshed on entry until that source supplies a newer
            // label; never replace it with a transcript's first user message.
            for (key, title) in &inner.sections.titles {
                if new_catalog.contains_key(&key.1) {
                    if inner.metadata_generation != metadata_generation {
                        sections.titles.insert(key.clone(), title.clone());
                    } else {
                        sections
                            .titles
                            .entry(key.clone())
                            .or_insert_with(|| title.clone());
                    }
                }
            }
            let changed = sections != inner.sections
                || new_catalog.len() != inner.catalog.len()
                || new_catalog.iter().any(|(id, d)| {
                    inner.catalog.get(id).is_none_or(|old| {
                        old.meta.title != d.meta.title
                            || old.meta.updated_unix != d.meta.updated_unix
                            || old.meta.cwd != d.meta.cwd
                            || old.path != d.path
                            || old.modified != d.modified
                            || old.size != d.size
                            || old.archived != d.archived
                            || old.parent_id != d.parent_id
                            || old.relation != d.relation
                    })
                });
            let replaced: Vec<_> = new_catalog
                .iter()
                .filter_map(|(id, d)| {
                    inner
                        .catalog
                        .get(id)
                        .filter(|old| old.path != d.path)
                        .map(|_| id.clone())
                })
                .collect();
            for id in &replaced {
                inner.open.remove(id);
            }
            inner.catalog = new_catalog;
            inner.sections = sections;
            (changed, replaced)
        };
        for session in replaced {
            let _ = self.events.send(Event::Reset { session });
        }
        if changed {
            let _ = self.events.send(Event::ListChanged);
        }
    }
}
