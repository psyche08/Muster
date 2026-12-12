//! Attached controllers and their events.

use crate::*;

impl AgentService {
    pub(crate) async fn controller_loop(
        self: Arc<Self>,
        mut rx: mpsc::Receiver<(String, ControllerEvent)>,
    ) {
        while let Some((session, event)) = rx.recv().await {
            match event {
                ControllerEvent::State(_) => {
                    let projected = Self::project_locked(&self.inner.lock().unwrap(), &session);
                    if let Some(s) = projected {
                        let _ = self.events.send(Event::State(Box::new(s)));
                    }
                }
                ControllerEvent::Interaction(interaction) => {
                    #[cfg(target_os = "macos")]
                    if self
                        .callback_cards(&session)
                        .iter()
                        .any(|card| claude_peer::callback::replaces(card, &interaction))
                    {
                        continue;
                    }
                    self.inner
                        .lock()
                        .unwrap()
                        .interactions
                        .insert(interaction.id.clone(), session.clone());
                    let _ = self.events.send(Event::Interaction(interaction));
                }
                ControllerEvent::Resolved { interaction } => {
                    self.inner.lock().unwrap().interactions.remove(&interaction);
                    let _ = self.events.send(Event::InteractionResolved {
                        session,
                        interaction,
                    });
                }
                ControllerEvent::Detached { process } => {
                    let projected = {
                        let mut inner = self.inner.lock().unwrap();
                        // A late exit from an older app launch cannot detach its replacement.
                        if !inner
                            .controllers
                            .get(&session)
                            .is_some_and(|c| c.process_identity() == process)
                        {
                            continue;
                        }
                        inner.controllers.remove(&session);
                        inner.exited.insert(session.clone());
                        inner.interactions.retain(|_, s| s != &session);
                        Self::project_locked(&inner, &session)
                    };
                    if let Some(s) = projected {
                        let _ = self.events.send(Event::State(Box::new(s)));
                    }
                }
            }
        }
    }

    /// Attaches a controller musterd built from a platform channel.
    pub fn attach(&self, controller: Arc<dyn Controller>) {
        let id = controller.session_id();
        {
            let mut inner = self.inner.lock().unwrap();
            inner.exited.remove(&id);
            inner.controllers.insert(id.clone(), controller);
        }
        if let Some(s) = self.session(&id) {
            let _ = self.events.send(Event::State(Box::new(s)));
        }
    }

    /// Attaches a desktop Accessibility controller unless one is already
    /// attached to a live app process for this session. A background scan
    /// and an operation can both find the session unattached; the first one
    /// wins, so an in-flight write and its unknown-outcome replay guard are
    /// never replaced by a fresh controller. Returns whether it attached.
    pub fn attach_native(&self, controller: Arc<dyn Controller>) -> bool {
        let id = controller.session_id();
        {
            let mut inner = self.inner.lock().unwrap();
            if inner
                .controllers
                .get(&id)
                .is_some_and(|existing| existing.process_state() != ProcessState::Ended)
            {
                return false;
            }
            inner.exited.remove(&id);
            inner.controllers.insert(id.clone(), controller);
        }
        if let Some(s) = self.session(&id) {
            let _ = self.events.send(Event::State(Box::new(s)));
        }
        true
    }

    /// The sessions a controller of `kind` drives, with the app launch
    /// each is bound to.
    pub fn controllers_of(&self, kind: ControllerKind) -> Vec<(String, ProcessIdentity)> {
        self.inner
            .lock()
            .unwrap()
            .controllers
            .iter()
            .filter(|(_, c)| c.kind() == kind)
            .map(|(id, c)| (id.clone(), c.process_identity()))
            .collect()
    }

    /// The apps whose sessions are driven through an interface of their
    /// own, each with the link musterd reads on the link's period
    /// (`app_link::AppLink::refresh`).
    pub fn app_links(&self) -> Vec<(Provider, Arc<dyn app_link::AppLink>)> {
        self.links.clone()
    }

    /// DeepSeek Harness's Muster plugin, for the callers that speak its
    /// task contract.
    pub fn deepseek_link(&self) -> Option<Arc<deepseek_app::Link>> {
        let (_, link) = self
            .links
            .iter()
            .find(|(provider, _)| *provider == crate::deepseek::PROVIDER)?;
        link.clone().as_any().downcast().ok()
    }

    /// Whether a controller is attached to this session id.
    pub fn has_controller(&self, id: &str) -> bool {
        self.inner.lock().unwrap().controllers.contains_key(id)
    }

    /// Keep live or temporarily unobservable controllers, including their
    /// unknown-delivery guards. Only a confirmed process exit permits reattach.
    pub fn retains_native_controller(&self, id: &str) -> bool {
        self.inner
            .lock()
            .unwrap()
            .controllers
            .get(id)
            .is_some_and(|c| {
                c.kind() == ControllerKind::NativeApp && c.process_state() != ProcessState::Ended
            })
    }

    /// Clone before OS calls: never hold the catalog mutex across Accessibility IPC.
    pub fn native_surface_ready(&self, id: &str) -> Result<bool, Error> {
        let controller = self.inner.lock().unwrap().controllers.get(id).cloned();
        match controller {
            Some(c) if c.kind() == ControllerKind::NativeApp => c.native_surface_ready(),
            _ => Ok(false),
        }
    }

    pub fn inspection_navigation(&self, id: &str) -> native_navigation::restore::Navigation {
        let controller = self.inner.lock().unwrap().controllers.get(id).cloned();
        let hint = controller.and_then(|c| c.inspection_window());
        native_navigation::restore::Navigation::for_inspection(id, hint)
    }

    pub(crate) fn controller(&self, id: &str) -> Result<Arc<dyn Controller>, Error> {
        let inner = self.inner.lock().unwrap();
        if inner.catalog.get(id).is_some_and(|d| d.hidden) {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::SUBAGENT_TRANSCRIPTS_READ_ONLY_USE_PARENT
            )));
        }
        if let Some(controller) = inner.controllers.get(id) {
            return Ok(controller.clone());
        }
        if Domain::of(id) == Domain::Cloud {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::CLOUD_SESSION_TAKES_PROMPTS_ONLY_ANSWER
            )));
        }
        if Domain::of(id) == Domain::Chat {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::NO_ACCESSIBILITY_CONTROLLER_OPEN_CONVERSATION
            )));
        }
        if !inner.catalog.contains_key(id) {
            return Err(Error::NotFound(crate::display!(
                daemon_errors::SESSION_MISSING,
                session = id
            )));
        }
        Err(Error::Unavailable(crate::display!(
            agent_errors::NO_ACCESSIBILITY_CONTROLLER_OPEN_SESSION_DESKTOP
        )))
    }
}
