//! Answer Codex desktop approvals through the desktop's own app-server on
//! macOS (ADR 0005). One connection watches thread status and subscribes to
//! a thread only while it waits for an approval. A Windows host answers no
//! approvals (it takes prompts and question-card answers only), so it has no
//! such watcher.
use crate::{
    AgentService, Error, Event, PendingInteraction,
    codex_writer::{self, Socket},
    control_guard,
};
use futures_util::{SinkExt, StreamExt};
use muster_proto::v1::interaction_action::Role;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::{Instant, timeout, timeout_at},
};
use tokio_tungstenite::tungstenite::Message;

/// The options Muster offers, as the CLI runtime offers them.
pub const ALLOW: &str = "Allow once";
pub const DENY: &str = "Deny";
pub const CANCEL: &str = "Cancel turn";

const PREFIX: &str = "codex-approval:";
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(8);
const TICK: Duration = Duration::from_secs(2);
/// A thread whose resume failed is not tried again sooner.
const RETRY: Duration = Duration::from_secs(10);
const MAX_LOADED: usize = 200;

/// Deltas of every turn: never needed to see an approval.
const QUIET: &[&str] = &[
    "thread/sample/textDelta",
    "thread/tokenUsage/updated",
    "turn/diff/updated",
    "turn/plan/updated",
    "item/agentMessage/delta",
    "item/plan/delta",
    "item/reasoning/summaryTextDelta",
    "item/reasoning/summaryPartAdded",
    "item/reasoning/textDelta",
    "item/commandExecution/outputDelta",
    "item/commandExecution/terminalInteraction",
    "item/fileChange/outputDelta",
    "item/fileChange/patchUpdated",
    "item/mcpToolCall/progress",
    "command/exec/outputDelta",
    "process/outputDelta",
    "thread/search/partial",
    "fuzzyFileSearch/sessionUpdated",
    "fs/changed",
    "thread/realtime/item/transcript/delta",
    "thread/realtime/transcript/delta",
    "thread/realtime/outputAudio/delta",
];

/// Requests Muster neither answers nor counts against a thread: questions
/// have their own cards, and a tool call is the desktop's to run.
const IGNORED: &[&str] = &["item/tool/requestUserInput", "item/tool/call"];

#[derive(Default)]
pub(crate) struct DesktopApprovals {
    state: Mutex<State>,
    answers: Mutex<Option<mpsc::UnboundedSender<Answer>>>,
}

#[derive(Default)]
struct State {
    /// Requests Muster can answer, by JSON-RPC id as JSON text.
    requests: HashMap<String, Request>,
    /// Requests Muster never answers, by thread. Their thread's approvals
    /// stay with the Accessibility card.
    blocked: HashMap<String, HashSet<String>>,
    /// What watchers were last told.
    published: Vec<PendingInteraction>,
    next: u64,
}

struct Request {
    rpc: Value,
    thread: String,
    order: u64,
    interaction: PendingInteraction,
    answered: Option<oneshot::Sender<Result<(), Error>>>,
}

struct Answer {
    interaction: String,
    decision: &'static str,
    done: oneshot::Sender<Result<(), Error>>,
}

/// The connection is gone, or the service is.
struct Lost;

fn unconfirmed() -> Error {
    Error::UnknownOutcome(crate::display!(agent_errors::CODEX_APPROVAL_UNCONFIRMED))
}

fn gone() -> Error {
    Error::NotFound(crate::display!(
        daemon_errors::INTERACTION_NO_LONGER_PENDING_SESSION
    ))
}

pub(crate) fn is_ipc(interaction: &str) -> bool {
    interaction.starts_with(PREFIX)
}

fn waiting(status: &Value) -> bool {
    status["type"] == "active"
        && status["activeFlags"]
            .as_array()
            .is_some_and(|flags| flags.iter().any(|f| f == "waitingOnApproval"))
}

/// The card for an approval Muster can answer, or `None` for any other
/// request. Every scope-bearing field stays in the prompt.
fn card(method: &str, rpc: &Value, params: &Value) -> Option<PendingInteraction> {
    let thread = params["threadId"].as_str()?;
    let title = match method {
        "item/commandExecution/requestApproval"
            if matches!(params["kind"].as_str(), None | Some("command")) =>
        {
            "Run command"
        }
        "item/fileChange/requestApproval" => "Apply file changes",
        _ => return None,
    };
    let mut lines = vec![title.to_owned()];
    if let Some(command) = params["command"].as_str() {
        lines.push(format!("$ {command}"));
    }
    if let Some(cwd) = params["cwd"].as_str() {
        lines.push(format!("in {cwd}"));
    }
    if let Some(reason) = params["reason"].as_str().filter(|r| !r.trim().is_empty()) {
        lines.push(reason.to_owned());
    }
    let mut rest = params.as_object()?.clone();
    for shown in [
        "threadId",
        "turnId",
        "itemId",
        "approvalId",
        "startedAtMs",
        "command",
        "cwd",
        "reason",
        "commandActions",
        "kind",
        "availableDecisions",
    ] {
        rest.remove(shown);
    }
    rest.retain(|_, v| !v.is_null());
    if !rest.is_empty() {
        lines.push(serde_json::to_string_pretty(&rest).ok()?);
    }
    let offered = params["availableDecisions"].as_array();
    let options: Vec<_> = [
        (
            ALLOW,
            "accept",
            crate::display_text::k::interactions::APPROVAL_ALLOW_ONCE,
            Role::Normal,
        ),
        (
            DENY,
            "decline",
            crate::display_text::k::interactions::APPROVAL_DENY,
            Role::Normal,
        ),
        (
            CANCEL,
            "cancel",
            crate::display_text::k::interactions::APPROVAL_CANCEL_TURN,
            Role::Destructive,
        ),
    ]
    .into_iter()
    .filter(|(_, decision, ..)| offered.is_none_or(|o| o.contains(&json!(decision))))
    .collect();
    if options.is_empty() {
        return None;
    }
    let key = format!(
        "{}\n{}\n{rpc}",
        params["itemId"].as_str().unwrap_or_default(),
        params["approvalId"].as_str().unwrap_or_default(),
    );
    Some(PendingInteraction {
        id: format!("{PREFIX}{thread}:{}", hex::encode(key)),
        session: thread.to_owned(),
        kind: "approval".into(),
        prompt: crate::text::clip(&lines.join("\n"), 8192),
        options: options.iter().map(|(o, ..)| (*o).to_owned()).collect(),
        actions: options
            .iter()
            .map(|(option, _, key, role)| crate::queue::action(option, *key, *role))
            .collect(),
        ..Default::default()
    })
}

