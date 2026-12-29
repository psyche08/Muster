//! Owned CLI sessions driven through the native provider protocols.
mod diagnostic;
mod render;
pub mod runtime;
use crate::{Error, Event};
use muster_proto::v1::{AgentMessage, AgentSession, PendingInteraction};
use runtime::NativeRuntime;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

/// The deployed session namespace is also used by saved bindings and older peers.
pub fn is_cli(id: &str) -> bool {
    crate::session_ref::Domain::of(id) == crate::session_ref::Domain::Cli
}
fn invalid() -> Error {
    Error::Unavailable(crate::display!(
        agent_errors::INVALID_NATIVE_CLI_SESSION_RECORD
    ))
}
fn string(v: &Value, key: &str) -> Result<String, Error> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 8192)
        .map(str::to_owned)
        .ok_or_else(invalid)
}

#[derive(Clone)]
struct Entry {
    remote: String,
    info: AgentSession,
    messages: Vec<AgentMessage>,
    pending: Vec<PendingInteraction>,
}

pub struct Source {
    runtime: Arc<NativeRuntime>,
    entries: Mutex<HashMap<String, Entry>>,
    // A changed transcript binding affects the grouped list even if
    // neither row's display fields changed.
    serial: tokio::sync::Mutex<HashMap<String, String>>,
    events: broadcast::Sender<Event>,
}
impl Source {
    pub fn runtime(&self) -> &NativeRuntime {
        &self.runtime
    }
    pub fn running_turns(&self) -> usize {
        self.runtime.running_turns()
    }
    pub fn shutdown(&self) {
        self.runtime.shutdown();
    }
    pub fn new(runtime: Arc<NativeRuntime>, events: broadcast::Sender<Event>) -> Arc<Self> {
        Arc::new(Self {
            runtime,
            entries: Mutex::new(HashMap::new()),
            serial: Default::default(),
            events,
        })
    }
    /// Open a session. `env` is this session's provider-child environment,
    /// held in memory by the runtime and never journaled; see
    /// `OrcaCreateRequest.env`.
    pub async fn create(
        &self,
        directory: &str,
        agent: &str,
        op: &str,
        env: &std::collections::HashMap<String, String>,
    ) -> Result<String, Error> {
        self.create_with(directory, agent, op, env, &Default::default())
            .await
    }
    /// [`Self::create`] with the request's worktree, trust and permission
    /// mode; see [`runtime::CreateOptions`].
    pub async fn create_with(
        &self,
        directory: &str,
        agent: &str,
        op: &str,
        env: &std::collections::HashMap<String, String>,
        options: &runtime::CreateOptions,
    ) -> Result<String, Error> {
        // Git and Claude's config lock may block for a moment; keep that off
        // the async workers.
        let runtime = self.runtime.clone();
        let (directory, agent, op) = (directory.to_owned(), agent.to_owned(), op.to_owned());
        let (env, options) = (env.clone(), options.clone());
        let remote = tokio::task::spawn_blocking(move || {
            runtime.create(&directory, &agent, &op, &env, &options)
        })
        .await
        .map_err(|_| {
            Error::UnknownOutcome(crate::display!(
                agent_errors::CLI_CREATION_STOPPED_BEFORE_ANSWERED
            ))
        })??;
        let key = self.runtime.session_key(&remote)?;
        // Creation is already durable even if a later catalog refresh fails.
        let _ = self.discover().await;
        Ok(key)
    }
    pub(crate) fn claude_bindings(&self) -> HashMap<String, String> {
        self.runtime.claude_bindings()
    }
    pub fn list(&self) -> Vec<AgentSession> {
        self.entries
            .lock()
            .unwrap()
            .values()
            .map(|e| e.info.clone())
            .collect()
    }
    pub fn session(&self, id: &str) -> Option<AgentSession> {
        self.entries.lock().unwrap().get(id).map(|e| e.info.clone())
    }
    pub fn managed_binding(&self, key: &str) -> Option<(String, runtime::gateway::Binding)> {
        let id = self.entries.lock().unwrap().get(key)?.remote.clone();
        self.runtime.managed_binding(&id)
    }
    pub fn session_provider(&self, id: &str) -> Option<String> {
        self.entries
            .lock()
            .unwrap()
            .get(id)
            .map(|e| e.info.provider.clone())
    }
    pub fn pending(&self, id: &str) -> Vec<PendingInteraction> {
        self.entries
            .lock()
            .unwrap()
            .get(id)
            .map(|e| e.pending.clone())
            .unwrap_or_default()
    }
    /// The sessions clients watch, by key: only these get the CLI's
    /// suggestions (ADR 0010).
    pub fn watch(&self, keys: &[String]) {
        let remotes = {
            let entries = self.entries.lock().unwrap();
            keys.iter()
                .filter_map(|key| entries.get(key).map(|e| e.remote.clone()))
                .collect()
        };
        self.runtime.watch(remotes);
    }
    fn entry(&self, id: &str) -> Result<Entry, Error> {
        self.entries
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| {
                Error::NotFound(crate::display!(
                    daemon_errors::CLI_SESSION_REFRESH_SESSION_LIST
                ))
            })
    }

    pub async fn discover(&self) -> Result<(), Error> {
        self.discover_with_titles(None).await
    }

    pub(crate) async fn discover_with_titles(
        &self,
        claude_titles: Option<&HashMap<String, String>>,
    ) -> Result<(), Error> {
        let mut bindings = self.serial.lock().await;
        let found = self
            .runtime
            .catalog(claude_titles)
            .inspect_err(|_| self.offline())?;
        let current = self.runtime.claude_bindings();
        let mut changed = *bindings != current;
        *bindings = current;
        let mut entries = self.entries.lock().unwrap();
        for (remote, info) in found {
            let entry = entries.entry(info.id.clone()).or_insert_with(|| {
                changed = true;
                Entry {
                    remote,
                    info: info.clone(),
                    messages: Vec::new(),
                    pending: Vec::new(),
                }
            });
            let before = (!changed).then(|| entry.info.clone());
            // A create also discovers rows before it has a provider catalog.
            if claude_titles.is_some() {
                entry.info.title = info.title;
            }
            entry.info.updated_unix = entry.info.updated_unix.max(info.updated_unix);
            entry.info.state = info.state;
            entry.info.process_state = info.process_state;
            entry.info.last_turn_outcome = info.last_turn_outcome;
            entry.info.last_turn_unix = info.last_turn_unix;
            if !matches!(entry.info.state.as_str(), "running" | "waiting_approval") {
                entry.info.turn_progress = None;
            }
            entry.info.composer_suggestion = info.composer_suggestion;
            entry.info.composer_suggestion_state = info.composer_suggestion_state;
            entry.info.process_endable = info.process_endable;
            entry.info.read_only = false;
            entry.info.transcript_notice.clear();
            changed |= before.is_some_and(|old| old != entry.info);
        }
        drop(entries);
        if changed {
            let _ = self.events.send(Event::ListChanged);
        }
        Ok(())
    }
    fn offline(&self) {
        for entry in self.entries.lock().unwrap().values_mut() {
            entry.info.read_only = true;
            entry.info.state = "unknown".into();
            entry.info.process_state = "unknown".into();
            entry.info.process_endable = false;
            entry.info.turn_progress = None;
            entry.info.transcript_notice =
                "The CLI runtime is unavailable. Cached history is read-only.".into();
            let _ = self.events.send(Event::State(Box::new(entry.info.clone())));
        }
    }
    pub async fn refresh(&self, id: &str) -> Result<(), Error> {
        let _guard = self.serial.lock().await;
        self.read(id)
    }
    fn read(&self, id: &str) -> Result<(), Error> {
        let entry = self.entry(id)?;
        if entry.info.read_only {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::CLI_SESSION_UNAVAILABLE
            )));
        }
        let (state, items) = self.runtime.snapshot(&entry.remote)?;
        let (messages, pending) = render::project(id, &items)?;
        let mut next = Entry {
            remote: entry.remote,
            info: entry.info.clone(),
            messages,
            pending,
        };
        let boundary = items.iter().rev().find(|i| {
            i["itemId"]
                .as_str()
                .is_some_and(|id| id.starts_with("turn:") || id.starts_with("user:"))
        });
        let settled = boundary.filter(|i| i["body"]["kind"] == "turn");
        next.info.last_turn_outcome = settled
            .and_then(|i| i["body"]["state"].as_str())
            .unwrap_or_default()
            .into();
        next.info.last_turn_unix =
            settled.and_then(|i| i["observedAt"].as_u64()).unwrap_or(0) / 1000;
        next.info.message_count = next.messages.len() as u32;
        if let Some(updated) = items.iter().filter_map(|i| i["observedAt"].as_u64()).max() {
            next.info.updated_unix = next.info.updated_unix.max(updated / 1000);
        }
        next.info.state = if !next.pending.is_empty() {
            "waiting_approval"
        } else {
            match state.as_str() {
                "running" => "running",
                "completed" | "interrupted" => "idle",
                _ => "unknown",
            }
        }
        .into();
        next.info.turn_progress = render::progress(&items)
            .filter(|_| matches!(next.info.state.as_str(), "running" | "waiting_approval"));
        // Only discovery sees whether a child is live; a turn or a prompt
        // seen here withdraws End process until it next looks (ADR 0008).
        if matches!(next.info.state.as_str(), "running" | "waiting_approval") {
            next.info.process_endable = false;
        }
        // The CLI's suggestion follows a finished turn (ADR 0010).
        (
            next.info.composer_suggestion,
            next.info.composer_suggestion_state,
        ) = if next.info.state == "idle" {
            self.runtime.suggestion(&next.remote)
        } else {
            Default::default()
        };
        if entry.info == next.info
            && entry.messages == next.messages
            && entry.pending == next.pending
        {
            return Ok(());
        }
        let old_messages = entry.messages;
        let old_pending = entry.pending;
        self.entries.lock().unwrap().insert(id.into(), next.clone());
        if old_messages
            .iter()
            .any(|old| !next.messages.iter().any(|new| new.id == old.id))
        {
            let _ = self.events.send(Event::Reset { session: id.into() });
        } else {
            for message in &next.messages {
                if !old_messages.contains(message) {
                    let _ = self.events.send(Event::Message {
                        session: id.into(),
                        message: Box::new(message.clone()),
                    });
                }
            }
        }
        for interaction in &old_pending {
            if !next.pending.iter().any(|p| p.id == interaction.id) {
                let _ = self.events.send(Event::InteractionResolved {
                    session: id.into(),
                    interaction: interaction.id.clone(),
                });
            }
        }
        for interaction in &next.pending {
            if !old_pending.contains(interaction) {
                let _ = self.events.send(Event::Interaction(interaction.clone()));
            }
        }
        let _ = self.events.send(Event::State(Box::new(next.info)));
        Ok(())
    }
    pub(crate) async fn image_preview(
        &self,
        id: &str,
        image: &muster_proto::v1::TranscriptImage,
    ) -> Result<Option<crate::model::Preview>, Error> {
        let _guard = self.serial.lock().await;
        self.read(id)?;
        let entry = self.entry(id)?;
        Ok(entry
            .messages
            .iter()
            .find(|m| m.id == image.message_id)
            .and_then(|m| {
                let i = image.index as usize;
                Some(crate::model::Preview {
                    jpeg: m.preview_jpegs.get(i)?.clone(),
                    sha256: m.image_sha256.get(i)?.as_slice().try_into().ok()?,
                })
            }))
    }

    pub async fn history(
        &self,
        request: &muster_proto::v1::AgentMessagesRequest,
    ) -> Result<muster_proto::v1::AgentMessagePage, Error> {
        let _guard = self.serial.lock().await;
        self.read(&request.session)?;
        let entry = self.entry(&request.session)?;
        Ok(muster_proto::history::page(&entry.messages, request))
    }

    pub async fn operation(&self, id: &str, op: &str, action: Action) -> Result<String, Error> {
        let remote = {
            let entries = self.entries.lock().unwrap();
            let entry = entries
                .get(id)
                .ok_or_else(|| Error::NotFound(crate::display!(agent_errors::CLI_SESSION)))?;
            if entry.info.read_only {
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::CLI_SESSION_UNAVAILABLE
                )));
            }
            entry.remote.clone()
        };
        let ending = matches!(action, Action::EndProcess);
        let ended = self.runtime.apply(&remote, op, action).await;
        if ending {
            // Whatever End answered, the catalog is read again, so the row
            // shows what End left: after a stop, after it cleared a gone
            // child's generation, and after an unknown outcome.
            let _ = self.discover().await;
        }
        Ok(ended?.map_or(id, |e| e.result_id()).into())
    }

    /// Ends session `id`'s idle child before Muster archives it (ADR 0008,
    /// amending archived ADR 0212). A busy session keeps its child: Conflict.
    pub async fn release(&self, id: &str) -> Result<Ended, Error> {
        let remote = self.entry(id)?.remote;
        let ended = self.runtime.release(&remote).await;
        if !matches!(ended, Ok(Ended::NotRunning) | Err(Error::Conflict(_))) {
            let _ = self.discover().await;
        }
        ended
    }

    /// The session's model and effort choices, after choosing `set` by name
    /// (ADR 0010). Reading starts the CLI child if it is not running.
    pub async fn model_options(
        &self,
        id: &str,
        set: Option<(&str, &str)>,
    ) -> Result<muster_proto::v1::AgentChatOptions, Error> {
        let remote = {
            let entries = self.entries.lock().unwrap();
            let entry = entries
                .get(id)
                .ok_or_else(|| Error::NotFound(crate::display!(agent_errors::CLI_SESSION)))?;
            if entry.info.read_only {
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::CLI_SESSION_UNAVAILABLE
                )));
            }
            entry.remote.clone()
        };
        self.runtime.options(&remote, id, set).await
    }
}

pub enum Action {
    Send(String),
    Answers {
        interaction: String,
        answers: Vec<muster_proto::v1::QuestionAnswer>,
    },
    Interrupt,
    Respond {
        interaction: String,
        option: String,
    },
    /// End the idle process serving the session (ADR 0008).
    EndProcess,
}

/// What End process did (ADR 0008), as `OpResult.result_id` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// A live process was stopped and has exited.
    Stopped,
    /// No process served the session; nothing was signalled or started.
    NotRunning,
}
impl Ended {
    pub fn result_id(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::NotRunning => "not_running",
        }
    }
}
