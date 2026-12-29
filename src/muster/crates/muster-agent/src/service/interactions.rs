//! Queued prompts, question cards, pending interactions and their answers.

use crate::*;

impl AgentService {
    pub fn queued_messages(&self, session: &str) -> Result<Vec<queue::QueuedMessage>, Error> {
        self.queue_in_pass(session, &mut queue::Poll::default())
    }

    fn queue_in_pass(
        &self,
        session: &str,
        pass: &mut queue::Poll,
    ) -> Result<Vec<queue::QueuedMessage>, Error> {
        let discovered = self.inner.lock().unwrap().catalog.get(session).cloned();
        let Some(discovered) = discovered.filter(|d| !d.hidden) else {
            return Ok(Vec::new());
        };
        if app_rpc::is(&discovered) && discovered.provider == orca_ide::PROVIDER {
            let Some(bridge) = self
                .links
                .iter()
                .find(|(p, _)| *p == discovered.provider)
                .and_then(|(_, l)| l.clone().as_any().downcast::<orca_ide::live::Bridge>().ok())
            else {
                return Ok(vec![]);
            };
            return Ok(bridge
                .cards(session)?
                .into_iter()
                .map(|(_, row)| row)
                .collect());
        }
        let driver = discovered.provider.driver();
        let mut messages = driver.queued(
            &self.config,
            &mut self.queue_reader.lock().unwrap(),
            &discovered,
            pass,
        )?;
        // Only a conversation open in the app shows the row controls.
        if driver.queue_follows_desktop_input()
            && !messages.is_empty()
            && self.require_desktop_input(session).is_err()
        {
            for message in &mut messages {
                message.can_send = false;
                message.can_delete = false;
            }
        }
        Ok(messages)
    }

    pub fn queue_source(self: &Arc<Self>, session: &str) -> queue::Source {
        let agent = Arc::downgrade(self);
        let session = session.to_owned();
        Arc::new(move || {
            agent
                .upgrade()
                .ok_or_else(|| Error::Unavailable(crate::display!(agent_errors::AGENT_STOPPED)))?
                .queued_messages(&session)
        })
    }

    pub(crate) fn poll_queues(&self) {
        let all = self.all_transcripts_watched();
        let ids: Vec<_> = {
            let inner = self.inner.lock().unwrap();
            if !all && inner.watching.is_empty() {
                return;
            }
            inner
                .open
                .keys()
                .filter(|id| {
                    inner.watching.contains_key(*id) || (all && !inner.rpc.contains_key(*id))
                })
                .cloned()
                .collect()
        };
        let mut pass = queue::Poll::default();
        for session in ids {
            let Ok(messages) = self.queue_in_pass(&session, &mut pass) else {
                continue;
            };
            let current: Vec<_> = messages.iter().map(|m| m.interaction(&session)).collect();
            let old = self
                .inner
                .lock()
                .unwrap()
                .queued
                .insert(session.clone(), current.clone())
                .unwrap_or_default();
            for item in &old {
                if !current.iter().any(|q| q.id == item.id) {
                    let _ = self.events.send(Event::InteractionResolved {
                        session: session.clone(),
                        interaction: item.id.clone(),
                    });
                }
            }
            for item in current {
                if !old.contains(&item) {
                    let _ = self.events.send(Event::Interaction(item));
                }
            }
        }
    }

    pub fn send_receipt_source(self: &Arc<Self>, session: &str) -> receipt::Source {
        let agent = Arc::downgrade(self);
        let session = session.to_string();
        Arc::new(move |text| {
            let agent = agent
                .upgrade()
                .ok_or_else(|| Error::Unavailable(crate::display!(agent_errors::AGENT_STOPPED)))?;
            let record = agent
                .inner
                .lock()
                .unwrap()
                .catalog
                .get(&session)
                .cloned()
                .ok_or_else(|| {
                    Error::NotFound(crate::display!(
                        daemon_errors::SESSION_MISSING,
                        session = session
                    ))
                })?;
            receipt::Receipt::for_session(&record, text).map_err(|e| {
                Error::Unavailable(crate::display!(
                    agent_errors::SEND_RECEIPT_UNOBSERVABLE,
                    e = e
                ))
            })
        })
    }

    pub fn question_source(self: &Arc<Self>, session: &str) -> questions::Source {
        let agent = Arc::downgrade(self);
        let session = session.to_string();
        type Cache = (
            (std::path::PathBuf, SystemTime, u64),
            Option<questions::Snapshot>,
        );
        let cache: Mutex<Option<Cache>> = Mutex::new(None);
        let tracked: Mutex<Option<crate::provider::QuestionReader>> = Mutex::new(None);
        Arc::new(move || {
            let agent = agent.upgrade()?;
            let mut d = agent.inner.lock().ok()?.catalog.get(&session)?.clone();
            if codex_history::is(&d) {
                // A compressed rollout is a finished thread: its questions
                // are not read (see `questions::PendingReaders::read`).
                d.path = codex_history::receipt_rollout(&d)
                    .filter(|path| !crate::transcript::compressed(path))?;
            }
            {
                let mut reader = tracked.lock().ok()?;
                if reader.is_none() {
                    *reader = d.provider.driver().question_reader(&d.path, &session);
                }
                if let Some(read) = reader.as_mut() {
                    return read(&d.path);
                }
            }
            let meta = std::fs::metadata(&d.path).ok()?;
            let key = (d.path.clone(), meta.modified().ok()?, meta.len());
            let mut cache = cache.lock().ok()?;
            if let Some((old_key, value)) = &*cache {
                if old_key == &key {
                    return value.clone();
                }
            }
            let value = questions::read_snapshot(&d.path, d.provider, &session);
            *cache = Some((key, value.clone()));
            value
        })
    }