fn decision(option: &str) -> Option<&'static str> {
    match option {
        ALLOW => Some("accept"),
        DENY => Some("decline"),
        CANCEL => Some("cancel"),
        _ => None,
    }
}

impl DesktopApprovals {
    fn owns(&self, session: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .published
            .iter()
            .any(|p| p.session == session)
    }

    fn published(&self, session: &str) -> Vec<PendingInteraction> {
        self.state
            .lock()
            .unwrap()
            .published
            .iter()
            .filter(|p| p.session == session)
            .cloned()
            .collect()
    }

    /// Fail every waiting answer and forget every request.
    fn clear(&self) {
        let mut state = self.state.lock().unwrap();
        for (_, request) in state.requests.drain() {
            if let Some(done) = request.answered {
                let _ = done.send(Err(unconfirmed()));
            }
        }
        state.blocked.clear();
    }
}

impl AgentService {
    /// Start answering Codex desktop approvals over IPC (ADR 0005). `verify`
    /// checks the app-server's process, as for the writer.
    pub fn spawn_desktop_approvals(self: &Arc<Self>, verify: fn(u32) -> bool) {
        let Some(home) = self.config.codex_home.clone() else {
            return;
        };
        let (tx, rx) = mpsc::unbounded_channel();
        *self.desktop_approvals.answers.lock().unwrap() = Some(tx);
        tokio::spawn(run(Arc::downgrade(self), home, verify, rx));
    }

    /// Whether this session's approvals come over IPC now. Its
    /// Accessibility approval cards are then withdrawn.
    pub(crate) fn desktop_approvals_own(&self, session: &str) -> bool {
        self.desktop_approvals.owns(session)
    }

    pub(crate) fn desktop_approval_cards(&self, session: &str) -> Vec<PendingInteraction> {
        self.desktop_approvals.published(session)
    }

    /// Whether `interaction` is answered over IPC, without a native window.
    pub fn answers_over_ipc(&self, session: &str, interaction: &str) -> bool {
        is_ipc(interaction)
            && self
                .desktop_approvals
                .published(session)
                .iter()
                .any(|p| p.id == interaction)
    }

    pub(crate) async fn answer_desktop_approval(
        &self,
        session: &str,
        interaction: &str,
        option: &str,
        answer: &str,
    ) -> Result<(), Error> {
        self.require_writable(session)?;
        let offered = self
            .desktop_approvals
            .published(session)
            .into_iter()
            .find(|p| p.id == interaction)
            .ok_or_else(gone)?;
        let decision = decision(option)
            .filter(|_| answer.is_empty() && offered.options.iter().any(|o| o == option))
            .ok_or_else(|| Error::Invalid(crate::display!(agent_errors::OPTION_NOT_OFFERED_2)))?;
        if !self.desktop_codex(session) {
            return Err(gone());
        }
        let tx = self
            .desktop_approvals
            .answers
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(gone)?;
        control_guard::delivery_enter(true);
        control_guard::check()?;
        let (done, result) = oneshot::channel();
        control_guard::delivery_attempt();
        tx.send(Answer {
            interaction: interaction.to_owned(),
            decision,
            done,
        })
        .map_err(|_| unconfirmed())?;
        match timeout(ANSWER_TIMEOUT, result).await {
            Ok(Ok(result)) => {
                if result.is_ok() {
                    log::info!("desktop app-server resolved an approval decision={decision}");
                }
                result
            }
            _ => Err(unconfirmed()),
        }
    }

    /// Tell watchers what changed, and withdraw (or restore) the
    /// Accessibility approval cards of each session IPC takes over.
    fn publish_desktop_approvals(&self) {
        let candidates: Vec<_> = {
            let state = self.desktop_approvals.state.lock().unwrap();
            let mut requests: Vec<_> = state
                .requests
                .values()
                .filter(|r| state.blocked.get(&r.thread).is_none_or(HashSet::is_empty))
                .collect();
            requests.sort_by_key(|r| r.order);
            requests.iter().map(|r| r.interaction.clone()).collect()
        };
        let mut eligible = HashMap::new();
        let visible: Vec<PendingInteraction> = candidates
            .into_iter()
            .filter(|p: &PendingInteraction| {
                *eligible
                    .entry(p.session.clone())
                    .or_insert_with(|| self.desktop_codex(&p.session))
            })
            .collect();
        let old = std::mem::replace(
            &mut self.desktop_approvals.state.lock().unwrap().published,
            visible.clone(),
        );
        let ids = |list: &[PendingInteraction]| -> HashSet<String> {
            list.iter().map(|p| p.id.clone()).collect()
        };
        let sessions = |list: &[PendingInteraction]| -> HashSet<String> {
            list.iter().map(|p| p.session.clone()).collect()
        };
        let (old_ids, new_ids) = (ids(&old), ids(&visible));
        let (before, after) = (sessions(&old), sessions(&visible));
        let controllers: HashMap<String, _> = {
            let mut inner = self.inner.lock().unwrap();
            for p in old.iter().filter(|p| !new_ids.contains(&p.id)) {
                inner.interactions.remove(&p.id);
            }
            for p in visible.iter().filter(|p| !old_ids.contains(&p.id)) {
                inner.interactions.insert(p.id.clone(), p.session.clone());
            }
            before
                .symmetric_difference(&after)
                .filter_map(|s| Some((s.clone(), inner.controllers.get(s)?.clone())))
                .collect()
        };
        let native = |session: &str| -> Vec<PendingInteraction> {
            controllers.get(session).map_or_else(Vec::new, |c| {
                c.pending()
                    .into_iter()
                    .filter(|p| p.kind == "approval")
                    .collect()
            })
        };
        for session in after.difference(&before) {
            for card in native(session) {
                let _ = self.events.send(Event::InteractionResolved {
                    session: session.clone(),
                    interaction: card.id,
                });
            }
        }
        for p in old.into_iter().filter(|p| !new_ids.contains(&p.id)) {
            let _ = self.events.send(Event::InteractionResolved {
                session: p.session,
                interaction: p.id,
            });
        }
        for p in visible.into_iter().filter(|p| !old_ids.contains(&p.id)) {
            let _ = self.events.send(Event::Interaction(p));
        }
        for session in before.difference(&after) {
            for card in native(session) {
                let _ = self.events.send(Event::Interaction(card));
            }
        }
    }
}

