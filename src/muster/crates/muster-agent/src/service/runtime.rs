//! What the operating system reports about the apps' processes.

use crate::*;

impl AgentService {
    /// Only an otherwise idle, unobserved desktop can skip a single
    /// three-second discovery tick. Never age out ten-second OS evidence.
    pub fn needs_native_discovery(&self) -> bool {
        let inner = self.inner.lock().unwrap();
        self.all_transcripts_watched()
            || !inner.watching.is_empty()
            || inner
                .open
                .values()
                .any(|row| row.last_used.elapsed() < Duration::from_secs(10))
            || inner.runtime.values().any(|r| {
                matches!(
                    r.activity,
                    SessionState::Running | SessionState::WaitingApproval
                ) || r.observed.elapsed() + Duration::from_secs(3) >= RUNTIME_FRESHNESS
            })
    }

    /// Read-only OS evidence; it never attaches a controller or grants input.
    pub fn observe_runtime_files(&self, files: Vec<(controller::ProcessIdentity, PathBuf)>) {
        self.observe_runtime(files, Vec::new());
    }

    /// `files`: the transcripts the apps' verified processes hold open;
    /// `claude`: the sessions Claude Code's runtime registry reports.
    pub fn observe_runtime(
        &self,
        files: Vec<(controller::ProcessIdentity, PathBuf)>,
        claude: Vec<(claude_runtime::Registration, ProcessState)>,
    ) {
        // Index the verified inputs, not a persistent copy of the catalog.
        // Keep the last match, including when a shared-store session also
        // matched an exact path, just as the ordered observation loop did.
        let mut paths = HashMap::new();
        let mut threads = HashMap::new();
        for (i, (_, path)) in files.iter().enumerate() {
            paths.insert(path.as_path(), i);
            if let Some(id) = codex::filename_id(path) {
                threads.insert(id, i);
            }
        }
        let (catalog, plugins, matches) = {
            let inner = self.inner.lock().unwrap();
            let plugins: Vec<_> = inner
                .controllers
                .iter()
                .filter(|(_, c)| c.kind() == ControllerKind::Plugin)
                .map(|(id, c)| (id.clone(), c.process_state(), c.process_identity().start))
                .collect();
            // Snapshot only workers and their direct children. Do no file
            // reads under the catalog lock, even on a cold activity cache.
            let mut workers = HashSet::new();
            workers.extend(plugins.iter().map(|p| &p.0));
            workers.extend(claude.iter().map(|(r, _)| &r.session));
            let mut matches = Vec::new();
            if !files.is_empty() {
                for (id, d) in &inner.catalog {
                    let rollout = threads.get(id).filter(|_| codex_history::is(d));
                    if let Some(&i) = paths.get(d.path.as_path()).max(rollout) {
                        workers.insert(id);
                        matches.push((id.clone(), d.provider, i));
                    }
                }
            }
            let mut catalog = HashMap::new();
            if !workers.is_empty() {
                for (id, d) in &inner.catalog {
                    if workers.contains(id)
                        || (d.parent_id.as_ref().is_some_and(|p| workers.contains(p))
                            && !d.archived
                            && recency::child_transcript(d))
                    {
                        catalog.insert(id.clone(), d.clone());
                    }
                }
            }
            (catalog, plugins, matches)
        };
        let mut reader = self.activity_reader.lock().unwrap();
        let mut observed = HashMap::new();
        for (id, provider, i) in matches {
            let (process, path) = &files[i];
            let activity = reader.read(&id, path, provider, process.start, false).0;
            observed.insert(
                id,
                RuntimeObservation {
                    observed: Instant::now(),
                    activity,
                    process_state: ProcessState::Running,
                    start: process.start,
                    claude: None,
                },
            );
        }
        crate::claude::observe(claude, &catalog, &mut reader, &mut observed);
        Self::observe_subagents(&catalog, &plugins, &mut reader, &mut observed);
        reader.retain(|id| observed.contains_key(id));
        drop(reader);
        // Whether anything else holds a worker End process could stop is
        // read only for one that has been idle long enough (ADR 0008).
        #[cfg(target_os = "macos")]
        {
            let now = model::now_unix();
            for (id, observation) in observed.iter_mut() {
                if let Some(worker) = observation.claude.as_mut().filter(|w| w.ready(now)) {
                    worker.unheld = catalog
                        .get(id)
                        .is_some_and(|d| self.end_hold(id, d).is_none());
                }
            }
        }
        let changed = {
            let mut inner = self.inner.lock().unwrap();
            let changed = inner.runtime.len() != observed.len()
                || observed.iter().any(|(id, new)| {
                    inner.runtime.get(id).is_none_or(|old| {
                        old.observed.elapsed() >= RUNTIME_FRESHNESS
                            || old.activity != new.activity
                            || old.process_state != new.process_state
                            || old.claude != new.claude
                    })
                });
            inner.runtime = observed;
            changed
        };
        if changed {
            let _ = self.events.send(Event::ListChanged);
        }
    }

    /// A subagent runs inside its parent's worker and has none of its own.
    /// Under each verified worker (one the OS reported for the parent's
    /// session, or a live plugin's terminal), every provider-declared child
    /// that no worker reported itself is read from its own transcript, in
    /// the child's scope and only since that worker's launch. The parent's
    /// turn is not its children's: a parent can be idle while background
    /// work continues. Only direct children count; a child's own children
    /// need a worker reported for that child.
    fn observe_subagents(
        catalog: &HashMap<String, Discovered>,
        plugins: &[(String, ProcessState, u64)],
        reader: &mut recency::ActivityReader,
        observed: &mut HashMap<String, RuntimeObservation>,
    ) {
        // Freeze the worker set before adding children. An inferred child
        // must never become evidence for one of its own children.
        let mut workers = HashMap::new();
        for (id, o) in observed.iter() {
            workers.insert(id.clone(), (o.process_state, o.start));
        }
        for (id, state, start) in plugins {
            workers.entry(id.clone()).or_insert((*state, *start));
        }
        for child in catalog.values() {
            let Some(parent) = child.parent_id.as_ref() else {
                continue;
            };
            let Some(&(process_state, start)) = workers.get(parent) else {
                continue;
            };
            if observed.contains_key(&child.id)
                || child.archived
                || !recency::child_transcript(child)
                || catalog
                    .get(parent)
                    .is_none_or(|p| p.provider != child.provider)
            {
                continue;
            }
            let activity = reader
                .read(&child.id, &child.path, child.provider, start, true)
                .0;
            observed.insert(
                child.id.clone(),
                RuntimeObservation {
                    observed: Instant::now(),
                    activity,
                    process_state,
                    start,
                    claude: None,
                },
            );
        }
    }
}
