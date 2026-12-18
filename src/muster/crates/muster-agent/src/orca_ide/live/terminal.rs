//! Codex and Claude Code CLIs that run in Orca's terminals, driven through
//! Orca (ADR 0011). Muster lists such a conversation as its own Codex or
//! Claude Code session; while Orca shows it in a terminal, a message for
//! it goes through Orca's runtime as a keyed terminal prompt, the way
//! Orca's own desktop client sends one, and not through the provider's
//! desktop app.
//!
//! Which conversation a terminal agent is comes from Orca's identity record
//! ([`identity`]); which panes show it, from `agent.list`. A CLI that
//! record does not name is found by its own process instead (ADR 0011):
//! the one process in an Orca terminal that holds the conversation open,
//! whose environment names its pane. Right before a
//! prompt is typed, the pane is asked again which agent it runs, its
//! terminal is resolved, and the terminal must run an agent that is not
//! waiting for an approval. A prompt is keyed by Muster's operation, so
//! Orca keeps a receipt of it and answers a repeated key from that receipt:
//! nothing is ever typed twice, and a lost reply is looked up with a
//! replay-only request that cannot type anything.

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use super::*;
use crate::orca_ide::ax_fallback;
use crate::orca_ide::identity::{self, Agent};

/// How long Orca watches for the agent to start a turn after a prompt is
/// submitted. For Codex see the additional proof in archived ADR 0482.
const SUBMIT_WAIT: Duration = Duration::from_secs(8);
/// A steering prompt often has no turn of its own. Keep replay parameters
/// identical even when the current turn has since finished (ADR 0011).
const STEER_WAIT: Duration = Duration::from_millis(500);
const IDLE_CHECK_BUDGET: Duration = Duration::from_millis(500);
const MAX_IDLE_CHECKS: u8 = 2;

/// The prefix Orca's terminal calls give its session ids.
const ORCA_SESSION: &str = "orca_session_id:";

/// One terminal agent that is one of Muster's sessions.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Hosted {
    /// Orca's session id of the agent, bare.
    pub(super) orca: String,
    pub(super) agent: Agent,
    /// The panes that show it, as `(paneKey, worktreeId)`.
    pub(super) panes: Vec<(String, String)>,
    pub(super) state: SessionState,
    /// The title Orca gives the agent, from its first row.
    pub(super) title: String,
}

/// The terminal agents the last successful read found, by Muster session.
#[derive(Clone, Debug, Default)]
pub(super) struct Hosting {
    /// The runtime they were read under.
    pub(super) at: Option<Serving>,
    pub(super) sessions: HashMap<String, Hosted>,
}

impl Hosting {
    fn get(&self, at: &Serving, session: &str) -> Option<&Hosted> {
        self.at
            .as_ref()
            .filter(|read| *read == at)
            .and_then(|_| self.sessions.get(session))
    }
}

/// A Codex or Claude Code CLI in an Orca terminal, found by its own
/// process when Orca's identity record does not name it (ADR 0011). Its
/// environment names the pane Orca started it in.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneProcess {
    pub pid: u32,
    /// Start time, in the unit of [`ProcessIdentity::start`].
    pub start: u64,
    pub pane: String,
    pub worktree: String,
}

/// Checked right before a prompt is typed: the process still runs, is the
/// foreground of its terminal, is in the same pane and still holds the
/// conversation. `Err` says why not, for the person who sent it.
pub type PaneCheck = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

/// One session [`Bridge::adopt`] bound to a pane through its process.
pub(super) struct Adopted {
    at: Serving,
    process: PaneProcess,
    check: PaneCheck,
    /// The conversation as Muster lists it, whose record confirms a prompt.
    discovered: crate::viewer::Discovered,
}

/// A prompt Orca has not confirmed, with what it takes to ask for its
/// receipt again: the same key, terminal and text.
#[derive(Clone)]
pub(super) struct PendingPrompt {
    operation: String,
    key: String,
    /// Set once the terminal is resolved, right before the prompt is sent.
    handle: Option<String>,
    baseline: Option<Baseline>,
    entered: bool,
    wait: Duration,
    idle_checks: u8,
    text: String,
    confirmation: Option<crate::control_guard::Confirmation>,
    /// For a session bound through its process: the conversation's own
    /// record, read from before the prompt (ADR 0011).
    receipt: Option<Arc<Mutex<crate::receipt::Receipt>>>,
}

/// Orca can miss a Codex turn start, or Codex can steer an existing
/// turn (ADR 0011). Keep the baseline in memory with the
/// pending operation. Never count an assistant echo or a partial tail.
#[derive(Clone)]
struct Baseline {
    at: Serving,
    orca: String,
    pane: (String, String),
    users: Vec<[u8; 32]>,
}

impl Baseline {
    fn users(link: &rpc::Link, orca: &str, timeout: Duration) -> Option<Vec<[u8; 32]>> {
        let request = Request::agent_read(orca, 100).ok()?;
        let log = link.call(&Launch(link.process()), &request, timeout).ok()?;
        if log["kind"] != "terminal"
            || log["source"] != "transcript"
            || log["agent"] != "codex"
            || log["limited"] != false
            || bare(log["orcaSessionId"].as_str()?) != orca
        {
            return None;
        }
        let entries = log["entries"].as_array()?;
        if entries.len() > 100 {
            return None;
        }
        let mut users = Vec::new();
        for item in entries {
            if item["kind"] != "message" {
                return None;
            }
            match item["role"].as_str()? {
                "user" => users.push(Sha256::digest(item["text"].as_str()?).into()),
                "assistant" => (),
                _ => return None,
            }
        }
        (!users.is_empty()).then_some(users)
    }