async fn run(
    weak: Weak<AgentService>,
    home: PathBuf,
    verify: fn(u32) -> bool,
    mut answers: mpsc::UnboundedReceiver<Answer>,
) {
    let mut delay = Duration::from_secs(1);
    loop {
        let (endpoint, path) = codex_writer::endpoint(&home).await;
        if tokio::fs::try_exists(&path).await.unwrap_or(false) {
            let capabilities = json!({"optOutNotificationMethods": QUIET});
            match codex_writer::connect(&path, verify, Some(capabilities)).await {
                Ok(socket) => {
                    log::info!("Codex desktop approvals listening endpoint={endpoint}");
                    delay = Duration::from_secs(1);
                    let mut link = Link::new(socket, weak.clone());
                    let _ = link.serve(&mut answers).await;
                    log::info!("Codex desktop approvals connection closed endpoint={endpoint}");
                }
                Err(issue) => {
                    log::debug!(
                        "Codex desktop approvals skipped endpoint={endpoint} reason={issue:?}"
                    );
                    delay = (delay * 2).min(Duration::from_secs(30));
                }
            }
            let Some(agent) = weak.upgrade() else { return };
            agent.desktop_approvals.clear();
            agent.publish_desktop_approvals();
        } else {
            delay = Duration::from_secs(5);
        }
        if weak.strong_count() == 0 {
            return;
        }
        // An answer can only race the withdrawal of its card.
        let wake = tokio::time::sleep(delay);
        tokio::pin!(wake);
        loop {
            tokio::select! {
                _ = &mut wake => break,
                Some(answer) = answers.recv() => {
                    let _ = answer.done.send(Err(gone()));
                }
            }
        }
    }
}

struct Link {
    socket: Socket,
    next: u64,
    weak: Weak<AgentService>,
    /// Threads this connection subscribed to.
    attached: HashSet<String>,
    /// Threads last seen waiting for an approval.
    waiting: HashSet<String>,
    tried: HashMap<String, Instant>,
    dirty: bool,
}

impl Link {
    fn new(socket: Socket, weak: Weak<AgentService>) -> Self {
        Self {
            socket,
            next: 0,
            weak,
            attached: HashSet::new(),
            waiting: HashSet::new(),
            tried: HashMap::new(),
            dirty: false,
        }
    }

    fn agent(&self) -> Result<Arc<AgentService>, Lost> {
        self.weak.upgrade().ok_or(Lost)
    }

    async fn serve(&mut self, answers: &mut mpsc::UnboundedReceiver<Answer>) -> Result<(), Lost> {
        self.sync().await?;
        let mut tick = tokio::time::interval(TICK);
        loop {
            self.settle().await?;
            tokio::select! {
                frame = self.socket.next() => match frame {
                    Some(Ok(Message::Text(text))) => self.text(&text)?,
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return Err(Lost),
                    Some(Ok(_)) => {}
                },
                Some(answer) = answers.recv() => self.answer(answer).await?,
                _ = tick.tick() => self.dirty = true,
            }
        }
    }

