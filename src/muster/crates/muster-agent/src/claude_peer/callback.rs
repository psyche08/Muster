//! A live, single-use Claude Desktop permission callback (ADR 0478).
//! A pending card is only a projection. The waiting hook owns the channel.
use crate::{AgentService, Error, Event, control_guard, controller::ProcessIdentity, questions};
use muster_proto::v1::{AgentRespondRequest, PendingInteraction, interaction_action::Role};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixStream, unix::OwnedWriteHalf},
    sync::oneshot,
    time::{Instant, timeout},
};

const PREFIX: &str = "claude-callback:";
const ALLOW: &str = "Allow once";
const DENY: &str = "Reject";
pub const LIMIT: usize = 64 * 1024;
pub const WAIT: Duration = Duration::from_secs(240);
type Verify = fn(u32) -> Option<ProcessIdentity>;

pub fn named(id: &str) -> bool {
    id.starts_with(PREFIX)
}

fn stale() -> Error {
    Error::Conflict(crate::display!(
        daemon_errors::INTERACTION_NO_LONGER_PENDING_SESSION
    ))
}

fn uncertain() -> Error {
    Error::UnknownOutcome(crate::display!(agent_errors::CLAUDE_CALLBACK_UNCONFIRMED))
}

struct Request {
    card: PendingInteraction,
    input: Value,
}

impl Request {
    fn parse(raw: &Value) -> Option<Self> {
        let session = raw["session_id"].as_str()?;
        if !crate::viewer::is_uuid(session)
            || raw["hook_event_name"] != "PermissionRequest"
            || raw["agent_id"].is_string()
            || raw["parent_tool_use_id"].is_string()
        {
            return None;
        }
        let name = raw["tool_name"].as_str()?;
        let input = &raw["tool_input"];
        if !input.is_object()
            || name.is_empty()
            || name.len() > 256
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
            || matches!(name, "ExitPlanMode" | "EnterPlanMode" | "EndConversation")
        {
            return None;
        }
        let id = format!("{PREFIX}{}", crate::cli::runtime::uuid_v4());
        let card = if name == "AskUserQuestion" {
            if input.get("answers").is_some() || input["questions"].as_array()?.len() > 4 {
                return None;
            }
            let mut q = questions::parse(input, &id, session)?;
            let mut prompts = HashSet::new();
            for item in &q.questions {
                let mut labels = HashSet::new();
                if !prompts.insert(&item.prompt)
                    || item.options.is_empty()
                    || item.options.iter().any(|o| {
                        !labels.insert(&o.label) || (item.multi_select && o.label.contains(','))
                    })
                {
                    return None;
                }
            }
            q.id = id;
            q
        } else {
            use crate::display_text::k::interactions;
            // Show the entire argument object. Never approve a truncated preview.
            let prompt = format!("{name}\n{}", serde_json::to_string_pretty(input).ok()?);
            if prompt.len() > 32768 {
                return None;
            }
            PendingInteraction {
                id,
                session: session.into(),
                kind: "approval".into(),
                prompt,
                options: vec![ALLOW.into(), DENY.into()],
                actions: vec![
                    crate::queue::action(ALLOW, interactions::APPROVAL_ALLOW_ONCE, Role::Normal),
                    crate::queue::action(DENY, interactions::APPROVAL_REJECT, Role::Normal),
                ],
                ..Default::default()
            }
        };
        Some(Self {
            card,
            input: input.clone(),
        })
    }

    fn decision(&self, r: &AgentRespondRequest) -> Result<Vec<u8>, Error> {
        if r.session != self.card.session || r.interaction != self.card.id || !r.answer.is_empty() {
            return Err(stale());
        }
        let decision = if self.card.kind == "question" {
            if !r.option.is_empty() {
                return Err(stale());
            }
            let mut answers = serde_json::Map::new();
            for plan in questions::validate(&self.card, &r.answers)? {
                let mut values = plan.labels;
                if !plan.text.is_empty() {
                    values.push(plan.text);
                }
                answers.insert(plan.question.prompt, Value::String(values.join(", ")));
            }
            let mut updated = self.input.clone();
            updated["answers"] = Value::Object(answers);
            json!({"behavior":"allow","updatedInput":updated})
        } else {
            if !r.answers.is_empty() {
                return Err(stale());
            }
            match r.option.as_str() {
                ALLOW => json!({"behavior":"allow"}),
                DENY => json!({"behavior":"deny"}),
                _ => return Err(stale()),
            }
        };
        let mut body =
            json!({"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":decision}})
                .to_string()
                .into_bytes();
        body.push(b'\n');
        if body.len() > LIMIT {
            return Err(stale());
        }
        Ok(body)
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Binding {
    helper: u32,
    worker: ProcessIdentity,
    desktop: String,
    transcript: std::path::PathBuf,
}

pub(crate) struct Pending {
    request: Request,
    binding: Binding,
    expires: Instant,
    write: OwnedWriteHalf,
    ack: oneshot::Receiver<()>,
}

impl AgentService {
    fn bind_callback(&self, session: &str, helper: u32, verify: Verify) -> Option<Binding> {
        let worker = verify(helper)?;
        let dir = self.config.claude_home.as_ref()?.join("sessions");
        if !super::writer::private_dir(&dir) {
            return None;
        }
        let bytes = super::writer::read_owned(&dir.join(format!("{}.json", worker.pid)), false)?;
        let registration = crate::claude_runtime::parse(&bytes, worker.pid)?;
        if registration.session != session
            || registration.process.start / 1_000_000 != worker.start / 1_000_000
            || serde_json::from_slice::<Value>(&bytes).ok()?["kind"] != "interactive"
        {
            return None;
        }
        let d = self.inner.lock().ok()?.catalog.get(session)?.clone();
        if super::local_id(&d)? != session
            || d.archived
            || self.config.in_orca_claude_home(&d.path)
            || !self
                .session(session)
                .is_some_and(|s| s.mode == "code" && !s.read_only)
            || self.driven_by_plugin(session)
        {
            return None;
        }
        let desktop =
            crate::claude::desktop_navigation_id(self.config.claude_desktop.as_ref()?, session)?;
        Some(Binding {
            helper,
            worker,
            desktop,
            transcript: d.path,
        })
    }