    fn capture(link: &rpc::Link, at: &Serving, hosted: &Hosted) -> Option<Self> {
        let [pane] = hosted.panes.as_slice() else {
            return None;
        };
        if hosted.agent != Agent::Codex
            || !matches!(hosted.state, SessionState::Idle | SessionState::Running)
        {
            return None;
        }
        Some(Self {
            at: at.clone(),
            orca: hosted.orca.clone(),
            pane: pane.clone(),
            users: Self::users(link, &hosted.orca, TIMEOUT)?,
        })
    }

    fn matches(&self, hosted: &Hosted) -> bool {
        hosted.agent == Agent::Codex
            && hosted.orca == self.orca
            && hosted.panes.as_slice() == std::slice::from_ref(&self.pane)
    }
}

/// A paste, even one accepted by Orca, can be held at a dialog. Require
/// explicit submission from the receipt for this exact request.
fn submitted(result: &Value, handle: &str, key: &str) -> bool {
    let send = &result["send"];
    let prompt = &send["prompt"];
    let submit = &prompt["submit"];
    send["accepted"] == true
        && send["handle"] == handle
        && prompt["requestId"] == key
        && prompt["provider"] == "codex"
        && prompt["observation"] == "supported"
        && prompt["stages"]
            .as_array()
            .is_some_and(|s| s.iter().any(|v| v == "input_accepted"))
        && submit.get("withheldFor").is_none()
        && submit["enteredAt"].as_u64().is_some_and(|time| time > 0)
}

struct Target {
    wait: Duration,
    link: Arc<rpc::Link>,
    handle: String,
    baseline: Option<Baseline>,
    /// Orca sees no agent in the terminal and so types the text as it is,
    /// then Return (ADR 0011): a line break in it would submit early.
    raw: bool,
}

pub(super) fn bare(id: &str) -> &str {
    id.strip_prefix(ORCA_SESSION).unwrap_or(id)
}

/// What Orca's hook state says a terminal agent does.
pub(super) fn state_of(state: &str) -> SessionState {
    match state {
        "working" => SessionState::Running,
        "waiting" | "blocked" => SessionState::WaitingApproval,
        "done" => SessionState::Idle,
        _ => SessionState::Unknown,
    }
}

/// The terminal agents of an `agent.list` result: `(orca, agent, pane,
/// worktree, state)` for each terminal row of a Codex, Claude Code or DSH agent
/// that Orca identified.
fn rows(result: &Value) -> Vec<(String, Agent, String, String, SessionState, String)> {
    let Some(agents) = result["agents"].as_array() else {
        return Vec::new();
    };
    agents
        .iter()
        .filter(|row| row["kind"] == "terminal")
        .filter_map(|row| {
            let orca = bare(row["orcaSessionId"].as_str()?);
            let agent = Agent::of(row["agent"].as_str()?)?;
            let pane = row["paneKey"].as_str().filter(|p| !p.is_empty())?;
            let worktree = row["worktreeId"].as_str().filter(|w| !w.is_empty())?;
            (!orca.is_empty()).then(|| {
                (
                    orca.to_owned(),
                    agent,
                    pane.to_owned(),
                    worktree.to_owned(),
                    state_of(row["state"].as_str().unwrap_or_default()),
                    row["title"].as_str().unwrap_or_default().to_owned(),
                )
            })
        })
        .collect()
}

/// Reads which of Muster's sessions run in an Orca terminal now. `known`
/// says whether Muster lists a session of that agent under that id. `None`
/// when Orca could not be read: what was known stays known.
fn read(
    link: &rpc::Link,
    home: &Path,
    known: &dyn Fn(&str, Agent) -> bool,
    listed: Option<&Value>,
) -> Option<HashMap<String, Hosted>> {
    let rows = match listed {
        // Both providers must observe the same agent.list snapshot.
        Some(result) => rows(result),
        // Offline chat fixtures exercise terminal RPC independently.
        None => {
            if !identity::path(home).is_file() {
                return Some(HashMap::new());
            }
            let request = Request::agent_list(None).ok()?;
            let result = link
                .call(&Launch(link.process()), &request, TIMEOUT)
                .inspect_err(|error| log::debug!(target: "agent", "Orca's agents: {error}"))
                .ok()?;
            rows(&result)
        }
    };
    if rows.is_empty() {
        return Some(HashMap::new());
    }
    let db = identity::path(home);
    if !db.is_file() {
        return Some(HashMap::new());
    }
    let ids: Vec<&str> = rows.iter().map(|row| row.0.as_str()).collect();
    let links = identity::links(&db, &ids)
        .inspect_err(|error| log::debug!(target: "agent", "Orca's agent identities: {error}"))
        .ok()?;
    let mut hosted: HashMap<String, Hosted> = HashMap::new();
    for (orca, agent, pane, worktree, state, title) in rows {
        let Some(link) = links.get(&orca).filter(|link| link.agent == agent) else {
            continue;
        };
        if !known(&link.native, agent) {
            continue;
        }
        let entry = hosted.entry(link.native.clone()).or_insert_with(|| Hosted {
            orca: orca.clone(),
            agent,
            panes: Vec::new(),
            state,
            title,
        });
        // One conversation is one Orca session; a second id for it would
        // leave the target unclear, so neither is driven.
        if entry.orca != orca {
            entry.panes.clear();
            entry.state = SessionState::Unknown;
            entry.orca.clear();
            continue;
        }
        if !entry.orca.is_empty() {
            entry.panes.push((pane, worktree));
        }
    }
    hosted.retain(|_, hosted| !hosted.orca.is_empty());
    Some(hosted)
}