    /// Find the threads already waiting when this connection opened.
    async fn sync(&mut self) -> Result<(), Lost> {
        let mut cursor = Value::Null;
        let mut seen = 0;
        while seen < MAX_LOADED {
            let mut params = json!({"limit": 100});
            if !cursor.is_null() {
                params["cursor"] = cursor;
            }
            let Some(page) = self.call("thread/loaded/list", params).await? else {
                return Ok(());
            };
            let ids: Vec<String> = page["data"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            if ids.is_empty() {
                break;
            }
            seen += ids.len();
            for id in ids {
                let read = self
                    .call("thread/read", json!({"threadId":id,"includeTurns":false}))
                    .await?;
                if read.is_some_and(|r| r["thread"]["id"] == id && waiting(&r["thread"]["status"]))
                {
                    self.waiting.insert(id);
                }
            }
            cursor = page["nextCursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        Ok(())
    }

    /// Subscribe to threads that wait, leave threads that no longer do, and
    /// publish what changed.
    async fn settle(&mut self) -> Result<(), Lost> {
        let agent = self.agent()?;
        let now = Instant::now();
        let join: Vec<String> = self
            .waiting
            .iter()
            .filter(|t| {
                !self.attached.contains(*t)
                    && self.tried.get(*t).is_none_or(|at| now >= *at + RETRY)
                    && agent.desktop_codex(t)
            })
            .cloned()
            .collect();
        drop(agent);
        for thread in join {
            self.attach(&thread).await?;
        }
        let leave: Vec<String> = self
            .attached
            .iter()
            .filter(|t| !self.waiting.contains(*t) && !self.tracks(t))
            .cloned()
            .collect();
        for thread in leave {
            self.detach(&thread).await?;
        }
        if std::mem::take(&mut self.dirty) {
            self.agent()?.publish_desktop_approvals();
        }
        Ok(())
    }

    fn tracks(&self, thread: &str) -> bool {
        let Ok(agent) = self.agent() else {
            return false;
        };
        let state = agent.desktop_approvals.state.lock().unwrap();
        state.requests.values().any(|r| r.thread == thread)
            || state.blocked.get(thread).is_some_and(|b| !b.is_empty())
    }

    /// Join a loaded thread to receive its pending and next requests. No
    /// override: the thread keeps its model, policy and sandbox.
    async fn attach(&mut self, thread: &str) -> Result<(), Lost> {
        self.tried.insert(thread.to_owned(), Instant::now());
        let resumed = self
            .call(
                "thread/resume",
                json!({"threadId":thread,"excludeTurns":true}),
            )
            .await?;
        let Some(resumed) = resumed.filter(|r| r["thread"]["id"] == thread) else {
            log::info!("Codex desktop approvals could not join a waiting thread");
            return Ok(());
        };
        self.attached.insert(thread.to_owned());
        if resumed["thread"]["status"]["type"] != "active" {
            self.waiting.remove(thread);
        }
        Ok(())
    }

    async fn detach(&mut self, thread: &str) -> Result<(), Lost> {
        self.attached.remove(thread);
        self.call("thread/unsubscribe", json!({"threadId":thread}))
            .await?;
        // A request that arrived meanwhile would never see its resolution.
        if self.tracks(thread) {
            self.waiting.insert(thread.to_owned());
            self.tried.remove(thread);
        }
        Ok(())
    }

    async fn answer(&mut self, answer: Answer) -> Result<(), Lost> {
        let agent = self.agent()?;
        let rpc = {
            let mut state = agent.desktop_approvals.state.lock().unwrap();
            let request = state
                .requests
                .values_mut()
                .find(|r| r.interaction.id == answer.interaction);
            match request {
                None => {
                    let _ = answer.done.send(Err(gone()));
                    return Ok(());
                }
                Some(r) if r.answered.is_some() => {
                    let _ = answer.done.send(Err(Error::Conflict(crate::display!(
                        agent_errors::CODEX_APPROVAL_IN_FLIGHT
                    ))));
                    return Ok(());
                }
                Some(r) => {
                    r.answered = Some(answer.done);
                    r.rpc.clone()
                }
            }
        };
        drop(agent);
        let reply = json!({"id":rpc,"result":{"decision":answer.decision}});
        self.socket
            .send(Message::text(reply.to_string()))
            .await
            .map_err(|_| Lost)
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Option<Value>, Lost> {
        self.next += 1;
        let id = self.next;
        let message = json!({"id":id,"method":method,"params":params});
        self.socket
            .send(Message::text(message.to_string()))
            .await
            .map_err(|_| Lost)?;
        let deadline = Instant::now() + CALL_TIMEOUT;
        loop {
            match timeout_at(deadline, self.socket.next()).await {
                Err(_) => return Ok(None),
                Ok(Some(Ok(Message::Text(text)))) => {
                    let Ok(value) = serde_json::from_str::<Value>(&text) else {
                        continue;
                    };
                    if value.get("method").is_none() && value["id"] == id {
                        return Ok(value.get("result").cloned());
                    }
                    self.handle(value)?;
                }
                Ok(Some(Ok(Message::Close(_)) | Err(_)) | None) => return Err(Lost),
                Ok(Some(Ok(_))) => {}
            }
        }
    }

    fn text(&mut self, text: &str) -> Result<(), Lost> {
        match serde_json::from_str::<Value>(text) {
            Ok(value) => self.handle(value),
            Err(_) => Ok(()),
        }
    }

    fn handle(&mut self, value: Value) -> Result<(), Lost> {
        let Some(method) = value["method"].as_str() else {
            // A late reply to a call that timed out.
            return Ok(());
        };
        let params = &value["params"];
        match value.get("id") {
            Some(rpc) => self.request(method, rpc, params),
            None => self.notification(method, params),
        }
    }

    /// Record a request. Muster never replies to one it does not answer.
    fn request(&mut self, method: &str, rpc: &Value, params: &Value) -> Result<(), Lost> {
        let Some(thread) = params["threadId"].as_str() else {
            return Ok(());
        };
        if IGNORED.contains(&method) {
            return Ok(());
        }
        let agent = self.agent()?;
        let mut state = agent.desktop_approvals.state.lock().unwrap();
        let key = rpc.to_string();
        match card(method, rpc, params) {
            Some(interaction) => {
                if !state.requests.contains_key(&key) {
                    state.next += 1;
                    let order = state.next;
                    state.requests.insert(
                        key,
                        Request {
                            rpc: rpc.clone(),
                            thread: thread.to_owned(),
                            order,
                            interaction,
                            answered: None,
                        },
                    );
                }
            }
            None => {
                state
                    .blocked
                    .entry(thread.to_owned())
                    .or_default()
                    .insert(key);
            }
        }
        self.dirty = true;
        Ok(())
    }

    fn notification(&mut self, method: &str, params: &Value) -> Result<(), Lost> {
        let Some(thread) = params["threadId"].as_str() else {
            return Ok(());
        };
        match method {
            "serverRequest/resolved" => {
                let key = params["requestId"].to_string();
                let agent = self.agent()?;
                let mut state = agent.desktop_approvals.state.lock().unwrap();
                if let Some(request) = state.requests.remove(&key)
                    && let Some(done) = request.answered
                {
                    let _ = done.send(Ok(()));
                }
                if let Some(blocked) = state.blocked.get_mut(thread) {
                    blocked.remove(&key);
                }
            }
            "thread/status/changed" => {
                if waiting(&params["status"]) {
                    self.waiting.insert(thread.to_owned());
                } else {
                    self.waiting.remove(thread);
                    self.forget(thread)?;
                }
            }
            "thread/closed" | "thread/archived" | "thread/deleted" => {
                self.waiting.remove(thread);
                self.attached.remove(thread);
                self.forget(thread)?;
            }
            _ => return Ok(()),
        }
        self.dirty = true;
        Ok(())
    }

    /// The thread no longer waits: whoever answered, its requests are over.
    fn forget(&mut self, thread: &str) -> Result<(), Lost> {
        let agent = self.agent()?;
        let mut state = agent.desktop_approvals.state.lock().unwrap();
        let keys: Vec<_> = state
            .requests
            .iter()
            .filter(|(_, r)| r.thread == thread)
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            if let Some(done) = state.requests.remove(&key).and_then(|r| r.answered) {
                let _ = done.send(Ok(()));
            }
        }
        state.blocked.remove(thread);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codex_writer::tests::{ID, UnixListener, fixture, frame, local, respond};
    use crate::controller::{Controller, ProcessIdentity, ProcessState};
    use crate::model::{ControllerKind, SessionState};
    use async_trait::async_trait;
    use tokio_tungstenite::accept_async;

    const TURN: &str = "00000000-1234-4567-89ab-000000000002";

    /// Accept Muster's connection; check it declares nothing but opt-outs.
    async fn join(listener: UnixListener) -> Socket {
        let (stream, _) = listener.accept().await.unwrap();
        let mut s = accept_async(stream).await.unwrap();
        let params = respond(&mut s, "initialize", json!({})).await;
        let capabilities = params["capabilities"].as_object().unwrap();
        assert_eq!(
            capabilities.keys().collect::<Vec<_>>(),
            ["optOutNotificationMethods"]
        );
        assert_eq!(frame(&mut s).await["method"], "initialized");
        s
    }

    async fn notify(s: &mut Socket, method: &str, params: Value) {
        let message = json!({"method":method,"params":params});
        s.send(Message::text(message.to_string())).await.unwrap();
    }

    async fn ask(s: &mut Socket, id: u64, method: &str, params: Value) {
        let message = json!({"id":id,"method":method,"params":params});
        s.send(Message::text(message.to_string())).await.unwrap();
    }

    fn status(flags: &[&str]) -> Value {
        json!({"threadId":ID,"status":{"type":"active","activeFlags":flags}})
    }

    fn command(item: &str) -> Value {
        json!({"threadId":ID,"turnId":TURN,"itemId":item,"startedAtMs":1,
            "command":"echo fixture","cwd":"/tmp","commandActions":[{"type":"unknown","command":"echo fixture"}],
            "networkApprovalContext":{"host":"example.com","protocol":"https"}})
    }

    /// Wait for the listener on a thread already waiting when it connects.
    async fn attached(listener: UnixListener) -> Socket {
        let mut s = join(listener).await;
        respond(
            &mut s,
            "thread/loaded/list",
            json!({"data":[ID],"nextCursor":null}),
        )
        .await;
        let mut thread =
            json!({"id":ID,"status":{"type":"active","activeFlags":["waitingOnApproval"]}});
        let read = respond(&mut s, "thread/read", json!({"thread":thread})).await;
        assert_eq!(read, json!({"threadId":ID,"includeTurns":false}));
        thread["status"]["activeFlags"] = json!(["waitingOnApproval"]);
        let resume = respond(&mut s, "thread/resume", json!({"thread":thread})).await;
        // Joining only: no model, policy, sandbox, path or other override.
        assert_eq!(resume, json!({"threadId":ID,"excludeTurns":true}));
        s
    }

    async fn until(mut done: impl FnMut() -> bool) {
        timeout(Duration::from_secs(5), async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("condition within five seconds");
    }

    fn cards(agent: &AgentService) -> Vec<PendingInteraction> {
        agent
            .pending(ID)
            .into_iter()
            .filter(|p| p.kind == "approval")
            .collect()
    }

    #[tokio::test]
    async fn joins_a_waiting_thread_and_answers_once_confirmed() {
        let (_dir, agent, listener) = fixture().await;
        let mut events = agent.subscribe();
        agent.spawn_desktop_approvals(local);
        let mut s = attached(listener).await;
        ask(
            &mut s,
            7,
            "item/commandExecution/requestApproval",
            command("call_1"),
        )
        .await;
        until(|| !cards(&agent).is_empty()).await;
        let [card] = &cards(&agent)[..] else {
            panic!("one card")
        };
        assert!(card.id.starts_with(PREFIX));
        assert_eq!(card.options, [ALLOW, DENY, CANCEL]);
        assert_eq!(card.actions[2].role, Role::Destructive as i32);
        assert!(
            card.prompt
                .starts_with("Run command\n$ echo fixture\nin /tmp")
        );
        assert!(card.prompt.contains("example.com"), "{}", card.prompt);
        assert!(!card.prompt.contains("commandActions"));
        assert!(agent.answers_over_ipc(ID, &card.id));
        let seen = loop {
            if let Event::Interaction(p) = events.recv().await.unwrap() {
                break p;
            }
        };
        assert_eq!(&seen, card);
        assert!(matches!(
            agent
                .respond_in_session(ID, &card.id, "Allow always", "")
                .await,
            Err(Error::Invalid(_))
        ));
        let id = card.id.clone();
        let answering = agent.clone();
        let delivery = control_guard::Delivery::default();
        let answered = tokio::spawn({
            let delivery = delivery.clone();
            async move {
                delivery
                    .scope(answering.respond_in_session(ID, &id, ALLOW, ""))
                    .await
            }
        });
        let reply = frame(&mut s).await;
        assert_eq!(reply, json!({"id":7,"result":{"decision":"accept"}}));
        notify(
            &mut s,
            "serverRequest/resolved",
            json!({"threadId":ID,"requestId":7}),
        )
        .await;
        answered.await.unwrap().unwrap();
        assert!(!delivery.not_started());
        notify(&mut s, "thread/status/changed", status(&[])).await;
        let left = respond(
            &mut s,
            "thread/unsubscribe",
            json!({"status":"unsubscribed"}),
        )
        .await;
        assert_eq!(left, json!({"threadId":ID}));
        until(|| cards(&agent).is_empty()).await;
        assert!(!agent.answers_over_ipc(ID, &card.id));
    }

    #[tokio::test]
    async fn the_desktop_answering_first_withdraws_the_card() {
        let (_dir, agent, listener) = fixture().await;
        agent.spawn_desktop_approvals(local);
        let mut s = join(listener).await;
        respond(&mut s, "thread/loaded/list", json!({"data":[]})).await;
        // The status notification reaches every connection; the request
        // is replayed once Muster joins.
        notify(
            &mut s,
            "thread/status/changed",
            status(&["waitingOnApproval"]),
        )
        .await;
        let thread =
            json!({"id":ID,"status":{"type":"active","activeFlags":["waitingOnApproval"]}});
        respond(&mut s, "thread/resume", json!({"thread":thread})).await;
        ask(&mut s, 3, "item/fileChange/requestApproval", json!({"threadId":ID,"turnId":TURN,"itemId":"patch","startedAtMs":1,"grantRoot":"/tmp/x"})).await;
        until(|| cards(&agent).len() == 1).await;
        let card = cards(&agent).remove(0);
        assert!(card.prompt.starts_with("Apply file changes\n"));
        assert!(card.prompt.contains("/tmp/x"));
        notify(
            &mut s,
            "serverRequest/resolved",
            json!({"threadId":ID,"requestId":3}),
        )
        .await;
        until(|| cards(&agent).is_empty()).await;
        assert!(matches!(
            agent.respond_in_session(ID, &card.id, DENY, "").await,
            Err(Error::NotFound(_))
        ));
        notify(&mut s, "thread/status/changed", status(&[])).await;
        // Nothing was written for the late answer: the next frame leaves.
        assert_eq!(frame(&mut s).await["method"], "thread/unsubscribe");
    }

    #[tokio::test]
    async fn never_answers_other_requests_and_leaves_their_thread_to_the_window() {
        let (_dir, agent, listener) = fixture().await;
        agent.spawn_desktop_approvals(local);
        let mut s = attached(listener).await;
        ask(
            &mut s,
            1,
            "account/chatgptAuthTokens/refresh",
            json!({"reason":"unauthorized"}),
        )
        .await;
        ask(&mut s, 2, "item/permissions/requestApproval", json!({"threadId":ID,"turnId":TURN,"itemId":"p","startedAtMs":1,"cwd":"/tmp","permissions":{}})).await;
        let mut stdin = command("call_stdin");
        stdin["kind"] = json!("writeStdin");
        ask(&mut s, 3, "item/commandExecution/requestApproval", stdin).await;
        ask(
            &mut s,
            4,
            "item/commandExecution/requestApproval",
            command("call_4"),
        )
        .await;
        ask(
            &mut s,
            5,
            "item/tool/requestUserInput",
            json!({"threadId":ID,"turnId":TURN,"itemId":"q","questions":[]}),
        )
        .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            cards(&agent).is_empty(),
            "the window keeps the thread's approvals"
        );
        notify(
            &mut s,
            "serverRequest/resolved",
            json!({"threadId":ID,"requestId":2}),
        )
        .await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(cards(&agent).is_empty(), "a stdin approval still blocks");
        notify(
            &mut s,
            "serverRequest/resolved",
            json!({"threadId":ID,"requestId":3}),
        )
        .await;
        until(|| cards(&agent).len() == 1).await;
        let card = cards(&agent).remove(0);
        let answering = agent.clone();
        let answered =
            tokio::spawn(async move { answering.respond_in_session(ID, &card.id, DENY, "").await });
        // The first frame Muster writes answers request 4, and only it.
        assert_eq!(
            frame(&mut s).await,
            json!({"id":4,"result":{"decision":"decline"}})
        );
        notify(&mut s, "thread/status/changed", status(&[])).await;
        answered.await.unwrap().unwrap();
        assert_eq!(frame(&mut s).await["method"], "thread/unsubscribe");
    }

    #[tokio::test]
    async fn a_lost_connection_withdraws_cards_and_leaves_answers_unconfirmed() {
        let (_dir, agent, listener) = fixture().await;
        agent.spawn_desktop_approvals(local);
        let mut s = attached(listener).await;
        ask(
            &mut s,
            9,
            "item/commandExecution/requestApproval",
            command("call_9"),
        )
        .await;
        until(|| cards(&agent).len() == 1).await;
        let card = cards(&agent).remove(0);
        let answering = agent.clone();
        let answered =
            tokio::spawn(
                async move { answering.respond_in_session(ID, &card.id, ALLOW, "").await },
            );
        assert_eq!(frame(&mut s).await["id"], 9);
        drop(s);
        assert!(matches!(
            answered.await.unwrap(),
            Err(Error::UnknownOutcome(_))
        ));
        until(|| cards(&agent).is_empty()).await;
    }

    struct Window(PendingInteraction);
    #[async_trait]
    impl Controller for Window {
        fn kind(&self) -> ControllerKind {
            ControllerKind::NativeApp
        }
        fn session_id(&self) -> String {
            ID.into()
        }
        fn state(&self) -> SessionState {
            SessionState::WaitingApproval
        }
        fn process_identity(&self) -> ProcessIdentity {
            ProcessIdentity { pid: 73, start: 7 }
        }
        fn process_state(&self) -> ProcessState {
            ProcessState::Running
        }
        fn pending(&self) -> Vec<PendingInteraction> {
            vec![self.0.clone()]
        }
        async fn send(&self, _: &str) -> Result<(), Error> {
            unreachable!()
        }
        async fn respond(&self, _: &str, _: &str, _: &str) -> Result<(), Error> {
            panic!("an IPC answer never presses the window's button")
        }
        async fn interrupt(&self) -> Result<(), Error> {
            unreachable!()
        }
        async fn stop(&self) {}
    }

    #[tokio::test]
    async fn the_windows_card_steps_aside_while_ipc_answers() {
        let (_dir, agent, listener) = fixture().await;
        let ax = PendingInteraction {
            id: "ax-card".into(),
            session: ID.into(),
            kind: "approval".into(),
            options: vec!["Yes".into(), "No".into()],
            ..Default::default()
        };
        assert!(agent.attach_native(Arc::new(Window(ax.clone()))));
        assert_eq!(cards(&agent), std::slice::from_ref(&ax));
        let mut events = agent.subscribe();
        agent.spawn_desktop_approvals(local);
        let mut s = attached(listener).await;
        ask(
            &mut s,
            2,
            "item/commandExecution/requestApproval",
            command("call_2"),
        )
        .await;
        until(|| cards(&agent).len() == 1 && cards(&agent)[0].id != ax.id).await;
        let mut withdrawn = false;
        while let Ok(event) = events.try_recv() {
            withdrawn |= matches!(&event, Event::InteractionResolved { interaction, .. } if *interaction == ax.id);
        }
        assert!(withdrawn, "watchers are told the window's card left");
        notify(&mut s, "thread/status/changed", status(&[])).await;
        respond(
            &mut s,
            "thread/unsubscribe",
            json!({"status":"unsubscribed"}),
        )
        .await;
        until(|| cards(&agent) == [ax.clone()]).await;
        let mut restored = false;
        while let Ok(event) = events.try_recv() {
            restored |= matches!(&event, Event::Interaction(p) if p.id == ax.id);
        }
        assert!(
            restored,
            "the window's card returns while it is still there"
        );
    }

    /// A synthetic Responses model: the first call after a prompt runs a
    /// command that appends to `marker`; then it replies.
    #[cfg(target_os = "macos")]
    async fn model(listener: tokio::net::TcpListener, marker: std::path::PathBuf) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        loop {
            let Ok((mut tcp, _)) = listener.accept().await else {
                return;
            };
            let marker = marker.clone();
            tokio::spawn(async move {
                let mut buffer = Vec::new();
                loop {
                    let head = loop {
                        if let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
                            break end + 4;
                        }
                        let mut chunk = [0; 8192];
                        match tcp.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buffer.extend_from_slice(&chunk[..n]),
                        }
                    };
                    let header = String::from_utf8_lossy(&buffer[..head]).to_lowercase();
                    let length = header
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    while buffer.len() < head + length {
                        let mut chunk = [0; 8192];
                        match tcp.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buffer.extend_from_slice(&chunk[..n]),
                        }
                    }
                    let request: Value =
                        serde_json::from_slice(&buffer[head..head + length]).unwrap_or_default();
                    let responses = header.starts_with("post") && header.contains("/responses");
                    buffer.drain(..head + length);
                    let (status, kind, body) = if !responses {
                        ("404 Not Found", "application/json", b"{}".to_vec())
                    } else {
                        let input = request["input"].as_array().cloned().unwrap_or_default();
                        let prompt = input.iter().rposition(|i| i["role"] == "user").unwrap_or(0);
                        let answered = input[prompt..]
                            .iter()
                            .any(|i| i["type"].as_str().is_some_and(|t| t.ends_with("_output")));
                        let item = if answered {
                            json!({"type":"message","id":"msg_1","role":"assistant","content":[{"type":"output_text","text":"fixture done"}]})
                        } else {
                            let cmd = format!("echo run >> {}", marker.display());
                            json!({"type":"function_call","id":"fc_1","call_id":format!("call_{}", buffer.len() + input.len()),"name":"exec_command","arguments":json!({"cmd":cmd}).to_string()})
                        };
                        let usage = json!({"input_tokens":1,"input_tokens_details":null,"output_tokens":1,"output_tokens_details":null,"total_tokens":2});
                        let events = [
                            (
                                "response.created",
                                json!({"type":"response.created","response":{"id":"resp_1"}}),
                            ),
                            (
                                "response.output_item.done",
                                json!({"type":"response.output_item.done","output_index":0,"item":item}),
                            ),
                            (
                                "response.completed",
                                json!({"type":"response.completed","response":{"id":"resp_1","usage":usage}}),
                            ),
                        ];
                        let body: String = events
                            .iter()
                            .map(|(e, d)| format!("event: {e}\ndata: {d}\n\n"))
                            .collect();
                        ("200 OK", "text/event-stream", body.into_bytes())
                    };
                    let reply = format!(
                        "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\n\r\n",
                        body.len()
                    );
                    if tcp.write_all(reply.as_bytes()).await.is_err()
                        || tcp.write_all(&body).await.is_err()
                    {
                        return;
                    }
                }
            });
        }
    }

