//! Desktop Chat-mode conversations.

use crate::*;

impl AgentService {
    /// Any well-formed chat session id projects, known or not: a watcher that
    /// reconnects after a daemon restart sees it as unknown until the desktop
    /// shows it again.
    pub(crate) fn project_chat(inner: &Inner, id: &str) -> Option<AgentSession> {
        let app = desktop_chat::app_of(id)?;
        let entry = inner.chats.get(id);
        let controller = inner.controllers.get(id);
        let process_state = controller.map(|c| c.process_state()).unwrap_or_else(|| {
            if inner.exited.contains(id) {
                ProcessState::Ended
            } else {
                ProcessState::Unknown
            }
        });
        let state = match process_state {
            ProcessState::Running => controller
                .map(|c| c.state())
                .unwrap_or(SessionState::Unknown),
            ProcessState::Ended => SessionState::Ended,
            ProcessState::Unknown => SessionState::Unknown,
        };
        let title = match entry {
            Some(e) if !e.title.is_empty() => e.title.clone(),
            _ if desktop_chat::is_new_session(id) => format!("New {} chat", app.name()),
            _ => format!("{} chat", app.name()),
        };
        Some(AgentSession {
            id: id.to_string(),
            provider: app.provider().as_str().into(),
            title,
            cwd: String::new(),
            state: state.as_str().into(),
            process_state: process_state.as_str().into(),
            updated_unix: entry.map(|e| e.updated_unix).unwrap_or(0),
            message_count: entry.map(|e| e.transcript.lines.len() as u32).unwrap_or(0),
            controller: controller
                .map(|c| c.kind())
                .unwrap_or(ControllerKind::None)
                .as_str()
                .into(),
            archived: false,
            device_id: String::new(),
            device_name: String::new(),
            mode: "chat".into(),
            ..Default::default()
        })
    }

    /// Reads only the desktop app's catalog database, never credentials or transcripts.
    pub fn local_dots(&self) -> Result<Vec<muster_proto::v1::AgentSession>, Error> {
        let home = self.config.codex_home.as_ref().ok_or_else(|| {
            Error::Unavailable(crate::display!(
                agent_errors::CHATGPT_CATALOG_HOME_UNAVAILABLE
            ))
        })?;
        let mut source = self.chatgpt_catalog.lock().unwrap();
        source.read_home(home)?;
        Ok(source.dots.clone())
    }

    pub fn local_chatgpt_catalog(&self) -> Result<muster_proto::v1::AgentChatCatalog, Error> {
        let home = self.config.codex_home.as_ref().ok_or_else(|| {
            Error::Unavailable(crate::display!(
                agent_errors::CHATGPT_CATALOG_HOME_UNAVAILABLE
            ))
        })?;
        self.chatgpt_catalog.lock().unwrap().read_home(home)
    }

    /// The session id of a conversation a desktop app lists or shows. A
    /// title-only conversation keeps the id it was first recorded under
    /// while its renames are followed.
    ///
    /// A sidebar row known only by its title resolves to the conversation
    /// already seen on screen under that title (the Claude app lists titles
    /// while its pages carry ids), when exactly one has it.
    pub fn chat_session_for(&self, app: ChatApp, key: &ChatKey) -> String {
        if app == ChatApp::ChatGpt
            && matches!(key, ChatKey::Dot(id) if id == desktop_chat::DOT_HOME)
        {
            return self
                .local_dots()
                .ok()
                .and_then(|rows| match rows.as_slice() {
                    [row] => Some(row.id.clone()),
                    _ => None,
                })
                .unwrap_or_default();
        }
        if let ChatKey::Title(title) = key {
            let inner = self.inner.lock().unwrap();
            let mut known: Vec<&String> = inner
                .chats
                .iter()
                .filter(|(_, e)| e.app == app && &e.key == key)
                .map(|(id, _)| id)
                .collect();
            known.sort();
            if let Some(id) = known.first() {
                return (*id).clone();
            }
            let titled: Vec<&String> = inner
                .chats
                .iter()
                .filter(|(_, e)| {
                    e.app == app && !matches!(e.key, ChatKey::Dot(_)) && &e.title == title
                })
                .map(|(id, _)| id)
                .collect();
            if let [only] = titled.as_slice() {
                return (*only).clone();
            }
        }
        if app == ChatApp::ChatGpt {
            if let ChatKey::Title(title) = key {
                if let Some(id) = self.chatgpt_catalog.lock().unwrap().unique_title(title) {
                    return desktop_chat::session_id(app, &ChatKey::Id(id));
                }
            }
        }
        desktop_chat::session_id(app, key)
    }

    /// AX row matching accepts the source ID even when a newly created chat
    /// already has a temporary runtime identity. Never changes that identity
    /// during an active conversation.
    pub fn chat_row_matches(&self, app: ChatApp, key: &ChatKey, session: &str) -> bool {
        if app == ChatApp::ChatGpt
            && let ChatKey::Title(title) = key
        {
            let unique = self.chatgpt_catalog.lock().unwrap().unique_title(title);
            return unique.is_some_and(|id| {
                desktop_chat::session_id(app, &ChatKey::Id(id)) == session
                    || self.chat_session_for(app, key) == session
            });
        }
        self.chat_session_for(app, key) == session
    }

