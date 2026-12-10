//! The providers' cloud sessions: listing, following, reading and projecting them.

use crate::*;

impl AgentService {
    /// A cloud source for every provider whose profile declares one and
    /// whose CLI home (where its credentials live) is known.
    pub(crate) fn cloud_sources(config: &AgentConfig) -> Vec<Arc<cloud::Source>> {
        let Some(http) = &config.cloud_http else {
            return Vec::new();
        };
        Provider::all()
            .filter_map(|provider| {
                let cloud = provider.profile().cloud?;
                let home = config.home(provider)?.clone();
                Some(Arc::new(cloud::Source::new(
                    provider,
                    cloud,
                    home,
                    http.clone(),
                )))
            })
            .collect()
    }

    /// The cloud source of a session id, if it is a cloud session.
    pub(crate) fn cloud_source(&self, id: &str) -> Result<(Arc<cloud::Source>, String), Error> {
        let (provider, remote) = cloud::parse(id).ok_or_else(|| {
            Error::NotFound(crate::display!(
                daemon_errors::SESSION_MISSING,
                session = id
            ))
        })?;
        self.cloud
            .iter()
            .find(|s| s.provider() == provider)
            .cloned()
            .map(|s| (s, remote.to_string()))
            .ok_or_else(|| {
                Error::Unavailable(crate::display!(
                    agent_errors::CLOUD_SESSIONS_OFF,
                    app = provider.profile().app.agent_label
                ))
            })
    }

