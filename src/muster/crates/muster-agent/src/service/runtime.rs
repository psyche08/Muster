//! What the operating system reports about the apps' processes.

use crate::*;

impl AgentService {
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
        let (catalog, plugins) = {
            let inner = self.inner.lock().unwrap();
            // A live plugin knows the terminal its session runs in (ADR 0011).
            let plugins: Vec<_> = inner
                .controllers
                .iter()
                .filter(|(_, c)| c.kind() == ControllerKind::Plugin)
                .map(|(id, c)| (id.clone(), c.process_state(), c.process_identity().start))
                .collect();
            (inner.catalog.clone(), plugins)
        };
        let mut reader = self.activity_reader.lock().unwrap();
        let mut observed = HashMap::new();
        for (process, path) in files {
            // Codex's paginated history lists a thread from its shared SQLite
            // store, while the worker still writes that thread's own rollout.
            let thread = codex::filename_id(&path);
            for (id, d) in catalog.iter().filter(|(id, d)| {
                d.path == path || (codex_history::is(d) && thread.as_ref() == Some(*id))
            }) {
                observed.insert(
                    id.clone(),
                    RuntimeObservation {
                        observed: Instant::now(),
                        activity: reader.read(id, &path, d.provider, process.start, false).0,
                        process_state: ProcessState::Running,
                        start: process.start,
                        claude: None,
                    },
                );
            }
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
        let workers: Vec<_> = observed
            .iter()
            .map(|(id, o)| (id.clone(), o.process_state, o.start))
            .chain(
                plugins
                    .iter()
                    .filter(|(id, ..)| !observed.contains_key(id))
                    .cloned(),
            )
            .collect();
        for (parent, process_state, start) in workers {
            let Some(provider) = catalog.get(&parent).map(|p| p.provider) else {
                continue;
            };
            for child in catalog.values().filter(|child| {
                recency::child_transcript(child)
                    && !child.archived
                    && child.provider == provider
                    && child.parent_id.as_deref() == Some(parent.as_str())
            }) {
                if observed.contains_key(&child.id) {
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
}
