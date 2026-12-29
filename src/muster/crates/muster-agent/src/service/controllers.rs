//! Attached controllers and their events.

use crate::*;

impl Inner {
    pub(super) fn orca_only(&self, config: &AgentConfig, d: &Discovered) -> bool {
        config.in_orca_agent_home(&d.path) || self.orca_owners.contains(d)
    }

    pub(crate) fn desktop_excluded(&self, config: &AgentConfig, d: &Discovered) -> bool {
        self.orca_only(config, d) || self.orca_owners.uncertain(d)
    }

    pub(super) fn discard_desktop(&mut self, id: &str) {
        if self.controllers.get(id).is_some_and(|c| {
            c.kind() == ControllerKind::NativeApp
                || (c.kind() == ControllerKind::Plugin && !c.orca_terminal())
        }) {
            self.controllers.remove(id);
            self.interactions.retain(|_, owner| owner != id);
        }
    }
}

impl AgentService {
    /// History and provider scopes keep their original identity. Only the
    /// host of the terminal may write, including after a pane disappears.
    pub fn orca_only(&self, id: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        inner
            .catalog
            .get(id)
            .is_some_and(|d| inner.orca_only(&self.config, d))
    }

    /// Close the race between terminal creation and discovery. A new link
    /// can only remove desktop authority. Live RPC still supplies the pane.
    pub async fn check_terminal_owner(&self, id: &str) -> Result<(), Error> {
        use orca_ide::identity;
        let Some(home) = self.config.orca.home.as_ref() else {
            return Ok(());
        };
        let Some((agent, launch)) = ({
            let inner = self.inner.lock().unwrap();
            inner.catalog.get(id).and_then(|d| {
                Some((
                    identity::Agent::for_provider(d.provider.as_str())?,
                    d.launch,
                ))
            })
        }) else {
            return Ok(());
        };
        if self.orca_only(id) {
            return Ok(());
        }
        let (home, key) = (home.clone(), id.to_owned());
        let linked = tokio::task::spawn_blocking(move || identity::linked(&home, agent, &key))
            .await
            .map_err(|e| Error::Unavailable(e.to_string().into()))?;
        match linked {
            Ok(true) => self.bind_terminal(id, agent),
            Ok(false) => {
                if launch == "cli" {
                    log::info!(
                        "Terminal route: no local Orca identity for {} CLI",
                        agent.as_str()
                    );
                }
            }
            Err(_) if launch != "desktop" => {
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::ORCA_IDENTITY_UNAVAILABLE
                )));
            }
            Err(_) => {}
        }
        Ok(())
    }

    /// Resolve only catalog-owned transcripts. Migrated Codex history is
    /// shared by all threads, so follow its verified per-thread rollout.
    pub fn translation_source(&self, id: &str, provider: &str) -> Option<std::path::PathBuf> {
        let session = self.discovered(id)?;
        if session.provider.as_str() != provider || session.id != id {
            return None;
        }
        if crate::codex_history::is(&session) {
            return crate::codex_history::receipt_rollout(&session);
        }
        session.path.is_file().then_some(session.path)
    }

    /// The conversation Muster lists under `id`.
    pub(crate) fn discovered(&self, id: &str) -> Option<crate::viewer::Discovered> {
        self.inner.lock().unwrap().catalog.get(id).cloned()
    }

    /// A Codex or Claude Code CLI session that Orca's identity record does
    /// not name, while Orca runs (ADR 0011): its agent, its record, and
    /// Orca's data directory and live link. The daemon then looks for the
    /// CLI's process in one of Orca's terminals. `None` for any other
    /// session, and for one already driven through a plugin.
    pub fn unnamed_terminal_cli(
        &self,
        id: &str,
    ) -> Option<(
        orca_ide::identity::Agent,
        std::path::PathBuf,
        std::path::PathBuf,
        Arc<orca_ide::live::Bridge>,
    )> {
        use orca_ide::identity;
        let home = self.config.orca.home.clone()?;
        if self.driven_by_plugin(id) || self.orca_only(id) {
            return None;
        }
        let (agent, path) = {
            let inner = self.inner.lock().unwrap();
            let d = inner.catalog.get(id)?;
            if d.launch != "cli" {
                return None;
            }
            (
                identity::Agent::for_provider(d.provider.as_str())?,
                d.path.clone(),
            )
        };
        if identity::linked(&home, agent, id).unwrap_or(true) {
            return None;
        }
        let bridge = self
            .links
            .iter()
            .find(|(p, _)| *p == orca_ide::PROVIDER)
            .and_then(|(_, l)| l.clone().as_any().downcast::<orca_ide::live::Bridge>().ok())?;
        bridge.serving().ok()?;
        Some((agent, path, home, bridge))
    }

    pub(crate) fn bind_terminal(&self, id: &str, agent: orca_ide::identity::Agent) {
        let mut inner = self.inner.lock().unwrap();
        if inner
            .catalog
            .get(id)
            .is_some_and(|d| d.provider.as_str() == agent.provider())
        {
            inner.orca_owners.remember(agent, id.to_owned());
            inner.discard_desktop(id);
        }
    }

    pub(crate) fn orca_unavailable(&self) -> Error {
        let online = self
            .links
            .iter()
            .find(|(p, _)| *p == orca_ide::PROVIDER)
            .and_then(|(_, l)| l.clone().as_any().downcast::<orca_ide::live::Bridge>().ok())
            .is_some_and(|b| b.serving().is_ok());
        if online {
            Error::Unavailable(crate::display!(agent_errors::ORCA_TERMINAL_UNBOUND))
        } else {
            Error::Unavailable(crate::display!(
                agent_errors::ORCA_NOT_RUNNING_MAC_ORCA_VERSION
            ))
        }
    }

    /// Whether a send to `session` that just failed may be typed into the
    /// session's Orca terminal through Accessibility: `None` unless the
    /// failure was Orca's runtime not answering before anything was
    /// dispatched; otherwise the terminal's last known place, or why it
    /// cannot be used (ADR 0011). Answered once per failure.
    pub fn orca_ax_fallback(
        &self,
        session: &str,
    ) -> Option<Result<orca_ide::ax_fallback::Mark, Error>> {
        self.links
            .iter()
            .find(|(p, _)| *p == orca_ide::PROVIDER)
            .and_then(|(_, l)| l.clone().as_any().downcast::<orca_ide::live::Bridge>().ok())
            .and_then(|bridge| bridge.ax_fallback(session))
    }

    /// The ids of the transcript's recent messages, and the time of the
    /// newest in Unix seconds: what a typed message is compared against.
    pub async fn transcript_before_typing(
        &self,
        session: &str,
    ) -> Result<(std::collections::HashSet<String>, Option<u64>), Error> {
        // Opened by the first read, brought up to date by the poll.
        self.messages(session, 1, None).await?;
        self.poll_transcripts(vec![session.to_owned()]);
        let (messages, _) = self.messages(session, 200, None).await?;
        let newest = messages.iter().map(|m| m.ts_unix).max();
        Ok((messages.into_iter().map(|m| m.id).collect(), newest))
    }

    /// Watches the session's transcript for `text` as a new user message
    /// after it was typed into Orca's terminal (ADR 0011). Unconfirmed is
    /// an unknown outcome: the message is never typed again.
    pub async fn orca_ax_receipt(
        &self,
        session: &str,
        before: &std::collections::HashSet<String>,
        text: &str,
    ) -> Result<(), Error> {
        use orca_ide::ax_fallback::{RECEIPT_WAIT, Receipt, receipt, settled};
        let deadline = std::time::Instant::now() + RECEIPT_WAIT;
        loop {
            self.poll_transcripts(vec![session.to_owned()]);
            let (messages, _) = self.messages(session, 200, None).await?;
            let rows: Vec<(String, String, String)> = messages
                .into_iter()
                .map(|m| (m.id, m.role, m.text))
                .collect();
            let seen = receipt(before, &rows, text);
            if seen != Receipt::Unseen || std::time::Instant::now() >= deadline {
                return settled(seen);
            }
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
    }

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
                    // The window's copy of an approval answered over IPC
                    // stays out of sight (ADR 0005).
                    #[cfg(target_os = "macos")]
                    let withdrawn =
                        interaction.kind == "approval" && self.desktop_approvals_own(&session);
                    #[cfg(not(target_os = "macos"))]
                    let withdrawn = false;
                    self.inner
                        .lock()
                        .unwrap()
                        .interactions
                        .insert(interaction.id.clone(), session.clone());
                    if !withdrawn {
                        let _ = self.events.send(Event::Interaction(interaction));
                    }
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
                        #[cfg(target_os = "macos")]
                        if inner.controllers[&session].kind() == ControllerKind::NativeApp {
                            self.discovery_wake.notify_one();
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
            if (!controller.orca_terminal()
                && inner
                    .catalog
                    .get(&id)
                    .is_some_and(|d| inner.desktop_excluded(&self.config, d)))
                || inner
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
    pub async fn native_surface_ready(&self, id: &str) -> Result<bool, Error> {
        let controller = self.inner.lock().unwrap().controllers.get(id).cloned();
        match controller {
            Some(c) if c.kind() == ControllerKind::NativeApp => c.native_surface_ready().await,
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
        if inner
            .catalog
            .get(id)
            .is_some_and(|d| inner.desktop_excluded(&self.config, d))
            && !inner.controllers.get(id).is_some_and(|c| c.orca_terminal())
        {
            drop(inner);
            return Err(self.orca_unavailable());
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
