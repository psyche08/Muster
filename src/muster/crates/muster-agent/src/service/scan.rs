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
        if app_rpc::is(&source) {
            return;
        }
        let expected = source.clone();
        let target = id.to_owned();
        let Ok((title, time)) = tokio::task::spawn_blocking(move || {
            let title = if let Some(home) = config.orca_codex_source(&source.path) {
                sections::codex_title_in(home, &target)
            } else {
                sections::native_title(&config, source.provider.as_str(), &target)
            };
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
            let _ = self.events.send(Event::State(Box::new(state)));
            let _ = self.events.send(Event::ListChanged);
        }
    }

    pub(crate) fn scan_all(
        config: &AgentConfig,
        archive: &muster_archive::Archive,
        cache: &HashMap<String, Discovered>,
        sources: &Mutex<discovery::Sources>,
        changes: &discovery::Changes,
    ) -> Vec<Discovered> {
        let mut out = sources.lock().unwrap().update(config, changes);
        for provider in Provider::all() {
            provider.driver().after_scan(config, &mut out);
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
            if recency::child_transcript(d) {
                // A subagent has no worker of its own: its turn is what its
                // transcript recorded, read again only when the file changed.
                d.meta.state = match unchanged.filter(|known| recency::child_transcript(known)) {
                    Some(known) => known.meta.state,
                    None => recency::child_turn(&d.path, d.provider),
                };
            }
            let cached = cache.get(&d.id);
            d.provider
                .driver()
                .refresh_title(d, cached, known, unchanged);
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
        let full = changes.full;
        let (cache, metadata_generation, previous_sections, initial) = {
            let inner = self.inner.lock().unwrap();
            (
                inner.catalog.clone(),
                inner.metadata_generation,
                inner.sections.clone(),
                inner.startup.is_some(),
            )
        };
        let sources = self.sources.clone();
        let archive = self.archive.clone();
        let Ok((found, mut sections, owners)) = tokio::task::spawn_blocking(move || {
            (
                Self::scan_all(&config, &archive, &cache, &sources, &changes),
                if initial {
                    // A targeted first pass still needs the provider's pin and
                    // title metadata. Don't temporarily move pinned sessions.
                    sections::read(&config)
                } else if changes.metadata_changed(&config) {
                    sections::read_changed(&config, &changes, &previous_sections)
                } else {
                    previous_sections
                },
                config
                    .orca
                    .home
                    .as_deref()
                    .filter(|home| discovery::store_changed(&changes, home, orca_ide::identity::DB))
                    .map(orca_ide::identity::owners),
            )
        })
        .await
        else {
            return;
        };
        let (changed, replaced, checkpoint) = {
            let mut inner = self.inner.lock().unwrap();
            // Desktop resumes may create multiple rollout files for one ID.
            // Directory iteration order must not select an obsolete segment.
            let mut new_catalog: HashMap<String, Discovered> = HashMap::new();
            let ownership_changed = owners.is_some_and(|read| inner.orca_owners.merge(read));
            for d in found {
                // Orca can mirror desktop history. A runtime path alone
                // does not prove that the conversation belongs to Orca.
                if d.provider == codex::PROVIDER
                    && self
                        .config
                        .orca_runtime_codex_home
                        .as_ref()
                        .is_some_and(|home| d.path.starts_with(home))
                    && !inner.orca_owners.contains(&d)
                {
                    continue;
                }
                let rank = |d: &Discovered| (d.meta.updated_unix, d.modified, d.path.clone());
                if new_catalog
                    .get(&d.id)
                    .is_none_or(|old| rank(&d) > rank(old))
                {
                    new_catalog.insert(d.id.clone(), d);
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
            // Preserve concurrent app refreshes, never resurrect removed rows from the scan.
            for id in inner.rpc.keys() {
                if let Some(row) = inner.catalog.get(id) {
                    new_catalog.insert(id.clone(), row.clone());
                }
            }
            if !self.config.offline_app_fixtures {
                sections.replace_workspace(&inner.sections);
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
            let changed = ownership_changed
                || sections != inner.sections
                || new_catalog.len() != inner.catalog.len()
                || new_catalog.iter().any(|(id, d)| {
                    inner.catalog.get(id).is_none_or(|old| {
                        old.meta.title != d.meta.title
                            || old.meta.updated_unix != d.meta.updated_unix
                            || old.meta.state != d.meta.state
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
            for d in new_catalog.values() {
                if inner.desktop_excluded(&self.config, d) {
                    inner.discard_desktop(&d.id);
                }
            }
            inner.catalog = new_catalog;
            inner.sections = sections;
            let restored = inner.startup.take().is_some();
            let checkpoint =
                if self.config.history_cache.is_some() && (full || (changed && !restored)) {
                    Some(super::startup::capture(&self.config, &inner))
                } else {
                    None
                };
            (changed || restored, replaced, checkpoint)
        };
        for session in replaced {
            let _ = self.events.send(Event::Reset { session });
        }
        if changed {
            let _ = self.events.send(Event::ListChanged);
        }
        if let Some(rows) = checkpoint {
            let config = self.config.clone();
            let _ = tokio::task::spawn_blocking(move || super::startup::save(&config, &rows)).await;
        }
    }
}