/// Where each session found in one pane is, for the Accessibility
/// fallback (ADR 0011). A session in several panes gets no mark.
fn marks(at: &Serving, found: &HashMap<String, Hosted>) -> HashMap<String, ax_fallback::Mark> {
    let tab = |pane: &str| pane.split_once(':').map_or(pane, |(tab, _)| tab).to_owned();
    let tabs: Vec<String> = found
        .values()
        .flat_map(|hosted| hosted.panes.iter().map(|(pane, _)| tab(pane)))
        .collect();
    let read_unix = now_ms() / 1000;
    found
        .iter()
        .filter_map(|(session, hosted)| {
            let [(pane, worktree)] = hosted.panes.as_slice() else {
                return None;
            };
            let siblings = tabs.iter().filter(|t| **t == tab(pane)).count() - 1;
            Some((
                session.clone(),
                ax_fallback::Mark {
                    agent: hosted.agent,
                    worktree: worktree.clone(),
                    pane: pane.clone(),
                    title: hosted.title.clone(),
                    siblings,
                    state: hosted.state,
                    process: at.process,
                    read_at: Instant::now(),
                    read_unix,
                },
            ))
        })
        .collect()
}

/// Brings the terminal agents up to date after a read of the launch `at`
/// serves: a controller for each of Muster's sessions an Orca terminal
/// shows, its state, and its detachment once no terminal shows it.
pub(super) fn refresh(
    agent: &AgentService,
    bridge: &Arc<Bridge>,
    link: &rpc::Link,
    at: &Serving,
    listed: Option<&Value>,
    send: &dyn Fn(&str, ControllerEvent),
) {
    let known = |session: &str, of: Agent| {
        agent.session_provider(session).as_deref() == Some(of.provider())
    };
    let Some(found) = read(link, &bridge.home, &known, listed) else {
        return;
    };
    let previous = std::mem::replace(
        &mut *bridge.hosting.lock().unwrap(),
        Hosting {
            at: Some(at.clone()),
            sessions: found.clone(),
        },
    );
    *bridge.marks.lock().unwrap() = marks(at, &found);
    for (session, process) in agent.controllers_of(ControllerKind::Plugin) {
        if process == at.process
            && previous.sessions.contains_key(&session)
            && !found.contains_key(&session)
        {
            send(&session, ControllerEvent::Detached { process });
        }
    }
    for (session, hosted) in &found {
        agent.bind_terminal(session, hosted.agent);
        let controller = Terminal::new(session.clone(), at.clone(), bridge.clone());
        if agent.attach_native(controller as Arc<dyn Controller>) {
            log::info!(
                target: "agent",
                "{} session {} runs in an Orca terminal; it is driven through Orca",
                hosted.agent.as_str(),
                session.chars().take(8).collect::<String>()
            );
        }
        let was = previous.get(at, session).map(|h| h.state);
        if was != Some(hosted.state) {
            send(session, ControllerEvent::State(hosted.state));
        }
    }
    bridge.check_idle_prompt(at, &found);
}

/// Lets go of the sessions bound through their processes (ADR 0011) whose
/// process exited, whose Orca launch no longer serves the runtime, or that
/// Orca's identity record now names. Their controllers detach.
pub(super) fn prune_adopted(
    bridge: &Bridge,
    status: &Status,
    host: &dyn Host,
    send: &dyn Fn(&str, ControllerEvent),
) {
    let serving = match status {
        Status::Live(link, _) => Some(Serving::of(link)),
        _ => None,
    };
    let hosting = bridge.hosting.lock().unwrap().clone();
    let mut ended = Vec::new();
    bridge.adopted.lock().unwrap().retain(|session, entry| {
        let keep = serving.as_ref() == Some(&entry.at)
            && hosting.get(&entry.at, session).is_none()
            && !host.exited(ProcessIdentity {
                pid: entry.process.pid,
                start: entry.process.start,
            });
        if !keep {
            ended.push((session.clone(), entry.at.process));
        }
        keep
    });
    for (session, process) in ended {
        if hosting.sessions.contains_key(&session) {
            continue;
        }
        send(&session, ControllerEvent::Detached { process });
    }
    // A prompt still unconfirmed when its send returned is confirmed once
    // the conversation's record shows it.
    let waiting: Vec<_> = bridge
        .prompts
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, row)| row.receipt.is_some())
        .map(|(session, row)| (session.clone(), row.operation.clone()))
        .collect();
    for (session, operation) in waiting {
        if bridge.recorded(&session, &operation, Duration::ZERO)
            && let Err(error) = bridge.settle_prompt(&session, &operation)
        {
            log::debug!(target: "agent", "Orca terminal receipt could not be stored: {error}");
        }
    }
}