    /// Already observed conversations cannot be receipts for a new chat.
    pub fn known_chat_keys(&self, app: ChatApp) -> Vec<ChatKey> {
        self.inner
            .lock()
            .unwrap()
            .chats
            .values()
            .filter(|row| row.app == app)
            .map(|row| row.key.clone())
            .collect()
    }

    /// How a known chat session is found again in its app: its key and title.
    pub fn chat_entry(&self, id: &str) -> Option<(ChatApp, ChatKey, String)> {
        let inner = self.inner.lock().unwrap();
        let e = inner.chats.get(id)?;
        Some((e.app, e.key.clone(), e.title.clone()))
    }

    /// Records what a desktop app shows now and pushes what changed.
    /// `bound` is the session this page resolved to last time: a title-only
    /// conversation renamed on screen (same opening message) keeps it.
    /// Returns the session the page resolved to; the empty new-chat page
    /// resolves to none.
    pub fn chat_observed(
        &self,
        app: ChatApp,
        bound: Option<&str>,
        key: ChatKey,
        title: &str,
        lines: Vec<ChatLine>,
    ) -> Option<String> {
        if key == ChatKey::New {
            return None;
        }
        let resolved = self.chat_session_for(app, &key);
        // Never cache a bare page key or associate it with a previous account.
        let key = if let ChatKey::Dot(id) = &key {
            if id != desktop_chat::DOT_HOME || !desktop_chat::is_dot_home(&resolved) {
                return None;
            }
            ChatKey::Dot(desktop_chat::dot_id(&resolved)?.to_owned())
        } else {
            key
        };
        let now = model::now_unix();
        let mut events = Vec::new();
        let id = {
            let mut inner = self.inner.lock().unwrap();
            let mut id = inner
                .chats
                .iter()
                .filter(|(_, e)| e.app == app && e.key == key)
                .map(|(id, _)| id.clone())
                .min()
                .unwrap_or(resolved);
            if let (ChatKey::Title(_), Some(previous)) = (&key, bound)
                && previous != id
                && !inner.chats.contains_key(&id)
                && let Some(entry) = inner.chats.get_mut(previous)
                && entry.app == app
                && matches!(entry.key, ChatKey::Title(_))
                && !lines.is_empty()
                && entry.transcript.lines.first().map(|(l, _)| l) == lines.first()
            {
                entry.key = key.clone();
                id = previous.to_string();
            }
            let entry = inner.chats.entry(id.clone()).or_insert_with(|| ChatEntry {
                app,
                key: key.clone(),
                title: String::new(),
                transcript: ChatTranscript::default(),
                updated_unix: now,
            });
            let mut touched = false;
            if !title.is_empty() && entry.title != title {
                entry.title = title.to_string();
                touched = true;
            }
            let delta = entry.transcript.apply(lines, now);
            if delta.reset {
                events.push(Event::Reset {
                    session: id.clone(),
                });
            }
            for index in &delta.changed {
                let (line, seen) = &entry.transcript.lines[*index];
                events.push(Event::Message {
                    session: id.clone(),
                    message: Box::new(AgentMessage {
                        id: entry.transcript.message_id(*index),
                        role: line.role.as_str().into(),
                        text: line.text.clone(),
                        ts_unix: *seen,
                        kind: model::MessageKind::Text.as_str().into(),
                        ..Default::default()
                    }),
                });
            }
            if !delta.changed.is_empty() {
                entry.updated_unix = now;
                touched = true;
            }
            if touched && let Some(session) = Self::project_chat(&inner, &id) {
                events.push(Event::State(Box::new(session)));
            }
            id
        };
        for event in events {
            let _ = self.events.send(event);
        }
        Some(id)
    }

    // A new-chat placeholder has no transcript until its first send resolves
    // to a conversation. Every other ID needs an actual window observation.
    pub(crate) fn observed_chat<'a>(
        inner: &'a Inner,
        id: &str,
    ) -> Result<Option<&'a ChatEntry>, Error> {
        match inner.chats.get(id) {
            Some(entry) => Ok(Some(entry)),
            None if desktop_chat::is_new_session(id) => Ok(None),
            None => Err(Error::Unavailable(crate::display!(
                agent_errors::CONVERSATION_HAS_NOT_BEEN_OBSERVED_REOPEN
            ))),
        }
    }

    pub(crate) fn chat_messages(
        &self,
        id: &str,
        tail: usize,
        before: Option<&str>,
    ) -> Result<(Vec<AgentMessage>, bool), Error> {
        let inner = self.inner.lock().unwrap();
        let Some(entry) = Self::observed_chat(&inner, id)? else {
            return Ok((Vec::new(), false));
        };
        let t = &entry.transcript;
        let tail = if tail == 0 { 50 } else { tail.min(2000) };
        let end = before
            .and_then(|b| (0..t.lines.len()).find(|&i| t.message_id(i) == b))
            .unwrap_or(t.lines.len());
        let start = end.saturating_sub(tail);
        let messages = (start..end)
            .map(|i| {
                let (line, seen) = &t.lines[i];
                AgentMessage {
                    id: t.message_id(i),
                    role: line.role.as_str().into(),
                    text: line.text.clone(),
                    ts_unix: *seen,
                    kind: model::MessageKind::Text.as_str().into(),
                    ..Default::default()
                }
            })
            .collect();
        Ok((messages, start > 0))
    }
}
