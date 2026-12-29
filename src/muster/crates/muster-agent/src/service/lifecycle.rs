//! Starting the service and its subscriptions.

use crate::service::watch::watch_homes;
use crate::*;

impl AgentService {
    /// CLI agent turns in progress in this daemon (ADR 0021), with the
    /// turns Muster continued in its own Codex child while the Codex app
    /// is closed (ADR 0005).
    pub fn cli_turns_running(&self) -> usize {
        let resumed = {
            #[cfg(target_os = "macos")]
            {
                self.resumed_turns_running()
            }
            #[cfg(not(target_os = "macos"))]
            {
                0
            }
        };
        self.cli.as_ref().map_or(0, |cli| cli.running_turns()) + resumed
    }

    pub fn start(config: AgentConfig) -> Arc<Self> {
        let (events, _) = broadcast::channel(1024);
        let (ctl_tx, ctl_rx) = mpsc::channel(256);
        let cloud = Self::cloud_sources(&config);
        let cli = config
            .cli_runtime
            .clone()
            .map(|runtime| cli::Source::new(runtime, events.clone()));
        let (predict, predict_rx) = match config.predictor {
            Some(_) => {
                let (tx, rx) = mpsc::unbounded_channel();
                (Some(tx), Some(rx))
            }
            None => (None, None),
        };
        let links = Provider::all()
            .filter_map(|p| Some((p, p.driver().link(&config)?)))
            .collect();
        let archive = Arc::new(muster_archive::Archive::open(config.muster_archive.clone()));
        let sides = side_chat::journal::Store::open(config.side_chat_db.as_deref())
            .map_err(|e| log::warn!("side chats unavailable: {e}"))
            .ok();
        let startup = config
            .history_cache
            .as_ref()
            .map(|_| super::startup::restore(&config).unwrap_or_default());
        let service = Arc::new(Self {
            runtime: tokio::runtime::Handle::current(),
            queue_reader: Mutex::new(queue::Reader::default()),
            activity_reader: Default::default(),
            pending_readers: Default::default(),
            history_warming: Mutex::new(HashSet::new()),
            #[cfg(any(windows, target_os = "macos"))]
            desktop_writes: Default::default(),
            #[cfg(target_os = "macos")]
            resumed_turns: Default::default(),
            #[cfg(target_os = "macos")]
            ending: Default::default(),
            #[cfg(target_os = "macos")]
            desktop_approvals: Default::default(),
            open_locks: Mutex::new(HashMap::new()),
            chatgpt_catalog: Mutex::new(chat_catalog::LocalCatalog::default()),
            config,
            inner: Mutex::new(Inner {
                sides,
                metadata_generation: 0,
                sections: Default::default(),
                rpc: HashMap::new(),
                catalog: HashMap::new(),
                startup,
                open: HashMap::new(),
                controllers: HashMap::new(),
                orca_owners: Default::default(),
                interactions: HashMap::new(),
                exited: HashSet::new(),
                runtime: HashMap::new(),
                chats: HashMap::new(),
                queued: HashMap::new(),
                cloud: HashMap::new(),
                watching: HashMap::new(),
                predictions: HashMap::new(),
            }),
            catalog_feed: Mutex::default(),
            scoped_receivers: Arc::new(()),
            events,
            controller_events: ctl_tx,
            cloud,
            cloud_wake: tokio::sync::Notify::new(),
            #[cfg(target_os = "macos")]
            discovery_wake: tokio::sync::Notify::new(),
            sources: Default::default(),
            scan_lock: Default::default(),
            metadata_lock: Default::default(),
            cli,
            links,
            predict,
            archive,
        });
        let (wake_tx, wake_rx) = mpsc::channel(1);
        let pending = Arc::new(Mutex::new(discovery::Changes::default()));
        let (watcher, complete) = watch_homes(&service.config, wake_tx.clone(), pending.clone());
        tokio::spawn(
            service
                .clone()
                .poll_loop(wake_rx, wake_tx, pending, watcher, complete),
        );
        tokio::spawn(service.clone().controller_loop(ctl_rx));
        if let Some(rx) = predict_rx {
            tokio::spawn(service.clone().prediction_loop(rx));
        }
        if !service.cloud.is_empty() {
            tokio::spawn(service.clone().cloud_loop());
        }
        if let Some(source) = service.cli.clone() {
            let weak = Arc::downgrade(&service);
            tokio::spawn(async move {
                let mut tick = 0u64;
                loop {
                    let Some(service) = weak.upgrade() else {
                        break;
                    };
                    if tick % 3 == 0 {
                        let titles = service
                            .inner
                            .lock()
                            .unwrap()
                            .catalog
                            .values()
                            .filter(|row| row.provider == claude::PROVIDER && row.custom_title)
                            .map(|row| (row.id.clone(), row.meta.title.clone()))
                            .collect();
                        let _ = source.discover_with_titles(Some(&titles)).await;
                    }
                    let watched: Vec<_> = service
                        .inner
                        .lock()
                        .unwrap()
                        .watching
                        .keys()
                        .filter(|id| Domain::of(id) == Domain::Cli)
                        .cloned()
                        .collect();
                    source.watch(&watched);
                    for id in watched {
                        let _ = source.refresh(&id).await;
                    }
                    drop(service);
                    tick = tick.wrapping_add(1);
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            });
        }
        service
    }

    pub fn cli_source(&self) -> Result<&Arc<cli::Source>, Error> {
        self.cli.as_ref().ok_or_else(|| {
            Error::Unavailable(crate::display!(
                agent_errors::CLI_SESSIONS_UNAVAILABLE_DEVICE
            ))
        })
    }

    pub fn watch_session(self: &Arc<Self>, session: &str) -> SessionWatch {
        {
            let mut inner = self.inner.lock().unwrap();
            let count = inner.watching.entry(session.to_owned()).or_default();
            *count += 1;
            #[cfg(target_os = "macos")]
            if *count == 1 && !inner.controllers.contains_key(session) {
                self.discovery_wake.notify_one();
            }
        }
        self.cloud_wake.notify_one();
        // A suggestion for the turn that ended before anyone watched.
        self.want_prediction(session);
        SessionWatch {
            service: self.clone(),
            session: session.to_owned(),
        }
    }

    /// A permit survives a simultaneous OS event or an in-flight discovery.
    #[cfg(target_os = "macos")]
    pub async fn discovery_requested(&self) {
        self.discovery_wake.notified().await;
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// Single-session watches register the session separately after
    /// authorization. A legacy unfiltered watch consumes all messages.
    pub fn watch_events(&self, scoped: bool) -> WatchEvents {
        let receiver = self.subscribe();
        WatchEvents {
            _scoped: scoped.then(|| self.scoped_receivers.clone()),
            receiver,
        }
    }

    pub(crate) fn all_transcripts_watched(&self) -> bool {
        let scoped = Arc::strong_count(&self.scoped_receivers) - 1;
        self.events.receiver_count() > scoped
    }

    /// A weak binding so a periodic native observer cannot retain the
    /// service that owns its controller.
    pub fn observation_demand(
        self: &Arc<Self>,
        session: &str,
    ) -> Arc<dyn Fn() -> bool + Send + Sync> {
        let agent = Arc::downgrade(self);
        let id = session.to_owned();
        Arc::new(move || {
            agent.upgrade().is_some_and(|agent| {
                let inner = agent.inner.lock().unwrap();
                agent.all_transcripts_watched()
                    || inner.watching.contains_key(&id)
                    || inner
                        .open
                        .get(&id)
                        .is_some_and(|row| row.last_used.elapsed() < Duration::from_secs(10))
            })
        })
    }

    pub fn controller_events(&self) -> mpsc::Sender<(String, ControllerEvent)> {
        self.controller_events.clone()
    }

    /// Controllers outlive a single Locked Use transaction and its runtime.
    pub fn controller_runtime(&self) -> tokio::runtime::Handle {
        self.runtime.clone()
    }

    /// Whether anyone follows agent events now (an open watch).
    pub fn watched(&self) -> bool {
        self.events.receiver_count() > 0
    }
}