    pub fn pending(&self, id: &str) -> Vec<PendingInteraction> {
        if Domain::of(id) == Domain::Cli {
            return self.cli.as_ref().map(|o| o.pending(id)).unwrap_or_default();
        }
        let (controller, discovered) = {
            let inner = self.inner.lock().unwrap();
            (
                inner.controllers.get(id).cloned(),
                inner.catalog.get(id).cloned(),
            )
        };
        let mut pending = controller.map(|c| c.pending()).unwrap_or_default();
        if let Some(d) = discovered {
            if let Some(snapshot) = self.pending_readers.read(&d, id) {
                pending.retain(|q| {
                    !snapshot.retired.contains(&q.id)
                        && !snapshot.resolved.contains(&q.id)
                        && (!snapshot.complete
                            || q.kind != "question"
                            || snapshot.find(&q.id).is_some())
                });
                for q in snapshot.iter().cloned() {
                    if !pending.iter().any(|i| i.id == q.id) {
                        pending.push(q);
                    }
                }
            }
        }
        // One card per approval: the IPC card replaces the window's (ADR 0005).
        #[cfg(target_os = "macos")]
        {
            let cards = self.desktop_approval_cards(id);
            if !cards.is_empty() {
                pending.retain(|i| i.kind != "approval");
                pending.extend(cards);
            }
        }
        if let Ok(messages) = self.queued_messages(id) {
            pending.extend(messages.iter().map(|m| m.interaction(id)));
        }
        pending
    }

    pub async fn refresh_interactions(&self, id: &str) -> Result<(), Error> {
        self.controller(id)?.refresh_interactions().await
    }

    pub fn question_diagnostic(&self, id: &str) -> Result<String, Error> {
        self.controller(id)?.question_diagnostic()
    }

    pub async fn respond(
        &self,
        interaction: &str,
        option: &str,
        answer: &str,
    ) -> Result<(), Error> {
        let session = self
            .inner
            .lock()
            .unwrap()
            .interactions
            .get(interaction)
            .cloned()
            .ok_or_else(|| {
                Error::NotFound(crate::display!(
                    agent_errors::INTERACTION_MISSING,
                    interaction = interaction
                ))
            })?;
        self.require_writable(&session)?;
        #[cfg(target_os = "macos")]
        if crate::codex_approvals::is_ipc(interaction) {
            return self
                .answer_desktop_approval(&session, interaction, option, answer)
                .await;
        }
        let controller = self
            .inner
            .lock()
            .unwrap()
            .controllers
            .get(&session)
            .cloned()
            .ok_or_else(|| {
                Error::NotFound(crate::display!(
                    agent_errors::INTERACTION_MISSING,
                    interaction = interaction
                ))
            })?;
        entered(controller)
            .respond(interaction, option, answer)
            .await
    }

    /// Resolve the interaction and controller under one lock, preserving the
    /// session that a signed remote operation named.
    pub async fn respond_in_session(
        &self,
        session: &str,
        interaction: &str,
        option: &str,
        answer: &str,
    ) -> Result<(), Error> {
        self.require_writable(session)?;
        if interaction.starts_with("queued:") {
            let action = queue::Action::parse(option)
                .filter(|_| answer.is_empty())
                .ok_or_else(|| {
                    Error::Invalid(crate::display!(agent_errors::INVALID_QUEUED_MESSAGE_ACTION))
                })?;
            queue::selected(&self.queued_messages(session)?, interaction, action)?;
            return entered(self.controller(session)?)
                .queued_action(interaction, action)
                .await;
        }
        #[cfg(target_os = "macos")]
        if crate::codex_approvals::is_ipc(interaction) {
            return self
                .answer_desktop_approval(session, interaction, option, answer)
                .await;
        }
        let controller = {
            let inner = self.inner.lock().unwrap();
            if inner.interactions.get(interaction).map(String::as_str) != Some(session) {
                return Err(Error::NotFound(crate::display!(
                    agent_errors::INTERACTION_NO_LONGER_AUTHORIZED_SESSION
                )));
            }
            inner
                .controllers
                .get(session)
                .cloned()
                .ok_or_else(|| Error::NotFound(session.into()))?
        };
        entered(controller)
            .respond(interaction, option, answer)
            .await
    }

    pub async fn answer_questions(
        &self,
        session: &str,
        interaction: &str,
        answers: &[muster_proto::v1::QuestionAnswer],
    ) -> Result<(), Error> {
        let controller = self.controller(session)?;
        entered(controller)
            .answer_questions(interaction, answers)
            .await
    }
}
