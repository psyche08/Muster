//! Operations on a session: send, compact, organize, interrupt.

use crate::*;

impl AgentService {
    /// Subagent transcripts are observations, never independent control targets.
    pub(crate) fn require_writable(&self, id: &str) -> Result<(), Error> {
        if self
            .inner
            .lock()
            .unwrap()
            .catalog
            .get(id)
            .is_some_and(|d| d.hidden)
        {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::SUBAGENT_TRANSCRIPTS_READ_ONLY_USE_PARENT
            )));
        }
        Ok(())
    }

    /// Refuses before any unlock or Accessibility work when no desktop input
    /// channel exists. Claude records which client wrote a session.
    pub fn require_desktop_input(&self, id: &str) -> Result<(), Error> {
        if Domain::of(id) == Domain::Cli {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::CLI_SESSIONS_USE_THEIR_NATIVE_PROVIDER
            )));
        }
        self.require_writable(id)?;
        if Domain::of(id) == Domain::Cloud {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::CLOUD_SESSION_NOT_DRIVEN_THROUGH_DESKTOP
            )));
        }
        // Driven through another app's interface (ADR 0011), the session
        // does not need its provider's desktop app to show it.
        if self.driven_by_plugin(id) {
            return Ok(());
        }
        let entry = {
            let inner = self.inner.lock().unwrap();
            if let Some(d) = inner.catalog.get(id) {
                if inner.orca_only(&self.config, d) {
                    drop(inner);
                    let reason = self.orca_unavailable();
                    log::warn!("Orca terminal route unavailable: {reason}");
                    return Err(reason);
                }
                if inner.orca_owners.uncertain(d) {
                    return Err(Error::Unavailable(crate::display!(
                        agent_errors::ORCA_IDENTITY_UNAVAILABLE
                    )));
                }
            }
            inner
                .catalog
                .get(id)
                .map(|d| (d.provider, d.entrypoint.clone(), d.archived))
        };
        match entry {
            Some((provider, entrypoint, archived)) => {
                provider
                    .driver()
                    .desktop_input(id, entrypoint.as_deref(), archived)
            }
            None => Ok(()),
        }
    }

    /// Only an attached desktop Accessibility controller may mutate a session.
    /// Transcript discovery never starts or resumes a provider CLI process.
    pub async fn complete(&self, id: &str) -> Result<String, Error> {
        self.controller(id)?.complete().await
    }

    /// Choices belong to the selected native session, not to a cached transcript.
    /// Whether archiving `id` is Muster's own (ADR 0004): no native window,
    /// no provider write, so it needs neither Accessibility nor Locked Use.
    pub fn archives_in_muster(&self, request: &muster_proto::v1::AgentOrganizeRequest) -> bool {
        request.action == muster_proto::v1::agent_organize_request::Action::Archive as i32
            && self
                .session(&request.session)
                .is_some_and(|s| s.muster_archivable)
    }

    pub async fn organize(
        &self,
        request: muster_proto::v1::AgentOrganizeRequest,
    ) -> Result<String, Error> {
        let session = self
            .session(&request.session)
            .ok_or_else(|| Error::NotFound(request.session.clone().into()))?;
        if self.archives_in_muster(&request) {
            let modified = self
                .inner
                .lock()
                .unwrap()
                .catalog
                .get(&session.id)
                .map_or(0, Discovered::modified_unix);
            // Archiving a CLI session also ends its idle child (ADR 0008,
            // amending archived ADR 0212). A busy child is left alone: its activity
            // brings the session back anyway.
            if Domain::of(&session.id) == Domain::Cli
                && let Some(cli) = &self.cli
            {
                match cli.release(&session.id).await {
                    Ok(_) | Err(Error::Conflict(_)) => {}
                    Err(error) => return Err(error),
                }
            }
            self.archive
                .archive(&session.id, session.updated_unix.max(modified))?;
            if Domain::of(&session.id) == Domain::Cli {
                let _ = self.events.send(Event::ListChanged);
            } else {
                self.rescan().await;
            }
            return Ok(request.session);
        }
        if self.orca_only(&session.id) {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::PROVIDER_HAS_NO_NATIVE_ORGANIZATION_CONTROLS
            )));
        }
        let config = self.config.clone();
        let requested = request.clone();
        let plan = control_guard::spawn_blocking(move || {
            organization::prepare(&config, &session, &requested)
        })
        .await
        .map_err(|e| Error::Unavailable(e.to_string().into()))??;
        if plan.no_op {
            return Ok(request.session);
        }
        self.controller(&request.session)?.organize(&plan).await?;
        let plan = Arc::new(plan);
        let until = Instant::now() + Duration::from_secs(8);
        loop {
            control_guard::check()?;
            let config = self.config.clone();
            let read = plan.clone();
            let confirmed =
                control_guard::spawn_blocking(move || organization::confirmed(&config, &read))
                    .await
                    .map_err(|e| Error::Unavailable(e.to_string().into()))?;
            if let Ok(Some(subject)) = confirmed {
                self.rescan().await;
                return Ok(subject);
            }
            if Instant::now() >= until {
                return Err(Error::UnknownOutcome(crate::display!(
                    agent_errors::NATIVE_FILES_DID_NOT_CONFIRM_ACTION
                )));
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }

    pub async fn model_options(
        &self,
        id: &str,
        set: Option<(&str, &str)>,
    ) -> Result<muster_proto::v1::AgentChatOptions, Error> {
        self.controller(id)?.model_options(set).await
    }

    pub async fn send(&self, id: &str, text: &str) -> Result<(), Error> {
        self.send_to(id, text).await.map(|_| ())
    }

    /// Read only the original native write's evidence, even after the
    /// controller detached. A matching guard persists its own ledger result.
    #[cfg(any(windows, target_os = "macos"))]
    pub async fn desktop_receipt(&self, id: &str, operation: &str) -> Result<Option<bool>, Error> {
        let Some(guard) = self.pending_desktop_write(id) else {
            return Ok(None);
        };
        let token = operation.to_owned();
        crate::control_guard::spawn_blocking(move || guard.confirmed_operation(&token))
            .await
            .map(Some)
            .map_err(|err| Error::Unavailable(err.to_string().into()))
    }

    /// A restarted host only reads the registered provider source. The
    /// caller verifies the original ledger binding before and after this I/O.
    pub async fn verify_send_checkpoint(&self, id: &str, text: String, data: Vec<u8>) -> bool {
        let Some(d) = self.inner.lock().unwrap().catalog.get(id).cloned() else {
            return false;
        };
        tokio::task::spawn_blocking(move || {
            crate::native_send::composer_text(&text, false)
                .is_ok_and(|t| crate::receipt::verify_checkpoint(&data, &d, &t))
        })
        .await
        .unwrap_or(false)
    }

    /// Existing controller only: no navigation, unlock, CLI fallback or send.
    pub async fn lookup_send(&self, id: &str, operation: &str) -> Result<bool, Error> {
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(confirmed) = self.desktop_receipt(id, operation).await? {
            return Ok(confirmed);
        }
        let controller = self.inner.lock().unwrap().controllers.get(id).cloned();
        match controller {
            Some(controller) => controller.lookup_send(operation).await,
            None => Ok(false),
        }
    }

    /// Sends and returns the session the text landed in: `id`, or the
    /// conversation a new desktop chat became.
    /// See [`Controller::release_unconfirmed`].
    pub fn release_unconfirmed(&self, id: &str, operation: &str) -> Result<(), Error> {
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(guard) = self.pending_desktop_write(id) {
            return guard.release(operation);
        }
        self.controller(id)?.release_unconfirmed(operation)
    }

    /// No controller creation or AX work: recovery also works after host restart.
    pub fn confirm_delivered(
        &self,
        id: &str,
        operation: &str,
        persist: &crate::control_guard::Confirmation,
    ) -> Result<(), Error> {
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(guard) = self.pending_desktop_write(id) {
            return guard.user_confirm(operation, persist);
        }
        let inner = self.inner.lock().unwrap();
        if let Some(controller) = inner.controllers.get(id) {
            controller.confirm_delivered(operation, persist)
        } else {
            persist()
        }
    }

    pub fn check_send_target(&self, id: &str) -> Result<(), Error> {
        let summary = if Domain::of(id) == Domain::Cli {
            self.cli.as_ref().and_then(|c| c.session(id))
        } else {
            Self::project_summary(&self.inner.lock().unwrap(), id)
        };
        // An ordinary session whose process exited goes on to be resumed by
        // the delivery path; only an ended side chat or an archive refuses.
        if let Some(reason) = summary.as_ref().and_then(side_chat::read_only_reason) {
            return Err(Error::Conflict(reason.into()));
        }
        if Domain::of(id) == Domain::SideChat {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::USE_SIDE_CHAT_ACTION_CONVERSATION
            )));
        }
        Ok(())
    }

    pub async fn send_to(&self, id: &str, text: &str) -> Result<String, Error> {
        self.send_prompt(id, text, false).await
    }

    /// A plugin route has not prepared a desktop window. Check the exact
    /// controller we dispatch to, even if the session changed in the FIFO.
    pub async fn send_to_plugin(&self, id: &str, text: &str) -> Result<String, Error> {
        self.send_prompt(id, text, true).await
    }

    async fn send_prompt(&self, id: &str, text: &str, plugin_only: bool) -> Result<String, Error> {
        self.check_send_target(id)?;
        if text.trim().is_empty() {
            return Err(Error::Invalid(crate::display!(agent_errors::EMPTY_MESSAGE)));
        }
        if !plugin_only && Domain::of(id) == Domain::Cloud {
            let (source, remote) = self.cloud_source(id)?;
            if !self.inner.lock().unwrap().cloud.contains_key(id) {
                return Err(Error::NotFound(crate::display!(
                    daemon_errors::SESSION_MISSING,
                    session = id
                )));
            }
            source.send(&remote, text).await?;
            // The prompt shows up in the session's events: read them soon.
            if let Some(entry) = self.inner.lock().unwrap().cloud.get_mut(id) {
                entry.last_used = Some(Instant::now());
            }
            self.cloud_wake.notify_one();
            return Ok(id.to_string());
        }
        let controller = self.controller(id)?;
        if plugin_only
            && (controller.kind() != ControllerKind::Plugin
                || controller.process_state() == ProcessState::Ended)
        {
            return Err(Error::Conflict(crate::display!(
                agent_errors::SELECTED_SESSION_CHANGED_UNOBSERVABLE
            )));
        }
        #[cfg(any(windows, target_os = "macos"))]
        if controller.kind() == ControllerKind::Plugin
            && let Some(guard) = self.pending_desktop_write(id)
        {
            guard.admit()?;
        }
        Ok(entered(controller)
            .send_to(text)
            .await?
            .unwrap_or_else(|| id.to_string()))
    }

    /// Runs the provider's own `/compact` in an idle desktop session, under the
    /// same checks as a send, without replacing a draft (ADR 0007).
    pub async fn compact(&self, id: &str) -> Result<(), Error> {
        self.require_desktop_input(id)?;
        entered(self.controller(id)?).compact().await
    }

    /// Whether the session's newest conversation record is a compaction.
    pub fn compacted(&self, id: &str) -> bool {
        let Some((path, provider)) = self
            .inner
            .lock()
            .unwrap()
            .catalog
            .get(id)
            .map(|d| (d.path.clone(), d.provider))
        else {
            return false;
        };
        idle_compact::compacted(&path, provider)
    }

    /// The sessions [`idle_compact::due`] picks at `now` whose transcript does
    /// not already end in a compaction, longest idle first. Transcripts are
    /// read outside the catalog lock.
    pub fn idle_compact_due(&self, now: u64) -> Vec<AgentSession> {
        let candidates: Vec<(AgentSession, PathBuf, Provider)> = {
            let inner = self.inner.lock().unwrap();
            // A running side chat counts: it is working from this transcript.
            let activity = Self::descendant_activity(&inner, true);
            inner
                .catalog
                .iter()
                .filter(|(_, d)| !d.hidden && !d.archived && d.provider.file_transcripts())
                .filter_map(|(id, d)| {
                    let mut session = Self::project_summary(&inner, id)?;
                    session.descendant_activity = activity.get(id).cloned().unwrap_or_default();
                    idle_compact::due(&session, now).then(|| (session, d.path.clone(), d.provider))
                })
                .collect()
        };
        let mut due: Vec<AgentSession> = candidates
            .into_iter()
            .filter(|(_, path, provider)| !idle_compact::compacted(path, *provider))
            .map(|(session, _, _)| session)
            .collect();
        due.sort_by(|a, b| {
            a.updated_unix
                .cmp(&b.updated_unix)
                .then_with(|| a.id.cmp(&b.id))
        });
        due
    }

    pub async fn interrupt(&self, id: &str) -> Result<(), Error> {
        self.require_writable(id)?;
        if Domain::of(id) == Domain::Cloud {
            let (source, _) = self.cloud_source(id)?;
            return Err(Error::Unavailable(crate::display!(
                agent_errors::CLOUD_NO_INTERRUPT,
                app = source.cloud().label
            )));
        }
        let controller = self
            .inner
            .lock()
            .unwrap()
            .controllers
            .get(id)
            .cloned()
            .ok_or_else(|| Error::Conflict(crate::display!(agent_errors::NO_CONTROLLER_SESSION)))?;
        entered(controller).interrupt().await
    }
}