    pub fn has_claude_callback(&self, session: &str) -> bool {
        self.claude_callbacks
            .lock()
            .unwrap()
            .values()
            .any(|p| p.request.card.session == session)
    }

    pub(crate) fn callback_cards(&self, session: &str) -> Vec<PendingInteraction> {
        self.claude_callbacks
            .lock()
            .unwrap()
            .values()
            .filter(|p| p.request.card.session == session)
            .map(|p| p.request.card.clone())
            .collect()
    }

    pub async fn claude_callback(
        self: &Arc<Self>,
        helper: u32,
        stream: UnixStream,
        raw: Value,
        verify: Verify,
    ) {
        let Some(request) = Request::parse(&raw) else {
            return;
        };
        let Some(path) = raw["transcript_path"].as_str() else {
            return;
        };
        let agent = self.clone();
        let card = request.card.clone();
        let session = card.session.clone();
        let Ok(Some((binding, previous))) = tokio::task::spawn_blocking(move || {
            let binding = agent.bind_callback(&session, helper, verify)?;
            Some((binding, agent.pending(&session)))
        })
        .await
        else {
            return;
        };
        if Path::new(path) != binding.transcript
            || !matches!(stream.try_read(&mut [0;1]), Err(e) if e.kind()==std::io::ErrorKind::WouldBlock)
        {
            return;
        }
        let (mut read, write) = stream.into_split();
        let (notify, ack) = oneshot::channel();
        let expires = Instant::now() + WAIT;
        let entry = Pending {
            request,
            binding,
            expires,
            write,
            ack,
        };
        let (session, interaction) = (card.session.clone(), card.id.clone());
        // Clear a projected transcript/AX copy before publishing its live replacement.
        self.claude_callbacks
            .lock()
            .unwrap()
            .insert(interaction.clone(), entry);
        for old in previous.into_iter().filter(|old| replaces(&card, old)) {
            let _ = self.events.send(Event::InteractionResolved {
                session: session.clone(),
                interaction: old.id,
            });
        }
        log::info!("Claude Desktop callback opened ({})", card.kind);
        let _ = self.events.send(Event::Interaction(card));
        // The helper acknowledges only after writing the decision to Claude.
        // EOF also covers a locally dismissed prompt or a terminated worker.
        if matches!(
            tokio::time::timeout_at(expires, read.read_u8()).await,
            Ok(Ok(1))
        ) {
            let _ = notify.send(());
        }
        self.claude_callbacks.lock().unwrap().remove(&interaction);
        let _ = self.events.send(Event::InteractionResolved {
            session,
            interaction,
        });
    }

    pub async fn respond_claude_callback(
        self: &Arc<Self>,
        r: &AgentRespondRequest,
        verify: Verify,
    ) -> Result<(), Error> {
        if r.session.is_empty() || r.op_id.is_empty() {
            return Err(stale());
        }
        self.require_desktop_input(&r.session)?;
        let (expected, body) = {
            let pending = self.claude_callbacks.lock().unwrap();
            let entry = pending.get(&r.interaction).ok_or_else(stale)?;
            (entry.binding.clone(), entry.request.decision(r)?)
        };
        let agent = self.clone();
        let session = r.session.clone();
        let current = control_guard::spawn_blocking(move || {
            agent.bind_callback(&session, expected.helper, verify)
        })
        .await
        .map_err(|_| stale())?
        .ok_or_else(stale)?;
        control_guard::delivery_enter(true);
        control_guard::check()?;
        let mut entry = {
            let mut pending = self.claude_callbacks.lock().unwrap();
            let found = pending.get(&r.interaction).ok_or_else(stale)?;
            if found.binding != current
                || Instant::now() >= found.expires
                || found.request.card.session != r.session
            {
                return Err(stale());
            }
            pending.remove(&r.interaction).ok_or_else(stale)?
        };
        control_guard::check()?;
        control_guard::delivery_attempt();
        timeout(Duration::from_secs(3), async {
            entry
                .write
                .write_all(&body)
                .await
                .map_err(|_| uncertain())?;
            entry.ack.await.map_err(|_| uncertain())
        })
        .await
        .map_err(|_| uncertain())??;
        log::info!(
            "Claude Desktop callback returned ({})",
            entry.request.card.kind
        );
        Ok(())
    }
}

pub(crate) fn replaces(card: &PendingInteraction, old: &PendingInteraction) -> bool {
    !named(&old.id)
        && card.session == old.session
        && card.kind == old.kind
        && (card.kind == "approval" || card.questions == old.questions)
}

#[cfg(test)]
mod tests;