/// The key of the prompt of `operation`: the same operation is always the
/// same key, also after a daemon restart.
fn prompt_key(session: &str, operation: &str) -> String {
    let mut bytes = mark("muster.orca.terminal-prompt", session, operation);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = hex::encode(bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// What Orca's receipt of a prompt says (ADR 0011, section 15):
/// `Some(true)` when Orca saw the agent start a turn on it, `Some(false)`
/// when Orca typed nothing, `None` otherwise. Orca's `input_accepted` alone
/// is not a send: it means the text was pasted, and Orca may have held the
/// submit back, or the agent may be at a prompt of its own.
fn outcome(result: &Value) -> Option<bool> {
    let send = &result["send"];
    match send["accepted"].as_bool()? {
        true => {
            let prompt = &send["prompt"];
            let started = prompt["stages"]
                .as_array()
                .is_some_and(|stages| stages.iter().any(|stage| stage == "turn_started"));
            (started && prompt["observation"] == "supported").then_some(true)
        }
        false if send["bytesWritten"].as_u64() == Some(0) => Some(false),
        false => None,
    }
}

/// Why Orca typed nothing, for the person who sent it.
fn refused(result: &Value) -> String {
    let reason = result["send"]["refusedReason"].as_str().unwrap_or_default();
    match reason {
        "permission" | "approval-unseen" => {
            "the agent in the Orca terminal is waiting for an approval; answer it there first"
                .into()
        }
        "no-agent" => "no agent is running in that Orca terminal".into(),
        _ => "Orca did not type the message into the terminal".into(),
    }
}

impl Bridge {
    /// A read of Orca's runtime for a prompt to `session` was not answered
    /// before anything was dispatched.
    fn note_unreachable(&self, session: &str) {
        self.unreachable
            .lock()
            .unwrap()
            .insert(session.to_owned(), Instant::now());
    }

    /// Whether the last prompt to `session` found Orca's runtime
    /// unreachable before dispatch, and if so the mark the Accessibility
    /// fallback may use, or why it may not (ADR 0011). Taken once.
    pub fn ax_fallback(&self, session: &str) -> Option<Result<ax_fallback::Mark, Error>> {
        let since = self.unreachable.lock().unwrap().remove(session)?;
        let now = Instant::now();
        if now.saturating_duration_since(since) > ax_fallback::UNREACHABLE_TTL {
            return None;
        }
        Some(ax_fallback::eligible(
            self.marks.lock().unwrap().get(session),
            now,
        ))
    }

    /// The terminal a prompt for `session` goes to, checked right before
    /// it is sent: the one pane that shows the session still runs its
    /// agent, its terminal is connected, and the agent is not waiting for
    /// an approval. Nothing is typed by any of these reads.
    fn terminal_of(&self, at: &Serving, session: &str) -> Result<Target, Error> {
        let not_sent = |why: &str| {
            Error::Unavailable(crate::display!(agent_errors::NOT_SENT_BECAUSE, why = why))
        };
        let Some((link, _)) = self.live(at) else {
            self.note_unreachable(session);
            return Err(CallError::NotSent(
                "it is not running in the launch this session was read from".into(),
            )
            .into());
        };
        let hosted = self.hosting.lock().unwrap().get(at, session).cloned();
        let Some(hosted) = hosted else {
            return self.adopted_target(at, link, session);
        };
        let [(pane, worktree)] = hosted.panes.as_slice() else {
            return Err(not_sent(
                "This session is open in more than one Orca terminal; send from Orca",
            ));
        };
        // A pane can retain its Orca id while the provider link changes.
        let links = identity::links(&identity::path(&self.home), &[&hosted.orca])?;
        if !links
            .get(&hosted.orca)
            .is_some_and(|l| l.native == session && l.agent == hosted.agent)
        {
            return Err(not_sent("The Orca terminal identity changed"));
        }
        // Capture the history before the final pane and permission checks.
        let baseline = Baseline::capture(&link, at, &hosted);
        let call = |request: Request| {
            link.call(&Launch(at.process), &request, TIMEOUT)
                .inspect_err(|error| {
                    if matches!(error, CallError::NotSent(_)) {
                        self.note_unreachable(session);
                    }
                })
                .map_err(unread)
        };
        let now = call(Request::terminal_agent_id(pane, worktree)?)?;
        if now["orcaSessionId"].as_str().map(bare) != Some(hosted.orca.as_str()) {
            return Err(not_sent("The Orca terminal no longer runs this session"));
        }
        let terminal = call(Request::terminal_resolve_pane(pane, worktree)?)?;
        let terminal = &terminal["terminal"];
        let handle = terminal["handle"]
            .as_str()
            .filter(|handle| rpc::valid_terminal_handle(handle))
            .ok_or_else(|| not_sent("Orca did not name the session's terminal"))?;
        if terminal["connected"] != true {
            return Err(not_sent("The session's Orca terminal is not connected"));
        }
        let status = call(Request::terminal_agent_status(handle)?)?;
        let status = &status["agentStatus"];
        if status["isRunningAgent"] != true {
            return Err(not_sent(
                "No agent is running in the session's Orca terminal",
            ));
        }
        if status["status"] == "permission" {
            return Err(Error::Conflict(crate::display!(
                agent_errors::AGENT_ORCA_TERMINAL_WAITING_APPROVAL_ANSWER
            )));
        }
        let wait = if baseline.is_some()
            && hosted.state == SessionState::Running
            && status["handle"] == handle
            && status["status"] == "working"
        {
            STEER_WAIT
        } else {
            SUBMIT_WAIT
        };
        Ok(Target {
            wait,
            link,
            handle: handle.to_owned(),
            baseline,
            raw: false,
        })
    }

    /// The terminal for a session bound through its process (ADR 0011),
    /// checked right before a prompt is typed. Orca knows no agent session
    /// for it, so the checks are the process's own: it still runs in the
    /// foreground of the same pane and holds the conversation. Then the
    /// pane's terminal must be connected and not at an approval.
    fn adopted_target(
        &self,
        at: &Serving,
        link: Arc<rpc::Link>,
        session: &str,
    ) -> Result<Target, Error> {
        let not_sent = |why: &str| {
            Error::Unavailable(crate::display!(agent_errors::NOT_SENT_BECAUSE, why = why))
        };
        let (process, check) = {
            let adopted = self.adopted.lock().unwrap();
            let entry = adopted
                .get(session)
                .filter(|entry| entry.at == *at)
                .ok_or_else(|| not_sent("This session no longer runs in an Orca terminal"))?;
            (entry.process.clone(), entry.check.clone())
        };
        let call = |request: Request| {
            link.call(&Launch(at.process), &request, TIMEOUT)
                .inspect_err(|error| {
                    if matches!(error, CallError::NotSent(_)) {
                        self.note_unreachable(session);
                    }
                })
                .map_err(unread)
        };
        let terminal = call(Request::terminal_resolve_pane(
            &process.pane,
            &process.worktree,
        )?)?;
        let terminal = &terminal["terminal"];
        let handle = terminal["handle"]
            .as_str()
            .filter(|handle| rpc::valid_terminal_handle(handle))
            .ok_or_else(|| not_sent("Orca did not name the CLI's terminal"))?;
        if terminal["connected"] != true {
            return Err(not_sent("The CLI's Orca terminal is not connected"));
        }
        let status = call(Request::terminal_agent_status(handle)?)?;
        let status = &status["agentStatus"];
        if status["status"] == "permission" {
            return Err(Error::Conflict(crate::display!(
                agent_errors::AGENT_ORCA_TERMINAL_WAITING_APPROVAL_ANSWER
            )));
        }
        // Last, so that nothing but the send itself follows it.
        if let Err(why) = check() {
            self.adopted.lock().unwrap().remove(session);
            return Err(not_sent(&why));
        }
        Ok(Target {
            wait: SUBMIT_WAIT,
            link,
            handle: handle.to_owned(),
            baseline: None,
            raw: status["isRunningAgent"] != true,
        })
    }

    /// Binds `session` to the Orca pane its CLI `process` runs in, for a
    /// CLI Orca's identity record does not name (ADR 0011), and attaches
    /// its controller. `check` is asked again before every prompt. Nothing
    /// changes for a session the record names or while Orca's runtime is
    /// not live.
    pub fn adopt(
        self: &Arc<Self>,
        agent: &AgentService,
        session: &str,
        process: PaneProcess,
        check: PaneCheck,
    ) -> bool {
        let Ok(at) = self.serving() else {
            return false;
        };
        if self.hosting.lock().unwrap().get(&at, session).is_some() {
            return false;
        }
        let Some(discovered) = agent.discovered(session) else {
            return false;
        };
        log::info!(
            target: "agent",
            "session {} runs in Orca pane {} by its process {}; Orca's identity record does not name it",
            session.chars().take(8).collect::<String>(),
            process.pane,
            process.pid
        );
        self.adopted.lock().unwrap().insert(
            session.to_owned(),
            Adopted {
                at: at.clone(),
                process,
                check,
                discovered,
            },
        );
        let controller = Terminal::new(session.to_owned(), at, self.clone());
        agent.attach_native(controller as Arc<dyn Controller>);
        true
    }

    /// The record of a process-bound session, read from now on, that shows
    /// `text` once the CLI takes it.
    fn adopted_receipt(&self, session: &str, text: &str) -> Result<crate::receipt::Receipt, Error> {
        let discovered = self
            .adopted
            .lock()
            .unwrap()
            .get(session)
            .map(|entry| entry.discovered.clone())
            .ok_or_else(|| {
                Error::Unavailable(crate::display!(
                    agent_errors::NOT_SENT_BECAUSE,
                    why = "This session no longer runs in an Orca terminal"
                ))
            })?;
        crate::receipt::Receipt::for_session(&discovered, text).map_err(|e| {
            Error::Unavailable(crate::display!(
                agent_errors::SEND_RECEIPT_UNOBSERVABLE,
                e = e
            ))
        })
    }

    /// Whether `session` is bound through its process under `at`.
    fn adopted_at(&self, at: &Serving, session: &str) -> bool {
        self.adopted
            .lock()
            .unwrap()
            .get(session)
            .is_some_and(|entry| entry.at == *at)
    }

    /// Waits up to `wait` for the conversation's own record to show the
    /// prompt of `operation` (ADR 0011).
    fn recorded(&self, session: &str, operation: &str, wait: Duration) -> bool {
        let Some(receipt) = self
            .prompts
            .lock()
            .unwrap()
            .get(session)
            .filter(|row| row.operation == operation)
            .and_then(|row| row.receipt.clone())
        else {
            return false;
        };
        let deadline = Instant::now() + wait;
        loop {
            {
                let mut receipt = receipt.lock().unwrap();
                if receipt.confirmed() {
                    return true;
                }
                if receipt.invalidated() {
                    return false;
                }
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Read one pending receipt on the existing refresh, even when the
    /// viewer has left. Never issue terminal.send here, including replays.
    fn check_idle_prompt(&self, at: &Serving, found: &HashMap<String, Hosted>) {
        let candidate = {
            let mut prompts = self.prompts.lock().unwrap();
            prompts.iter_mut().find_map(|(id, row)| {
                if !row.entered || row.idle_checks >= MAX_IDLE_CHECKS {
                    return None;
                }
                let host = found.get(id)?;
                let baseline = row.baseline.as_ref()?;
                if host.state != SessionState::Idle || baseline.at != *at || !baseline.matches(host)
                {
                    return None;
                }
                row.idle_checks += 1;
                Some((id.clone(), row.operation.clone()))
            })
        };
        if let Some((session, operation)) = candidate
            && self.consumed(at, &session, &operation, None, IDLE_CHECK_BUDGET)
            && let Err(error) = self.settle_prompt(&session, &operation)
        {
            log::debug!(target: "agent", "Orca idle receipt could not be stored: {error}");
        }
    }

    fn consumed(
        &self,
        at: &Serving,
        session: &str,
        operation: &str,
        result: Option<&Value>,
        budget: Duration,
    ) -> bool {
        let deadline = Instant::now() + budget;
        // A later lookup can have a shorter receipt. Retain proof of
        // Enter only on this operation, for this launch and handle.
        let row = {
            let mut prompts = self.prompts.lock().unwrap();
            let Some(row) = prompts
                .get_mut(session)
                .filter(|r| r.operation == operation)
            else {
                return false;
            };
            let (Some(before), Some(handle)) = (&row.baseline, &row.handle) else {
                return false;
            };
            if before.at != *at {
                return false;
            }
            row.entered |= result.is_some_and(|v| submitted(v, handle, &row.key));
            if !row.entered {
                return false;
            }
            row.clone()
        };
        let (Some(before), Some(handle)) = (row.baseline, row.handle) else {
            return false;
        };
        let Some((link, _)) = self.live(at) else {
            return false;
        };
        let Some(users) = Baseline::users(
            &link,
            &before.orca,
            deadline.saturating_duration_since(Instant::now()),
        ) else {
            log::info!(target: "agent", "Orca Codex receipt lacks complete post-submit history");
            return false;
        };
        let digest: [u8; 32] = Sha256::digest(&row.text).into();
        if users.strip_prefix(before.users.as_slice()) != Some(&[digest][..]) {
            log::info!(target: "agent", "Orca Codex history pending: before={}, after={}, tail_matches={}",
                before.users.len(), users.len(), users.last() == Some(&digest));
            return false;
        }
        let (pane, worktree) = &before.pane;
        let check = |request: Result<Request, Error>| {
            let remaining = deadline.checked_duration_since(Instant::now())?;
            link.call(&Launch(at.process), &request.ok()?, remaining)
                .ok()
        };
        let current = check(Request::terminal_agent_id(pane, worktree));
        let resolved = check(Request::terminal_resolve_pane(pane, worktree));
        current.is_some_and(|v| v["orcaSessionId"].as_str().map(bare) == Some(before.orca.as_str()))
            && resolved.is_some_and(|v| {
                v["terminal"]["connected"] == true && v["terminal"]["handle"] == handle
            })
            && self.live(at).is_some()
            && self
                .hosting
                .lock()
                .unwrap()
                .get(at, session)
                .is_some_and(|hosted| before.matches(hosted))
    }

    /// Asks Orca for the receipt of a prompt this daemon holds. Replay-only:
    /// a key Orca never saw is refused, never typed. `false` is "not
    /// shown", never "not sent".
    pub(super) fn prompt_lookup(
        &self,
        at: &Serving,
        session: &str,
        operation: &str,
    ) -> Result<bool, Error> {
        let row = self
            .prompts
            .lock()
            .unwrap()
            .get(session)
            .filter(|row| row.operation == operation)
            .cloned();
        let Some(row) = row else {
            let prompted = self.prompted.lock().unwrap();
            return Ok(prompted.get(session).is_some_and(|op| op == operation));
        };
        let Some(handle) = &row.handle else {
            return Ok(false);
        };
        if self.recorded(session, operation, Duration::ZERO) {
            self.settle_prompt(session, operation)?;
            return Ok(true);
        }
        // Orca kept no receipt of a prompt it typed as it was: only the
        // conversation's record can confirm it, and nothing is asked of
        // Orca that could type it again.
        if row.receipt.is_some() {
            return Ok(false);
        }
        if row.entered && self.consumed(at, session, operation, None, TIMEOUT) {
            self.settle_prompt(session, operation)?;
            return Ok(true);
        }
        let request = Request::terminal_prompt(handle, &row.text, &row.key, row.wait, true)?;
        match self.operate(at, &request, SEND_TIMEOUT) {
            Ok(result)
                if outcome(&result) == Some(true)
                    || (!row.entered
                        && self.consumed(at, session, operation, Some(&result), TIMEOUT)) =>
            {
                self.settle_prompt(session, operation)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Records a prompt Orca confirmed: the daemon's own record first.
    fn settle_prompt(&self, session: &str, operation: &str) -> Result<(), Error> {
        let confirmation = {
            let prompts = self.prompts.lock().unwrap();
            match prompts.get(session) {
                Some(row) if row.operation == operation => row.confirmation.clone(),
                _ => return Ok(()),
            }
        };
        if let Some(confirm) = confirmation
            && let Err(error) = confirm()
        {
            return Err(Error::UnknownOutcome(crate::display!(
                agent_errors::ORCA_TYPED_RECORD_FAILED,
                error = error
            )));
        }
        let mut prompts = self.prompts.lock().unwrap();
        if prompts
            .get(session)
            .is_some_and(|row| row.operation == operation)
        {
            // A simultaneous lookup may have settled this row and a
            // newer one while the ledger callback was running.
            prompts.remove(session);
            self.prompted
                .lock()
                .unwrap()
                .insert(session.into(), operation.into());
        }
        Ok(())
    }

    fn release_prompt(&self, session: &str, operation: &str) {
        let mut prompts = self.prompts.lock().unwrap();
        if prompts
            .get(session)
            .is_some_and(|row| row.operation == operation)
        {
            prompts.remove(session);
        }
    }

    /// Types `text` into the Orca terminal that runs `session` and submits
    /// it, once. Blocking.
    pub(super) fn prompt(
        &self,
        at: &Serving,
        session: &str,
        operation: Option<String>,
        text: &str,
        confirmation: Option<crate::control_guard::Confirmation>,
    ) -> Result<(), Error> {
        let operation = match operation {
            Some(operation) => operation,
            None => format!("unnamed-{}", fresh_id()?),
        };
        let key = prompt_key(session, &operation);
        self.unreachable.lock().unwrap().remove(session);
        // One unconfirmed prompt per session, taken under the lock.
        loop {
            let held = {
                let mut prompts = self.prompts.lock().unwrap();
                match prompts.get(session) {
                    Some(held) => Some(held.operation.clone()),
                    None => {
                        if self.prompted.lock().unwrap().get(session) == Some(&operation) {
                            return Ok(());
                        }
                        prompts.insert(
                            session.to_owned(),
                            PendingPrompt {
                                operation: operation.clone(),
                                key: key.clone(),
                                handle: None,
                                baseline: None,
                                entered: false,
                                wait: SUBMIT_WAIT,
                                idle_checks: 0,
                                text: text.to_owned(),
                                confirmation: confirmation.clone(),
                                receipt: None,
                            },
                        );
                        None
                    }
                }
            };
            let Some(held) = held else { break };
            if !self.prompt_lookup(at, session, &held)? {
                return Err(Error::Unconfirmed {
                    operation: held,
                    message: crate::display!(
                        agent_errors::PREVIOUS_ORCA_TERMINAL_MESSAGE_UNCONFIRMED
                    ),
                });
            }
            if held == operation {
                return Ok(());
            }
        }
        // The hold is taken. Every way out that typed nothing gives it
        // back; every other keeps it.
        let prepared = self.terminal_of(at, session).and_then(|target| {
            let request = Request::terminal_prompt(&target.handle, text, &key, target.wait, false)?;
            Ok((target, request))
        });
        let (target, request) = match prepared {
            Ok((target, _)) if target.raw && text.contains(['\n', '\r']) => {
                self.release_prompt(session, &operation);
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::NOT_SENT_BECAUSE,
                    why = "Orca does not recognize the CLI in this terminal, so a message of more than one line would be submitted early; send it as one line or from the terminal"
                )));
            }
            Ok(prepared) => prepared,
            Err(error) => {
                self.release_prompt(session, &operation);
                return Err(error);
            }
        };
        let captured = target.baseline.is_some();
        // A session bound through its process has no Orca agent session to
        // read back: its own record confirms the prompt (ADR 0011).
        let receipt = if self.adopted_at(at, session) {
            match self.adopted_receipt(session, text) {
                Ok(receipt) => Some(Arc::new(Mutex::new(receipt))),
                Err(error) => {
                    self.release_prompt(session, &operation);
                    return Err(error);
                }
            }
        } else {
            None
        };
        if let Some(row) = self
            .prompts
            .lock()
            .unwrap()
            .get_mut(session)
            .filter(|row| row.operation == operation)
        {
            row.wait = target.wait;
            row.handle = Some(target.handle.clone());
            row.baseline = target.baseline;
            row.receipt = receipt;
        }
        let answer = target
            .link
            .call(&Launch(at.process), &request, SEND_TIMEOUT);
        match answer {
            Ok(result) => match outcome(&result) {
                Some(true) => self.settle_prompt(session, &operation),
                Some(false) => {
                    self.release_prompt(session, &operation);
                    Err(Error::Unavailable(crate::display!(
                        agent_errors::NOT_SENT_BECAUSE,
                        why = refused(&result)
                    )))
                }
                None if self.consumed(at, session, &operation, Some(&result), TIMEOUT) => {
                    self.settle_prompt(session, &operation)
                }
                None if self.recorded(session, &operation, target.wait) => {
                    self.settle_prompt(session, &operation)
                }
                None => {
                    log::info!(
                        target: "agent",
                        "Orca terminal receipt unresolved: baseline={}, submitted={}",
                        captured, submitted(&result, &target.handle, &key)
                    );
                    Err(Error::UnknownOutcome(crate::display!(
                        agent_errors::ORCA_HAS_NOT_SEEN_AGENT_TERMINAL
                    )))
                }
            },
            Err(CallError::NotSent(why)) => {
                self.release_prompt(session, &operation);
                Err(CallError::NotSent(why).into())
            }
            Err(CallError::Refused(refusal)) if refusal.not_started() => {
                self.release_prompt(session, &operation);
                Err(refusal.into())
            }
            // No answer, an answer that cannot be read, or a refusal that
            // does not say nothing was typed: Orca is asked once for its
            // receipt, and the prompt is never typed again.
            Err(error) => {
                if self.prompt_lookup(at, session, &operation)? {
                    Ok(())
                } else {
                    Err(match error {
                        CallError::Refused(refusal) => refusal.into(),
                        _ => Error::UnknownOutcome(crate::display!(
                            agent_errors::WAITING_ORCA_RECEIPT_MESSAGE_NOT_SENT
                        )),
                    })
                }
            }
        }
    }
}

/// One of Muster's Codex or Claude Code sessions while an Orca terminal
/// runs it, driven through the runtime one Orca launch serves.
pub struct Terminal {
    session: String,
    at: Serving,
    bridge: Arc<Bridge>,
}

impl Terminal {
    fn new(session: String, at: Serving, bridge: Arc<Bridge>) -> Arc<Self> {
        Arc::new(Self {
            session,
            at,
            bridge,
        })
    }
}

#[async_trait]
impl Controller for Terminal {
    fn reports_delivery(&self) -> bool {
        // `rpc::Link::call` marks the attempt before the prompt is written.
        true
    }
    fn orca_terminal(&self) -> bool {
        true
    }
    fn kind(&self) -> ControllerKind {
        ControllerKind::Plugin
    }
    fn session_id(&self) -> String {
        self.session.clone()
    }
    fn state(&self) -> SessionState {
        self.bridge
            .hosting
            .lock()
            .unwrap()
            .get(&self.at, &self.session)
            .map_or(SessionState::Unknown, |hosted| hosted.state)
    }
    fn process_identity(&self) -> ProcessIdentity {
        self.at.process
    }
    /// Ended once no Orca terminal shows the session, or when another
    /// launch or runtime serves Orca: the next refresh detaches or
    /// replaces this controller.
    fn process_state(&self) -> ProcessState {
        let live = match &*self.bridge.status.lock().unwrap() {
            Status::Live(link, _) if self.at.is(link) => true,
            Status::Live(..) => return ProcessState::Ended,
            Status::Gone(process) if *process == self.at.process => return ProcessState::Ended,
            _ => false,
        };
        if self.bridge.adopted_at(&self.at, &self.session) {
            return if live {
                ProcessState::Running
            } else {
                ProcessState::Unknown
            };
        }
        let hosting = self.bridge.hosting.lock().unwrap();
        match hosting.get(&self.at, &self.session) {
            Some(_) if live => ProcessState::Running,
            Some(_) => ProcessState::Unknown,
            None if hosting.at.as_ref() == Some(&self.at) => ProcessState::Ended,
            None => ProcessState::Unknown,
        }
    }
    fn pending(&self) -> Vec<PendingInteraction> {
        Vec::new()
    }

    async fn send(&self, text: &str) -> Result<(), Error> {
        let operation = crate::control_guard::current_operation().filter(|s| !s.is_empty());
        let confirmation = crate::control_guard::current_delivery().and_then(|d| d.confirmation());
        let (bridge, at, session, text) = (
            self.bridge.clone(),
            self.at.clone(),
            self.session.clone(),
            text.to_owned(),
        );
        crate::control_guard::spawn_blocking(move || {
            bridge.prompt(&at, &session, operation, &text, confirmation)
        })
        .await
        .map_err(|e| Error::UnknownOutcome(e.to_string().into()))?
    }

    async fn lookup_send(&self, operation: &str) -> Result<bool, Error> {
        let (bridge, at, session, operation) = (
            self.bridge.clone(),
            self.at.clone(),
            self.session.clone(),
            operation.to_owned(),
        );
        tokio::task::spawn_blocking(move || bridge.prompt_lookup(&at, &session, &operation))
            .await
            .map_err(|e| Error::Unavailable(e.to_string().into()))?
    }

    fn release_unconfirmed(&self, operation: &str) -> Result<(), Error> {
        if self
            .bridge
            .prompt_lookup(&self.at, &self.session, operation)?
        {
            return Err(Error::Conflict(crate::display!(
                agent_errors::ORCA_ALREADY_TYPED_ORIGINAL_MESSAGE
            )));
        }
        let mut prompts = self.bridge.prompts.lock().unwrap();
        match prompts.get(&self.session) {
            Some(row) if row.operation == operation => {
                prompts.remove(&self.session);
                Ok(())
            }
            Some(_) => Err(Error::Conflict(crate::display!(
                agent_errors::ANOTHER_MESSAGE_ORCA_TERMINAL_UNCONFIRMED
            ))),
            None => Ok(()),
        }
    }

    fn confirm_delivered(
        &self,
        operation: &str,
        persist: &crate::control_guard::Confirmation,
    ) -> Result<(), Error> {
        persist()?;
        let mut prompts = self.bridge.prompts.lock().unwrap();
        if prompts
            .get(&self.session)
            .is_some_and(|row| row.operation == operation)
        {
            prompts.remove(&self.session);
            self.bridge
                .prompted
                .lock()
                .unwrap()
                .insert(self.session.clone(), operation.to_owned());
        }
        Ok(())
    }

    async fn respond(&self, _interaction: &str, _option: &str, _answer: &str) -> Result<(), Error> {
        Err(Error::Unavailable(crate::display!(
            agent_errors::SESSION_RUNS_ORCA_TERMINAL_ANSWER_THERE
        )))
    }

    async fn interrupt(&self) -> Result<(), Error> {
        Err(Error::Unavailable(crate::display!(
            agent_errors::SESSION_RUNS_ORCA_TERMINAL_STOP_THERE
        )))
    }

    async fn stop(&self) {}
}

#[cfg(test)]
mod mark_tests {
    use super::*;

    fn hosted(panes: &[(&str, &str)], state: SessionState) -> Hosted {
        Hosted {
            orca: "orca-session-1".into(),
            agent: Agent::Codex,
            panes: panes
                .iter()
                .map(|(pane, worktree)| (pane.to_string(), worktree.to_string()))
                .collect(),
            state,
            title: "codex".into(),
        }
    }

    /// Each session in one pane gets a mark with the agents beside it in
    /// its tab; a session in two panes gets none.
    #[test]
    fn a_read_marks_each_terminal_with_its_tab_neighbours() {
        let at = Serving {
            process: ProcessIdentity { pid: 41, start: 7 },
            runtime: "runtime-1".into(),
        };
        let found: HashMap<String, Hosted> = [
            (
                "alone".to_string(),
                hosted(&[("tab-1:leaf-1", "wt-1")], SessionState::Idle),
            ),
            (
                "left".to_string(),
                hosted(&[("tab-2:leaf-1", "wt-1")], SessionState::Idle),
            ),
            (
                "right".to_string(),
                hosted(&[("tab-2:leaf-2", "wt-1")], SessionState::Running),
            ),
            (
                "twice".to_string(),
                hosted(
                    &[("tab-3:leaf-1", "wt-2"), ("tab-4:leaf-1", "wt-2")],
                    SessionState::Idle,
                ),
            ),
        ]
        .into();
        let marks = marks(&at, &found);
        assert_eq!(marks.len(), 3);
        let alone = &marks["alone"];
        assert_eq!((alone.siblings, alone.worktree.as_str()), (0, "wt-1"));
        assert_eq!(alone.process(), (41, 7));
        assert_eq!(marks["left"].siblings, 1);
        assert_eq!(marks["right"].state, SessionState::Running);
        assert!(!marks.contains_key("twice"));
        assert!(ax_fallback::eligible(marks.get("alone"), Instant::now()).is_ok());
        assert!(ax_fallback::eligible(marks.get("left"), Instant::now()).is_err());
    }

    /// Only a prompt that found the runtime unreachable before dispatch
    /// offers the fallback, once.
    #[test]
    fn the_fallback_is_offered_once_after_an_unreachable_runtime() {
        let home = tempfile::tempdir().unwrap();
        let bridge = Bridge::new(home.path().to_path_buf());
        assert!(bridge.ax_fallback("alone").is_none());
        bridge.note_unreachable("alone");
        // No mark: offered, and refused for want of a place.
        assert!(matches!(bridge.ax_fallback("alone"), Some(Err(_))));
        assert!(bridge.ax_fallback("alone").is_none());
        let at = Serving {
            process: ProcessIdentity { pid: 41, start: 7 },
            runtime: "runtime-1".into(),
        };
        let found: HashMap<String, Hosted> = [(
            "alone".to_string(),
            hosted(&[("tab-1:leaf-1", "wt-1")], SessionState::Idle),
        )]
        .into();
        *bridge.marks.lock().unwrap() = marks(&at, &found);
        bridge.note_unreachable("alone");
        assert!(matches!(bridge.ax_fallback("alone"), Some(Ok(_))));
        // A later prompt clears what an earlier one noted.
        bridge.note_unreachable("alone");
        bridge.unreachable.lock().unwrap().remove("alone");
        assert!(bridge.ax_fallback("alone").is_none());
    }
}