    /// Keeps catalog polling at each profile's cadence while refreshing
    /// visible transcripts every two seconds.
    pub(crate) async fn cloud_loop(self: Arc<Self>) {
        let mut failures: HashMap<Provider, String> = HashMap::new();
        let mut listed: HashMap<Provider, Instant> = HashMap::new();
        let mut read: HashMap<String, Instant> = HashMap::new();
        loop {
            for source in &self.cloud {
                let provider = source.provider();
                if listed
                    .get(&provider)
                    .is_some_and(|at| at.elapsed() < source.poll())
                {
                    continue;
                }
                listed.insert(provider, Instant::now());
                match source.list().await {
                    Ok(sessions) => {
                        if failures.remove(&provider).is_some() {
                            log::info!("{} reachable again", source.cloud().label);
                        }
                        self.merge_cloud(provider, sessions);
                    }
                    Err(error) => {
                        let text = error.to_string();
                        if failures.get(&provider) != Some(&text) {
                            log::warn!("{}: {text}", source.cloud().label);
                            failures.insert(provider, text);
                        }
                    }
                }
            }
            let ids: Vec<String> = {
                let inner = self.inner.lock().unwrap();
                inner
                    .cloud
                    .iter()
                    .filter(|(id, e)| {
                        let watched = inner.watching.contains_key(*id);
                        let cadence = if watched {
                            Duration::from_secs(2)
                        } else {
                            self.cloud
                                .iter()
                                .find(|s| s.provider() == e.provider)
                                .unwrap()
                                .poll()
                        };
                        e.opened
                            && (watched || Self::cloud_followed(e, self.config.idle_evict))
                            && read.get(*id).is_none_or(|at| at.elapsed() >= cadence)
                    })
                    .map(|(id, _)| id.clone())
                    .collect()
            };
            for id in ids {
                read.insert(id.clone(), Instant::now());
                if let Err(error) = self.read_cloud(&id).await {
                    log::debug!("cloud read {id}: {error}");
                }
            }
            let interval = self
                .cloud
                .iter()
                .map(|s| s.poll())
                .min()
                .unwrap_or(Duration::from_secs(60));
            let followed = {
                let inner = self.inner.lock().unwrap();
                inner
                    .cloud
                    .values()
                    .any(|e| Self::cloud_followed(e, self.config.idle_evict))
            };
            let watching_cloud = {
                let inner = self.inner.lock().unwrap();
                read.retain(|id, _| inner.cloud.contains_key(id));
                inner
                    .watching
                    .keys()
                    .any(|id| Domain::of(id) == Domain::Cloud)
            };
            let wait = if watching_cloud {
                Duration::from_secs(2)
            } else if self.watched() || followed {
                interval
            } else {
                interval * 4
            };
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = self.cloud_wake.notified() => {}
            }
        }
    }

    pub(crate) fn cloud_followed(entry: &CloudEntry, idle: Duration) -> bool {
        entry.last_used.is_some_and(|at| at.elapsed() < idle)
    }

    /// Takes a provider's listing into the catalog of cloud sessions.
    pub(crate) fn merge_cloud(&self, provider: Provider, sessions: Vec<cloud::RemoteSession>) {
        let mut emitted = Vec::new();
        {
            let mut inner = self.inner.lock().unwrap();
            let listed: HashSet<String> = sessions
                .iter()
                .map(|s| cloud::session_id(provider, &s.remote_id))
                .collect();
            let before = inner.cloud.len();
            inner
                .cloud
                .retain(|id, e| e.provider != provider || listed.contains(id));
            let mut changed = inner.cloud.len() != before;
            for remote in sessions {
                let id = cloud::session_id(provider, &remote.remote_id);
                match inner.cloud.get_mut(&id) {
                    Some(entry) => {
                        if entry.remote != remote {
                            let state_changed = entry.remote.state != remote.state;
                            // A read knows the state and title better than
                            // the listing while it follows the session.
                            let followed = entry.opened;
                            let (state, outcome, title) = if followed {
                                (
                                    entry.remote.state,
                                    entry.remote.outcome,
                                    entry.remote.title.clone(),
                                )
                            } else {
                                (remote.state, remote.outcome, remote.title.clone())
                            };
                            entry.remote = cloud::RemoteSession {
                                state,
                                outcome,
                                title,
                                ..remote
                            };
                            changed = true;
                            if state_changed && !followed {
                                emitted.push(id.clone());
                            }
                        }
                    }
                    None => {
                        inner.cloud.insert(
                            id,
                            CloudEntry {
                                provider,
                                remote,
                                transcript: Arc::new(tokio::sync::Mutex::new(None)),
                                opened: false,
                                messages: Vec::new(),
                                last_used: None,
                                error: None,
                            },
                        );
                        changed = true;
                    }
                }
            }
            let states: Vec<Event> = emitted
                .iter()
                .filter_map(|id| Self::project_cloud(&inner, id))
                .map(|session| Event::State(Box::new(session)))
                .collect();
            emitted.clear();
            for ev in states {
                let _ = self.events.send(ev);
            }
            if changed {
                let _ = self.events.send(Event::ListChanged);
            }
        }
    }

    /// Refreshes a cloud session immediately when history is requested.
    pub(crate) async fn ensure_cloud_open(&self, id: &str) -> Result<(), Error> {
        {
            let mut inner = self.inner.lock().unwrap();
            let Some(entry) = inner.cloud.get_mut(id) else {
                return Err(Error::NotFound(crate::display!(
                    daemon_errors::SESSION_MISSING,
                    session = id
                )));
            };
            entry.last_used = Some(Instant::now());
        }
        // Opening/reopening asks the provider now, never waits for the next poll.
        self.read_cloud(id).await?;
        Ok(())
    }

    /// One read of a cloud session, applying what it brought.
    pub(crate) async fn read_cloud(&self, id: &str) -> Result<(), Error> {
        let (source, remote_id) = self.cloud_source(id)?;
        let (transcript, remote) = {
            let inner = self.inner.lock().unwrap();
            let Some(entry) = inner.cloud.get(id) else {
                return Err(Error::NotFound(crate::display!(
                    daemon_errors::SESSION_MISSING,
                    session = id
                )));
            };
            (entry.transcript.clone(), entry.remote.clone())
        };
        // Serialize reads and keep the cursor in its guard even if a caller is
        // cancelled. A concurrent first read must not return an empty cache.
        let mut cursor = transcript.lock().await;
        let mut next = cursor.clone().unwrap_or_else(|| source.transcript(&remote));
        let fetched = source.read(&remote_id, &mut next).await;
        let mut emitted = Vec::new();
        {
            let mut inner = self.inner.lock().unwrap();
            let Some(entry) = inner.cloud.get_mut(id) else {
                return Ok(());
            };
            entry.opened = true;
            let fetched = match fetched {
                Ok(fetched) => {
                    entry.error = None;
                    *cursor = Some(next);
                    fetched
                }
                Err(error) => {
                    let text = error.to_string();
                    if entry.error.as_deref() != Some(&text) {
                        log::warn!("{} read {}: {text}", source.cloud().label, remote_id);
                        entry.error = Some(text.clone());
                    }
                    return Err(error.into());
                }
            };
            let mut touched = false;
            if fetched.replace {
                if entry.messages != fetched.messages {
                    entry.messages = fetched.messages;
                    emitted.push(Event::Reset {
                        session: id.to_string(),
                    });
                    touched = true;
                }
            } else if !fetched.messages.is_empty() {
                for m in &fetched.messages {
                    emitted.push(Event::Message {
                        session: id.to_string(),
                        message: Box::new(m.to_proto()),
                    });
                }
                if let Some(last) = fetched.messages.last() {
                    entry.remote.updated_unix = entry.remote.updated_unix.max(last.ts_unix);
                }
                entry.messages.extend(fetched.messages);
                touched = true;
            }
            if let Some(state) = fetched.state
                && entry.remote.state != state
                && !entry.remote.archived
            {
                entry.remote.state = state;
                touched = true;
            }
            if let Some(outcome) = fetched.outcome
                && entry.remote.outcome != outcome
                && !entry.remote.archived
            {
                entry.remote.outcome = outcome;
                touched = true;
            }
            if let Some(title) = fetched.title
                && !title.is_empty()
                && entry.remote.title != title
            {
                entry.remote.title = title;
                touched = true;
            }
            if touched {
                if let Some(session) = Self::project_cloud(&inner, id) {
                    emitted.push(Event::State(Box::new(session)));
                }
                emitted.push(Event::ListChanged);
            }
        }
        for ev in emitted {
            let _ = self.events.send(ev);
        }
        Ok(())
    }

    pub(crate) fn project_cloud(inner: &Inner, id: &str) -> Option<AgentSession> {
        let entry = inner.cloud.get(id)?;
        Some(AgentSession {
            id: id.to_string(),
            provider: entry.provider.as_str().into(),
            title: entry.remote.title.clone(),
            // Shown where a local session shows its directory.
            cwd: entry.remote.repo.clone(),
            state: entry.remote.state.as_str().into(),
            // A failed or stopped cloud turn ends that turn, not the
            // conversation: the list shows it as the last turn's outcome
            // (ADR 0383).
            last_turn_outcome: if entry.remote.state == SessionState::Ended {
                entry.remote.outcome.into()
            } else {
                String::new()
            },
            process_state: if entry.remote.archived {
                ProcessState::Ended
            } else {
                ProcessState::Running
            }
            .as_str()
            .into(),
            updated_unix: entry.remote.updated_unix,
            message_count: entry.messages.len() as u32,
            controller: ControllerKind::Cloud.as_str().into(),
            archived: entry.remote.archived,
            device_id: String::new(),
            device_name: String::new(),
            mode: "cloud".into(),
            ..Default::default()
        })
    }
}
