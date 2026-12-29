//! Projecting catalog entries into the sessions and lists clients see.

use crate::*;

/// What a catalog entry's summary says of its turn ([`AgentService::turn`]).
struct Turn<'a> {
    state: SessionState,
    /// How a subagent's last turn ended; empty for any other session.
    outcome: &'static str,
    process_state: ProcessState,
    controller: Option<&'a Arc<dyn Controller>>,
}

impl AgentService {
    /// Summarize verified activity without changing any session's own turn or
    /// controller state. Walk upward so descendants outside the 200-child wire
    /// summary still count, with provider boundaries and cycle protection.
    /// With `sides`, side chats count too: they are listed only under their
    /// parent (ADR 0007), so a Codex thread the parent attached and a Muster
    /// side chat that is answering show on the parent's row. The parent's own
    /// conversation leaves them out: its indicator says "Subagents", and a
    /// side chat is not one.
    pub(crate) fn descendant_activity(inner: &Inner, sides: bool) -> HashMap<String, String> {
        let nested = |relation: &str| {
            matches!(relation, "subagent" | "subsession") || (sides && relation == "sidechat")
        };
        let mut activity = HashMap::new();
        let mut raise = |origin: &str, parent: Option<&str>, provider: &str, state: &str| {
            let mut visited = HashSet::from([origin]);
            let mut next = parent;
            while let Some(parent) = next
                .and_then(|id| inner.catalog.get(id))
                .filter(|p| p.provider.as_str() == provider && visited.insert(p.id.as_str()))
            {
                let value = activity
                    .entry(parent.id.clone())
                    .or_insert_with(|| state.to_owned());
                if state == "waiting_approval" {
                    *value = state.to_owned();
                }
                next = parent
                    .parent_id
                    .as_deref()
                    .filter(|_| nested(parent.relation));
            }
        };
        // Only each child's state is read here, and a catalog holds
        // thousands of subagents: build no full summary for them (ADR 0009).
        for child in inner
            .catalog
            .values()
            .filter(|d| nested(d.relation) && !d.archived)
        {
            let Some(state) = Self::summary_state(inner, &child.id) else {
                continue;
            };
            if matches!(state.as_ref(), "running" | "waiting_approval") {
                raise(
                    &child.id,
                    child.parent_id.as_deref(),
                    child.provider.as_str(),
                    &state,
                );
            }
        }
        // Muster's own side chats are journal rows, not catalog entries.
        for side in inner
            .sides
            .iter()
            .filter(|_| sides)
            .flat_map(|store| store.rows.values())
            .filter(|s| s.state == "running" && !s.archived)
        {
            raise(
                &side.id,
                Some(&side.parent_session_id),
                &side.provider,
                &side.state,
            );
        }
        activity
    }

    /// Newest first: conversation time, then the change stamp, then the id
    /// descending so the whole key can be compared in one direction.
    pub(crate) fn child_recency(
        d: &Discovered,
    ) -> (u64, std::time::SystemTime, std::cmp::Reverse<&str>) {
        (
            d.meta.updated_unix,
            d.modified,
            std::cmp::Reverse(d.id.as_str()),
        )
    }

    pub(crate) fn project_locked(inner: &Inner, id: &str) -> Option<AgentSession> {
        let mut session = Self::project_summary(inner, id)?;
        session.descendant_activity = Self::descendant_activity(inner, false)
            .remove(id)
            .unwrap_or_default();
        // Its sub-session rows are rows: a side chat's activity shows there.
        let activity = Self::descendant_activity(inner, true);
        // A subagent or side chat at work runs in the same worker.
        session.process_endable &= !activity.contains_key(id);
        let mut children: Vec<_> = inner
            .catalog
            .values()
            .filter(|d| {
                d.hidden
                    && d.parent_id.as_deref() == Some(id)
                    && d.provider.as_str() == session.provider
                    && d.id != id
            })
            .collect();
        // Conversation time orders these; a child with none is not therefore
        // the oldest, so fall back to the change stamp before the id. The
        // stamp only breaks that tie: it is never shown as a message time.
        children.sort_by(|a, b| Self::child_recency(b).cmp(&Self::child_recency(a)));
        session.subagents = children
            .into_iter()
            .take(200)
            .filter_map(|d| Self::project_summary(inner, &d.id))
            .collect();
        let mut subsessions: Vec<_> = inner
            .catalog
            .values()
            .filter(|d| {
                matches!(d.relation, "subsession" | "fork" | "sidechat")
                    && !d.archived
                    && d.parent_id.as_deref() == Some(id)
                    && d.provider.as_str() == session.provider
                    && d.id != id
            })
            .collect();
        subsessions.sort_by(|a, b| Self::child_recency(b).cmp(&Self::child_recency(a)));
        session.subsessions = subsessions
            .into_iter()
            .take(200)
            .filter_map(|d| Self::project_summary(inner, &d.id))
            .collect();
        if let Some(store) = &inner.sides {
            session.subsessions.extend(
                store
                    .rows
                    .values()
                    .filter(|s| s.parent_session_id == id && s.provider == session.provider)
                    .cloned(),
            );
            session.subsessions.sort_by(|a, b| {
                b.updated_unix
                    .cmp(&a.updated_unix)
                    .then_with(|| a.id.cmp(&b.id))
            });
            session.subsessions.truncate(200);
        }
        for child in session
            .subagents
            .iter_mut()
            .chain(session.subsessions.iter_mut())
        {
            child.descendant_activity = activity.get(&child.id).cloned().unwrap_or_default();
        }
        Some(session)
    }