    /// The desktop's side: one client that starts turns and sees requests.
    #[cfg(target_os = "macos")]
    struct Desktop {
        socket: Socket,
        next: u64,
    }

    #[cfg(target_os = "macos")]
    impl Desktop {
        async fn call(&mut self, method: &str, params: Value) -> Value {
            self.next += 1;
            let id = self.next;
            let message = json!({"id":id,"method":method,"params":params});
            self.socket
                .send(Message::text(message.to_string()))
                .await
                .unwrap();
            let reply = self
                .until(|v| v.get("method").is_none() && v["id"] == id)
                .await;
            assert!(reply.get("error").is_none(), "{method}: {reply}");
            reply["result"].clone()
        }

        async fn until(&mut self, mut found: impl FnMut(&Value) -> bool) -> Value {
            timeout(Duration::from_secs(30), async {
                loop {
                    let frame = self.socket.next().await.unwrap().unwrap();
                    let Message::Text(text) = frame else { continue };
                    let value: Value = serde_json::from_str(&text).unwrap();
                    if found(&value) {
                        return value;
                    }
                }
            })
            .await
            .expect("the app-server answers within 30 seconds")
        }

        async fn approval(&mut self) -> Value {
            self.until(|v| v["method"] == "item/commandExecution/requestApproval")
                .await
        }
    }

