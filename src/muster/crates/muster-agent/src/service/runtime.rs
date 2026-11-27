//! What the operating system reports about the apps' processes.

use crate::*;

impl AgentService {
    /// Read-only OS evidence; it never attaches a controller or grants input.
    pub fn observe_runtime_files(&self, files: Vec<(controller::ProcessIdentity, PathBuf)>) {
        self.observe_runtime(files, Vec::new(), None);
    }

    /// `catdesk`: what the running CatDesk reported through its socket, for
    /// the verified process serving it. Its live status is the app's own
    /// view of activity; the store holds no process binding.
    pub fn observe_runtime(
        &self,
        files: Vec<(controller::ProcessIdentity, PathBuf)>,
        claude: Vec<(claude_runtime::Registration, ProcessState)>,
        catdesk: Option<catdesk_app::Runtime>,
    ) {
        let catalog = self.inner.lock().unwrap().catalog.clone();
        let mut reader = self.activity_reader.lock().unwrap();
        let mut observed = HashMap::new();
        let mut projects = Vec::new();
        if let Some(runtime) = &catdesk {
            crate::catdesk::observe(runtime, &catalog, &mut observed, &mut projects);
        }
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
                    },
                );
            }
        }
        crate::claude::observe(claude, &catalog, &mut reader, &mut observed);
        reader.retain(|id| observed.contains_key(id));
        let changed = {
            let mut inner = self.inner.lock().unwrap();
            let mut changed = inner.runtime.len() != observed.len()
                || observed.iter().any(|(id, new)| {
                    inner.runtime.get(id).is_none_or(|old| {
                        old.observed.elapsed() >= RUNTIME_FRESHNESS
                            || old.activity != new.activity
                            || old.process_state != new.process_state
                    })
                });
            inner.runtime = observed;
            for (id, project) in projects {
                if let Some(d) = inner.catalog.get_mut(&id) {
                    changed |= d.meta.cwd != project;
                    d.meta.cwd = project.clone();
                }
                inner.projects.insert(id, project);
            }
            changed
        };
        drop(reader);
        if changed {
            let _ = self.events.send(Event::ListChanged);
        }
    }
}