    /// The `state` [`Self::project_summary`] gives `id`, without the rest
    /// of the projection: titles, paths and sections are what make a
    /// summary cost something.
    pub(crate) fn summary_state(inner: &Inner, id: &str) -> Option<std::borrow::Cow<'static, str>> {
        match SessionRef::parse(id) {
            SessionRef::Cli { .. } | SessionRef::App { .. } => {
                let d = inner.catalog.get(id)?;
                Some(Self::turn(inner, d, id).state.as_str().into())
            }
            SessionRef::SideChat { .. } | SessionRef::Chat { .. } | SessionRef::Cloud { .. } => {
                Self::project_summary(inner, id).map(|summary| summary.state.into())
            }
        }
    }

    pub(crate) fn project_summary(inner: &Inner, id: &str) -> Option<AgentSession> {
        match SessionRef::parse(id) {
            SessionRef::SideChat { .. } => return inner.sides.as_ref()?.rows.get(id).cloned(),
            SessionRef::Chat { .. } => return Self::project_chat(inner, id),
            SessionRef::Cloud { .. } => return Self::project_cloud(inner, id),
            SessionRef::Cli { .. } | SessionRef::App { .. } => {}
        }
        let d = inner.catalog.get(id)?;
        let open = inner.open.get(id);
        let Turn {
            state,
            outcome: last_turn_outcome,
            process_state,
            controller,
        } = Self::turn(inner, d, id);
        // A suggestion follows a finished turn, never a running one.
        let prediction = inner
            .predictions
            .get(id)
            .filter(|_| !matches!(state, SessionState::Running | SessionState::WaitingApproval));
        let process_endable = matches!(SessionRef::parse(id), SessionRef::App { .. })
            && Self::desktop_endable(
                inner,
                d,
                id,
                state,
                profile::app(d.provider.as_str()).is_some_and(|a| a.capabilities.end_process),
                model::now_unix(),
            );
        let mut meta = open
            .map(|o| o.meta.clone())
            .unwrap_or_else(|| d.meta.clone());
        meta.title = Self::title_locked(inner, d).to_owned();
        if meta.cwd.as_os_str().is_empty() {
            // A project the app reported after the viewer opened.
            meta.cwd = d.meta.cwd.clone();
        }
        let mut session = AgentSession {
            id: id.to_string(),
            provider: d.provider.as_str().into(),
            title: meta.title,
            // The app may have recorded the verbatim spelling (ADR 0019).
            cwd: crate::local_path::plain_text(&meta.cwd.to_string_lossy()),
            state: state.as_str().into(),
            process_state: process_state.as_str().into(),
            updated_unix: d.meta.updated_unix,
            message_count: open.map(|o| o.messages.len() as u32).unwrap_or(0),
            controller: controller
                .map(|c| c.kind())
                .unwrap_or(ControllerKind::None)
                .as_str()
                .into(),
            archived: d.archived,
            device_id: String::new(),
            device_name: String::new(),
            mode: "code".into(),
            read_only: d.hidden,
            launch: if d.provider == crate::deepseek::PROVIDER && inner.orca_owners.contains(d) {
                "orca-dsh".into()
            } else {
                d.launch.into()
            },
            muster_archivable: d.muster_archivable && !d.hidden,
            relationship: d.relation.into(),
            parent_title: d
                .parent_id
                .as_ref()
                .and_then(|id| inner.catalog.get(id))
                .filter(|p| p.provider == d.provider)
                .map(|p| Self::title_locked(inner, p).to_owned())
                .unwrap_or_default(),
            transcript_notice: open.map(|o| o.notice.clone()).unwrap_or_default(),
            // Only a turn the session is running has progress to show.
            turn_progress: open
                .and_then(|o| o.progress)
                .filter(|_| matches!(state, SessionState::Running | SessionState::WaitingApproval)),
            // A suggestion follows a finished turn, never a running one.
            composer_suggestion: prediction
                .and_then(|p| p.text())
                .unwrap_or_default()
                .to_owned(),
            composer_suggestion_state: prediction.map(|p| p.state()).unwrap_or_default(),
            last_turn_outcome: last_turn_outcome.into(),
            parent_session_id: d
                .parent_id
                .as_ref()
                .filter(|parent| {
                    inner
                        .catalog
                        .get(*parent)
                        .is_some_and(|p| p.provider == d.provider)
                })
                .cloned()
                .unwrap_or_default(),
            process_endable,
            ..Default::default()
        };
        inner.sections.apply(&mut session);
        Some(session)
    }

    /// Whether End process is offered on app session `id` (ADR 0008): only
    /// on a fresh registration of Claude's own desktop worker for it, one
    /// that is interactive, idle for ten minutes with only quiet children,
    /// and that nothing else holds, on a session Muster may control and
    /// whose profile declares `end_process` (`declared`). No other
    /// observation offers it, a running Codex worker's included. Callers
    /// that know the session's descendants also need none of them at work.
    /// A hint only: the End reads the registry and the kernel again.
    fn desktop_endable(
        inner: &Inner,
        d: &Discovered,
        id: &str,
        state: SessionState,
        declared: bool,
        now: u64,
    ) -> bool {
        let Some(observation) = inner
            .runtime
            .get(id)
            .filter(|r| r.observed.elapsed() < RUNTIME_FRESHNESS)
        else {
            return false;
        };
        let Some(worker) = observation.claude else {
            return false;
        };
        declared
            && worker.endable(now)
            && observation.process_state == ProcessState::Running
            && observation.activity == SessionState::Idle
            && state == SessionState::Idle
            && crate::claude_peer::local_id(d) == Some(id)
            && !d.archived
            && !inner.controllers.get(id).is_some_and(|c| {
                c.kind() == ControllerKind::Plugin && c.process_state() != ProcessState::Ended
            })
    }

    /// A catalog entry's turn as its summary reports it: the state, the
    /// worker's process state, the controller shown, and how a subagent's
    /// last turn ended.
    fn turn<'a>(inner: &'a Inner, d: &Discovered, id: &str) -> Turn<'a> {
        let controller = inner.controllers.get(id).filter(|_| !d.hidden);
        let runtime = inner
            .runtime
            .get(id)
            .filter(|r| r.observed.elapsed() < RUNTIME_FRESHNESS);
        let process_state = if let Some(runtime) = runtime {
            runtime.process_state
        } else {
            controller
                // A live plugin knows its own terminal even when the
                // provider's desktop controller relies on registered workers.
                .filter(|c| {
                    c.kind() == ControllerKind::Plugin
                        || d.provider.driver().controller_knows_process()
                })
                .map(|c| c.process_state())
                .unwrap_or_else(|| {
                    if inner.exited.contains(id) {
                        ProcessState::Ended
                    } else {
                        ProcessState::Unknown
                    }
                })
        };
        let (state, last_turn_outcome) = if d.hidden {
            Self::subagent_turn(inner, d, runtime.map(|r| r.activity), process_state)
        } else {
            let state = match process_state {
                ProcessState::Running => {
                    let ax = controller
                        .map(|c| c.state())
                        .unwrap_or(SessionState::Unknown);
                    match runtime.map(|r| r.activity) {
                        _ if ax == SessionState::WaitingApproval => ax,
                        Some(state) if state != SessionState::Unknown => state,
                        _ => ax,
                    }
                }
                ProcessState::Ended => SessionState::Ended,
                ProcessState::Unknown => SessionState::Unknown,
            };
            (state, "")
        };
        Turn {
            state,
            outcome: last_turn_outcome,
            process_state,
            controller,
        }
    }

    /// A subagent's turn and, once it is over, how it ended (`completed`,
    /// `interrupted`, or empty when its record does not say). A subagent has
    /// no worker of its own, so its own record decides: a live app's snapshot
    /// of it (approvals included), else its transcript as `observed` under
    /// the verified worker that serves its parent (`process`), else as the
    /// scan last read it. An open turn is work only under a live worker; a
    /// turn that completed or that the person interrupted is over whatever
    /// became of the parent.
    fn subagent_turn(
        inner: &Inner,
        d: &Discovered,
        observed: Option<SessionState>,
        process: ProcessState,
    ) -> (SessionState, &'static str) {
        use SessionState as S;
        if app_rpc::is(d) {
            return (d.meta.state, "");
        }
        let recorded = if recency::child_transcript(d) {
            d.meta.state
        } else {
            S::Unknown
        };
        // Under a live worker an unknown read means the open turn predates
        // its launch: it ended with the worker that ran it.
        let (turn, cut_off) = match (process, observed) {
            (ProcessState::Running, Some(S::Unknown)) if recorded == S::Running => (S::Ended, true),
            (_, Some(turn)) if turn != S::Unknown => (turn, false),
            _ => (recorded, false),
        };
        let parent_exited = d
            .parent_id
            .as_ref()
            .is_some_and(|parent| inner.exited.contains(parent));
        let state = match (turn, process) {
            (S::Idle | S::Ended, _) => turn,
            (S::Running | S::WaitingApproval, ProcessState::Running) => turn,
            (_, ProcessState::Ended) => S::Ended,
            (S::Running, _) if parent_exited => S::Ended,
            _ => S::Unknown,
        };
        let outcome = match turn {
            S::Idle => "completed",
            S::Ended if !cut_off => "interrupted",
            _ => "",
        };
        (state, outcome)
    }

    /// Resolve the provider for access checks without constructing a detail tree.
    pub fn session_provider(&self, id: &str) -> Option<String> {
        self.provider_for_session(id, SessionRef::parse(id))
    }

    fn provider_for_session(&self, id: &str, session: SessionRef<'_>) -> Option<String> {
        let provider = match session {
            SessionRef::Cli { .. } => return self.cli.as_ref()?.session_provider(id),
            SessionRef::Chat { app, .. } => app.provider(),
            SessionRef::SideChat { .. } => {
                let inner = self.inner.lock().unwrap();
                return Some(inner.sides.as_ref()?.rows.get(id)?.provider.clone());
            }
            SessionRef::Cloud { .. } => self.inner.lock().unwrap().cloud.get(id)?.provider,
            SessionRef::App { .. } => self.inner.lock().unwrap().catalog.get(id)?.provider,
        };
        Some(provider.as_str().into())
    }

    /// What a request needs to know about its session before it is carried
    /// out: its domain, provider, capabilities and the channel operations
    /// take. As cheap as `session_provider`.
    pub fn route(&self, id: &str) -> Option<route::SessionRoute> {
        let session = SessionRef::parse(id);
        let provider = self.provider_for_session(id, session)?;
        let route = route::SessionRoute::of(session.domain(), provider);
        Some(if self.orca_only(id) || self.driven_by_plugin(id) {
            route.through_plugin()
        } else {
            route
        })
    }

    /// Whether another app's own interface drives the session now: a live
    /// plugin controller is attached to it, such as Orca's for a Codex or
    /// Claude Code CLI that runs in one of its terminals (ADR 0011). Its
    /// operations then take that controller's route, not the provider's
    /// desktop app.
    pub fn driven_by_plugin(&self, id: &str) -> bool {
        self.inner
            .lock()
            .unwrap()
            .controllers
            .get(id)
            .is_some_and(|c| {
                c.kind() == ControllerKind::Plugin && c.process_state() != ProcessState::Ended
            })
    }

    /// Presence check for background discovery. Preserve the dispatch of
    /// synthetic IDs, but avoid projecting descendants for a native row.
    pub fn has_session(&self, id: &str) -> bool {
        if matches!(SessionRef::parse(id), SessionRef::App { .. }) {
            self.inner.lock().unwrap().catalog.contains_key(id)
        } else {
            self.session(id).is_some()
        }
    }

    pub fn session(&self, id: &str) -> Option<AgentSession> {
        if Domain::of(id) == Domain::Cli {
            return self.cli.as_ref()?.session(id);
        }
        Self::project_locked(&self.inner.lock().unwrap(), id)
    }

    pub fn sections(&self) -> Vec<muster_proto::v1::AgentSection> {
        self.inner.lock().unwrap().sections.sections.clone()
    }

    pub fn section_notices(&self) -> Vec<(String, String)> {
        self.inner.lock().unwrap().sections.notices.clone()
    }

    /// Coalesce only the caller's visible rows on this host. The returned map
    /// lets search read the SDK document under its own access check.
    pub fn merge_bound_transcripts(&self, rows: &mut Vec<AgentSession>) -> HashMap<String, String> {
        let Some(cli) = &self.cli else {
            return HashMap::new();
        };
        crate::catalog::merge_bound_transcripts(rows, &cli.claude_bindings())
    }

    /// Every unarchived session this host lists, side chats included, newest
    /// first. Lookups need side chats: the session that owns a pending
    /// interaction, whether an agent is working, an AX selection prefix. A
    /// list a person sees filters them with `catalog::listed` (ADR 0007).
    pub fn list(&self, provider: Option<Provider>, limit: usize) -> Vec<AgentSession> {
        let inner = self.inner.lock().unwrap();
        self.list_locked(&inner, provider, limit)
    }

    /// Membership and native names from the same committed discovery snapshot.
    /// Side chats are reached through their parent's sub-sessions, so the
    /// catalog leaves them out (ADR 0007).
    pub fn catalog_snapshot(&self) -> CatalogSnapshot {
        let inner = self.inner.lock().unwrap();
        let mut sessions = self.list_locked(&inner, None, usize::MAX);
        sessions.retain(crate::catalog::listed);
        CatalogSnapshot {
            preview: self.catalog_preview(&inner),
            sessions,
            sections: inner.sections.sections.clone(),
            notices: inner.sections.notices.clone(),
        }
    }

    /// Opens a [`CatalogWatch`], for [`Self::watched_catalog`], for as long
    /// as a client watches the catalog.
    pub fn watch_catalog(self: &Arc<Self>) -> CatalogWatch {
        let mut feed = self.catalog_feed.lock().unwrap();
        feed.watchers += 1;
        if feed.events.is_none() {
            feed.events = Some(self.watch_events(true));
            // Nothing was followed while nobody watched.
            feed.dirty = true;
        }
        CatalogWatch(self.clone())
    }

    /// [`Self::catalog_snapshot`] as of every catalog event (`ListChanged`,
    /// `State`) sent so far, shared by every watching client, with a number
    /// that changes each time it is built. It is built again only when such
    /// an event came since the last build: clients that ask with none in
    /// between share one build instead of making one each (ADR 0009). How
    /// often a client asks stays its own (ADR 0009).
    pub fn watched_catalog(&self, _watch: &CatalogWatch) -> (u64, Arc<CatalogSnapshot>) {
        use tokio::sync::broadcast::error::TryRecvError;
        let mut feed = self.catalog_feed.lock().unwrap();
        let feed = &mut *feed;
        while let Some(events) = &mut feed.events {
            match events.receiver.try_recv() {
                // The events a watched catalog was rebuilt on before it was
                // shared (ADR 0009).
                Ok(Event::ListChanged | Event::State(_)) | Err(TryRecvError::Lagged(_)) => {
                    feed.dirty = true
                }
                Ok(_) => {}
                Err(TryRecvError::Empty | TryRecvError::Closed) => break,
            }
        }
        if feed.dirty || feed.current.is_none() {
            // An event sent while this builds stays queued: the next ask
            // builds again.
            feed.dirty = false;
            let snapshot = Arc::new(self.catalog_snapshot());
            feed.current = Some(snapshot);
            feed.generation += 1;
        }
        let snapshot = feed.current.clone().unwrap();
        (feed.generation, snapshot)
    }

    pub(crate) fn list_locked(
        &self,
        inner: &Inner,
        provider: Option<Provider>,
        limit: usize,
    ) -> Vec<AgentSession> {
        self.list_rows(inner, provider, limit, true)
    }

    /// Controller attachment only needs the ordered, bounded membership.
    /// Exclude descendant decorations without changing the listing rules.
    pub(crate) fn app_controller_ids(&self, provider: Provider) -> Vec<String> {
        self.list_rows(&self.inner.lock().unwrap(), Some(provider), 0, false)
            .into_iter()
            .map(|row| row.id)
            .collect()
    }

    fn list_rows(
        &self,
        inner: &Inner,
        provider: Option<Provider>,
        limit: usize,
        decorate: bool,
    ) -> Vec<AgentSession> {
        let mut activity = if decorate {
            Self::descendant_activity(inner, true)
        } else {
            HashMap::new()
        };
        let mut sessions: Vec<AgentSession> = inner
            .catalog
            .iter()
            .filter(|(_, d)| !d.hidden && !d.archived)
            .filter(|(_, d)| provider.is_none_or(|p| d.provider == p))
            .filter_map(|(id, _)| {
                let mut session = Self::project_summary(inner, id)?;
                session.descendant_activity = activity.remove(id).unwrap_or_default();
                session.process_endable &= session.descendant_activity.is_empty();
                Some(session)
            })
            .chain(
                inner
                    .cloud
                    .iter()
                    .filter(|(_, e)| !e.remote.archived)
                    .filter(|(_, e)| provider.is_none_or(|p| e.provider == p))
                    .filter_map(|(id, _)| Self::project_cloud(inner, id)),
            )
            .collect();
        if let Some(store) = &inner.sides {
            sessions.extend(
                store
                    .rows
                    .values()
                    .filter(|s| provider.is_none_or(|p| p.as_str() == s.provider))
                    .cloned(),
            );
        }
        if provider.is_none() {
            if let Some(cli) = &self.cli {
                sessions.extend(
                    cli.list()
                        .into_iter()
                        .filter(|s| !self.archive.hides(&s.id, s.updated_unix)),
                );
            }
        }
        sessions.sort_by(|a, b| {
            b.updated_unix
                .cmp(&a.updated_unix)
                .then_with(|| a.id.cmp(&b.id))
        });
        let limit = if limit == 0 { 200 } else { limit };
        sessions.truncate(limit);
        sessions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A controller that only reports what it is.
    struct Fake(ControllerKind, SessionState);

    #[async_trait::async_trait]
    impl Controller for Fake {
        fn kind(&self) -> ControllerKind {
            self.0
        }
        fn session_id(&self) -> String {
            String::new()
        }
        fn state(&self) -> SessionState {
            self.1
        }
        fn process_identity(&self) -> controller::ProcessIdentity {
            controller::ProcessIdentity { pid: 0, start: 0 }
        }
        fn process_state(&self) -> ProcessState {
            ProcessState::Running
        }
        fn pending(&self) -> Vec<PendingInteraction> {
            Vec::new()
        }
        async fn send(&self, _: &str) -> Result<(), Error> {
            unreachable!()
        }
        async fn respond(&self, _: &str, _: &str, _: &str) -> Result<(), Error> {
            unreachable!()
        }
        async fn interrupt(&self) -> Result<(), Error> {
            unreachable!()
        }
        async fn stop(&self) {}
    }

    /// End process is offered on an app session only from a fresh
    /// registration of Claude's own desktop worker, with every gate held
    /// (ADR 0008). Each gate alone withholds it; a Codex worker's
    /// observation never offers it, however running it reads.
    #[tokio::test]
    async fn end_process_is_offered_only_from_a_fresh_claude_worker_registration() {
        const ID: &str = "77d21975-c3ee-410a-b515-a4929b11cc2b";
        let service = AgentService::start(AgentConfig {
            codex_home: None,
            claude_home: None,
            claude_desktop: None,
            deepseek_home: None,
            orca: Default::default(),
            poll: Duration::from_secs(3600),
            rescan: Duration::from_secs(3600),
            ..Default::default()
        });
        // A scan would replace the synthetic catalog below.
        let _scans = service.scan_lock.lock().await;
        let now = model::now_unix();
        let desktop = Discovered {
            id: ID.into(),
            provider: crate::claude::PROVIDER,
            path: PathBuf::from("/tmp/synthetic-transcript"),
            modified: std::time::SystemTime::UNIX_EPOCH,
            size: 0,
            archived: false,
            hidden: false,
            parent_id: None,
            relation: "",
            meta: model::SessionMeta {
                title: "example".into(),
                updated_unix: 1,
                state: SessionState::Idle,
                ..Default::default()
            },
            custom_title: false,
            entrypoint: Some("claude-desktop".into()),
            launch: "desktop",
            muster_archivable: false,
        };
        let worker = ClaudeWorker {
            interactive: true,
            idle_since: Some(now - ClaudeWorker::IDLE_FOR - 1),
            quiet_children: Some(true),
            unheld: true,
        };
        #[derive(Clone)]
        struct Case {
            d: Discovered,
            claude: Option<ClaudeWorker>,
            age: Duration,
            process_state: ProcessState,
            activity: SessionState,
            controller: Option<(ControllerKind, SessionState)>,
            declared: bool,
        }
        let base = Case {
            d: desktop.clone(),
            claude: Some(worker),
            age: Duration::ZERO,
            process_state: ProcessState::Running,
            activity: SessionState::Idle,
            controller: None,
            declared: true,
        };
        let endable = |case: &Case| {
            let mut inner = service.inner.lock().unwrap();
            inner.catalog = HashMap::from([(case.d.id.clone(), case.d.clone())]);
            inner.runtime = HashMap::from([(
                case.d.id.clone(),
                RuntimeObservation {
                    observed: Instant::now().checked_sub(case.age).unwrap(),
                    activity: case.activity,
                    process_state: case.process_state,
                    start: 1,
                    claude: case.claude,
                },
            )]);
            inner.controllers.clear();
            if let Some((kind, state)) = case.controller {
                let controller: Arc<dyn Controller> = Arc::new(Fake(kind, state));
                inner.controllers.insert(case.d.id.clone(), controller);
            }
            let state = AgentService::turn(&inner, &case.d, &case.d.id).state;
            AgentService::desktop_endable(&inner, &case.d, &case.d.id, state, case.declared, now)
        };
        assert!(endable(&base), "every gate holds");

        let with = |change: &dyn Fn(&mut Case)| {
            let mut case = base.clone();
            change(&mut case);
            case
        };
        let worker_with = |change: &dyn Fn(&mut ClaudeWorker)| {
            with(&|case| {
                let mut w = worker;
                change(&mut w);
                case.claude = Some(w);
            })
        };
        let refused: Vec<(&str, Case)> = vec![
            ("profile flag off", with(&|c| c.declared = false)),
            ("stale observation", with(&|c| c.age = RUNTIME_FRESHNESS)),
            ("no Claude registration", with(&|c| c.claude = None)),
            (
                "a Codex worker, running",
                with(&|c| {
                    c.claude = None;
                    c.d.provider = crate::codex::PROVIDER;
                    c.d.entrypoint = None;
                }),
            ),
            (
                "a Codex session that somehow carries a worker",
                with(&|c| c.d.provider = crate::codex::PROVIDER),
            ),
            ("not interactive", worker_with(&|w| w.interactive = false)),
            (
                "idle for under ten minutes",
                worker_with(&|w| w.idle_since = Some(now - ClaudeWorker::IDLE_FOR + 1)),
            ),
            ("no idle time", worker_with(&|w| w.idle_since = None)),
            (
                "children at work",
                worker_with(&|w| w.quiet_children = Some(false)),
            ),
            (
                "children unknown",
                worker_with(&|w| w.quiet_children = None),
            ),
            ("held by a prompt", worker_with(&|w| w.unheld = false)),
            (
                "worker ended",
                with(&|c| c.process_state = ProcessState::Ended),
            ),
            (
                "worker unknown",
                with(&|c| c.process_state = ProcessState::Unknown),
            ),
            ("on a turn", with(&|c| c.activity = SessionState::Running)),
            (
                "waiting for approval",
                with(&|c| c.activity = SessionState::WaitingApproval),
            ),
            (
                "the window shows an approval",
                with(&|c| {
                    c.controller = Some((ControllerKind::NativeApp, SessionState::WaitingApproval));
                }),
            ),
            (
                "a plugin drives it",
                with(&|c| c.controller = Some((ControllerKind::Plugin, SessionState::Idle))),
            ),
            ("archived", with(&|c| c.d.archived = true)),
            ("hidden", with(&|c| c.d.hidden = true)),
            (
                "a subagent",
                with(&|c| c.d.parent_id = Some("parent".into())),
            ),
            (
                "a CLI session",
                with(&|c| c.d.entrypoint = Some("cli".into())),
            ),
            ("launched elsewhere", with(&|c| c.d.launch = "cli")),
            ("not a uuid", with(&|c| c.d.id = "session-1".into())),
        ];
        for (name, case) in &refused {
            assert!(!endable(case), "{name}");
        }
        assert!(
            endable(&with(&|c| {
                c.controller = Some((ControllerKind::NativeApp, SessionState::Idle));
            })),
            "an idle window does not hold it"
        );

        // A subagent at work runs in the same worker: the session and its
        // list row withhold End, though the worker alone would allow it.
        assert!(endable(&base));
        assert!(service.session(ID).unwrap().process_endable);
        let row = |inner: &Inner| {
            service
                .list_locked(inner, None, 0)
                .into_iter()
                .find(|s| s.id == ID)
                .unwrap()
                .process_endable
        };
        assert!(row(&service.inner.lock().unwrap()));
        let child = Discovered {
            id: "agent-1".into(),
            hidden: true,
            parent_id: Some(ID.into()),
            relation: "subagent",
            entrypoint: None,
            ..desktop.clone()
        };
        {
            let mut inner = service.inner.lock().unwrap();
            inner.catalog.insert(child.id.clone(), child.clone());
            inner.runtime.insert(
                child.id.clone(),
                RuntimeObservation {
                    observed: Instant::now(),
                    activity: SessionState::Running,
                    process_state: ProcessState::Running,
                    start: 1,
                    claude: None,
                },
            );
        }
        let session = service.session(ID).unwrap();
        assert_eq!(session.descendant_activity, "running");
        assert!(!session.process_endable);
        assert!(!row(&service.inner.lock().unwrap()));
        assert!(!service.session("agent-1").unwrap().process_endable);
    }

    /// DeepSeek Harness reports each of its sessions, subagents included,
    /// with its own live state: a child's approval or question is that
    /// child's, so it waits while its parent does not.
    const PARENT: &str = "session-11111111-1111-4111-8111-111111111111";

    /// A DeepSeek Harness parent whose subagents show each state, and an
    /// open subsession that is working.
    fn app_family() -> Arc<AgentService> {
        let service = AgentService::start(AgentConfig {
            codex_home: None,
            claude_home: None,
            claude_desktop: None,
            deepseek_home: None,
            orca: Default::default(),
            poll: Duration::from_secs(3600),
            rescan: Duration::from_secs(3600),
            ..Default::default()
        });
        let row = |id: &str, parent: Option<&str>, relation: &'static str, state| {
            let mut row = app_rpc::row(
                crate::deepseek::PROVIDER,
                id.into(),
                "7:1:1",
                model::SessionMeta {
                    title: id.into(),
                    state,
                    updated_unix: 1,
                    ..Default::default()
                },
                1_000,
            );
            row.hidden = relation == "subagent";
            row.parent_id = parent.map(str::to_owned);
            row.relation = relation;
            row
        };
        service.publish_app(
            crate::deepseek::PROVIDER,
            vec![
                row(PARENT, None, "", SessionState::Idle),
                row(
                    "session-a",
                    Some(PARENT),
                    "subagent",
                    SessionState::WaitingApproval,
                ),
                row("session-b", Some(PARENT), "subagent", SessionState::Running),
                row("session-c", Some(PARENT), "subagent", SessionState::Idle),
                row("session-d", Some(PARENT), "subagent", SessionState::Unknown),
                row(
                    "session-e",
                    Some(PARENT),
                    "subsession",
                    SessionState::Running,
                ),
            ],
            Arc::new(|_| Ok(vec![])),
            None,
        );
        service
    }

    /// DeepSeek Harness reports each of its sessions, subagents included,
    /// with its own live state: a child's approval or question is that
    /// child's, so it waits while its parent does not.
    #[tokio::test]
    async fn an_app_subagent_is_as_its_app_shows_it() {
        let service = app_family();
        let provider = crate::deepseek::PROVIDER;
        let ids = service
            .list(Some(provider), 0)
            .into_iter()
            .map(|s| s.id)
            .collect::<Vec<_>>();
        assert!(!ids.is_empty());
        assert_eq!(service.app_controller_ids(provider), ids);
        let parent = PARENT;
        let session = service.session(parent).unwrap();
        let states: HashMap<_, _> = session
            .subagents
            .iter()
            .map(|s| (s.id.as_str(), s.state.as_str()))
            .collect();
        assert_eq!(
            states,
            HashMap::from([
                ("session-a", "waiting_approval"),
                ("session-b", "running"),
                ("session-c", "idle"),
                ("session-d", "unknown"),
            ])
        );
        assert_eq!(session.state, "unknown");
        assert_eq!(session.descendant_activity, "waiting_approval");
    }
    /// Descendant activity reads each nested child's state without building
    /// its summary (ADR 0009): that state is the summary's, for a
    /// subagent, an open subsession, a top-level session and an unknown id.
    #[tokio::test]
    async fn summary_state_is_the_state_of_the_summary() {
        let service = app_family();
        let inner = service.inner.lock().unwrap();
        assert_eq!(inner.catalog.len(), 6);
        // Ids no catalog row has: one the catalog alone would answer, and
        // a chat key, which the chat projection answers.
        let others = ["session-missing", "codex-chat-missing"];
        for id in inner.catalog.keys().map(String::as_str).chain(others) {
            assert_eq!(
                AgentService::summary_state(&inner, id).as_deref(),
                AgentService::project_summary(&inner, id)
                    .map(|summary| summary.state)
                    .as_deref(),
                "{id}"
            );
        }
        assert_eq!(AgentService::summary_state(&inner, "session-missing"), None);
    }

    #[tokio::test]
    async fn native_discovery_tracks_demand_and_worker_freshness() {
        let service = app_family();
        let _catalog = service.watch_events(true);
        assert!(!service.needs_native_discovery());
        let watch = service.watch_session(PARENT);
        assert!(service.needs_native_discovery());
        drop(watch);
        let all = service.subscribe();
        assert!(service.needs_native_discovery());
        drop(all);
        for (activity, age, expected) in [
            (SessionState::Idle, 0, false),
            (SessionState::Running, 0, true),
            (SessionState::WaitingApproval, 0, true),
            (SessionState::Idle, 7, true),
        ] {
            service.inner.lock().unwrap().runtime.insert(
                PARENT.into(),
                RuntimeObservation {
                    observed: Instant::now() - Duration::from_secs(age),
                    activity,
                    process_state: ProcessState::Running,
                    start: 1,
                    claude: None,
                },
            );
            assert_eq!(service.needs_native_discovery(), expected);
        }
    }

    /// Watching clients share one catalog: it is built again only after an
    /// event, and then shows what changed (ADR 0009).
    #[tokio::test]
    async fn the_watched_catalog_is_built_once_per_change() {
        let service = app_family();
        let watch = service.watch_catalog();
        let other = service.watch_catalog();
        let (first, catalog) = service.watched_catalog(&watch);
        let listed = |catalog: &CatalogSnapshot| {
            catalog
                .sessions
                .iter()
                .filter(|s| s.id.starts_with("session-"))
                .count()
        };
        assert_eq!(listed(&catalog), listed(&service.catalog_snapshot()));
        // Nothing sent since: every client gets the same build.
        let (again, same) = service.watched_catalog(&other);
        assert_eq!(again, first);
        assert!(Arc::ptr_eq(&catalog, &same));

        // A change is built once, for whichever client asks first.
        let row = app_rpc::row(
            crate::deepseek::PROVIDER,
            "session-22222222-2222-4222-8222-222222222222".into(),
            "7:1:1",
            model::SessionMeta {
                title: "another".into(),
                updated_unix: 2,
                ..Default::default()
            },
            1_000,
        );
        let mut rows: Vec<_> = service
            .inner
            .lock()
            .unwrap()
            .catalog
            .values()
            .cloned()
            .collect();
        rows.push(row);
        service.publish_app(
            crate::deepseek::PROVIDER,
            rows,
            Arc::new(|_| Ok(vec![])),
            None,
        );
        let (rebuilt, changed) = service.watched_catalog(&other);
        assert_eq!(rebuilt, first + 1);
        assert_eq!(listed(&changed), listed(&catalog) + 1);
        let (later, shared) = service.watched_catalog(&watch);
        assert_eq!(later, rebuilt);
        assert!(Arc::ptr_eq(&changed, &shared));

        // A burst counts once; a message does not change the catalog.
        for _ in 0..3 {
            let _ = service.events.send(Event::ListChanged);
        }
        assert_eq!(service.watched_catalog(&watch).0, rebuilt + 1);
        let _ = service.events.send(Event::Reset {
            session: PARENT.into(),
        });
        assert_eq!(service.watched_catalog(&other).0, rebuilt + 1);

        // Once nobody watches, the catalog stops following events and lets
        // go of its build; the next watcher gets a new one.
        drop((watch, other));
        assert!(service.catalog_feed.lock().unwrap().events.is_none());
        assert!(service.catalog_feed.lock().unwrap().current.is_none());
        let watch = service.watch_catalog();
        assert_eq!(service.watched_catalog(&watch).0, rebuilt + 2);
    }
}