    /// The bundled app-server routes a desktop thread's approval to Muster's
    /// listener, which answers it; the desktop sees it resolved.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    #[ignore = "runs a Codex app-server: MUSTER_CODEX_CLI=<path to codex>"]
    async fn bundled_app_server_routes_a_desktop_approval_to_muster() {
        use std::os::unix::fs::PermissionsExt;
        let cli = std::env::var_os("MUSTER_CODEX_CLI").expect("MUSTER_CODEX_CLI");
        let home = tempfile::Builder::new()
            .prefix("codex")
            .tempdir_in("/tmp")
            .unwrap();
        let work = home.path().join("work");
        std::fs::create_dir(&work).unwrap();
        let work = work.canonicalize().unwrap();
        let marker = work.join("marker");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(model(listener, marker.clone()));
        std::fs::write(
            home.path().join("config.toml"),
            format!(
                "model = \"mock-model\"\nmodel_provider = \"mock\"\nsandbox_mode = \"workspace-write\"\n\
                 approvals_reviewer = \"user\"\n\n[model_providers.mock]\nname = \"mock\"\n\
                 base_url = \"http://127.0.0.1:{port}/v1\"\nwire_api = \"responses\"\n\
                 requires_openai_auth = false\nrequest_max_retries = 0\nstream_max_retries = 0\n\n\
                 [projects.\"{}\"]\ntrust_level = \"trusted\"\n",
                work.display()
            ),
        )
        .unwrap();
        let relay = home.path().join("muster-desktop");
        std::fs::create_dir(&relay).unwrap();
        std::fs::set_permissions(&relay, std::fs::Permissions::from_mode(0o700)).unwrap();
        let sock = relay.join("owner.sock");
        let _server = tokio::process::Command::new(cli)
            .args([
                "app-server",
                "--listen",
                &format!("unix://{}", sock.display()),
            ])
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("HOME", home.path())
            .env("CODEX_HOME", home.path())
            .env("RUST_LOG", "warn")
            .current_dir(&work)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        until(|| sock.exists()).await;
        std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600)).unwrap();

        let stream = tokio::net::UnixStream::connect(&sock).await.unwrap();
        let (socket, _) = tokio_tungstenite::client_async("ws://localhost/rpc", stream)
            .await
            .unwrap();
        let mut desktop = Desktop { socket, next: 0 };
        desktop
            .call(
                "initialize",
                json!({"clientInfo":{"name":"Codex Desktop","version":"0"}}),
            )
            .await;
        let initialized = json!({"method":"initialized"}).to_string();
        desktop
            .socket
            .send(Message::text(initialized))
            .await
            .unwrap();
        let started = desktop
            .call(
                "thread/start",
                json!({"cwd":work,"approvalPolicy":"untrusted","sandbox":"workspace-write","approvalsReviewer":"user"}),
            )
            .await;
        let thread = started["thread"]["id"].as_str().unwrap().to_owned();
        let turn = |text: &str| json!({"threadId":thread,"input":[{"type":"text","text":text}]});
        // A first turn, answered by the desktop, writes the rollout.
        desktop.call("turn/start", turn("warm up")).await;
        let first = desktop.approval().await;
        let reply = json!({"id":first["id"],"result":{"decision":"accept"}});
        desktop
            .socket
            .send(Message::text(reply.to_string()))
            .await
            .unwrap();
        desktop.until(|v| v["method"] == "turn/completed").await;

        let agent = AgentService::start(crate::AgentConfig {
            codex_home: Some(home.path().to_owned()),
            claude_home: None,
            deepseek_home: None,
            orca: Default::default(),
            claude_desktop: None,
            orca_claude_home: None,
            ..Default::default()
        });
        agent.rescan().await;
        assert!(agent.desktop_codex(&thread));
        agent.spawn_desktop_approvals(|_| true);

        desktop.call("turn/start", turn("run it")).await;
        let asked = desktop.approval().await;
        let card = timeout(Duration::from_secs(30), async {
            loop {
                if let Some(card) = agent
                    .pending(&thread)
                    .into_iter()
                    .find(|p| p.id.starts_with(PREFIX))
                {
                    return card;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("Muster sees the desktop's approval");
        assert!(card.prompt.contains("echo run"), "{}", card.prompt);
        agent
            .respond_in_session(&thread, &card.id, ALLOW, "")
            .await
            .unwrap();
        let resolved = desktop
            .until(|v| v["method"] == "serverRequest/resolved")
            .await;
        assert_eq!(resolved["params"]["requestId"], asked["id"]);
        desktop.until(|v| v["method"] == "turn/completed").await;
        assert_eq!(std::fs::read_to_string(&marker).unwrap().lines().count(), 2);
        until(|| {
            agent
                .pending(&thread)
                .iter()
                .all(|p| !p.id.starts_with(PREFIX))
        })
        .await;
        let loaded = desktop.call("thread/loaded/list", json!({})).await;
        assert_eq!(loaded["data"], json!([thread]));
    }
}
