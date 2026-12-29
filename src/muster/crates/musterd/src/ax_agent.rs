//! The AX agent (ADR 0024): background `muster ax` commands for the local
//! owner, and the settings of the LLM endpoint its addon talks to through
//! musterd's loopback gateway. The rules are `muster_agent::ax_agent`; the
//! platform's `Os` reads and acts. Every request is local-owner only and
//! never forwarded.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use muster_agent::ax_agent::{
    self as rules, Act, Acted, Begin, Config, Handle, Node, Ops, Os, Ref,
};
use muster_agent::display;
use muster_agent::display_text::{Text, k, keyed_with};
use muster_proto::v1::{self, ax_outcome::Status};

use crate::{Daemon, Error};

const CONFIG_KEY: &str = "ax_agent.config";
/// Set once a gateway filled in settings that were never set up, so the
/// app's own fill never comes back after the owner changed them.
const GATEWAY_FILLED_KEY: &str = "ax_agent.gateway_filled";
#[cfg(all(target_os = "macos", not(test)))]
const KEY_SERVICE: &str = "dev.linsheng.musterd.ax-agent";
#[cfg(all(target_os = "macos", not(test)))]
const KEY_ACCOUNT: &str = "api-key";
const MAX_KEY: usize = 4096;
const MAX_OP_ID: usize = 128;
/// How often a write looks again while the owner is using the app.
const QUIET_POLL: Duration = Duration::from_millis(100);

/// What the console allows right now.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Console {
    pub locked: bool,
    pub covered: bool,
    /// A Locked Use transaction holds the console.
    pub busy: bool,
}

impl Console {
    fn check(self) -> Result<(), Error> {
        if self.locked {
            return Err(Error::Unavailable(display!(ax::LOCKED)));
        }
        if self.covered {
            return Err(Error::Unavailable(display!(ax::COVERED)));
        }
        if self.busy {
            return Err(Error::Conflict(display!(ax::CONSOLE_BUSY)));
        }
        Ok(())
    }
}

/// One snapshot musterd keeps, so a write can name an element of it.
struct Captured {
    id: u64,
    bundle: String,
    pid: u32,
    nodes: Vec<Node>,
    secure: Vec<bool>,
    handles: Vec<Handle>,
    /// What made `handles`; no other backend can act on them.
    backend: rules::Backend,
    at: Instant,
    /// The input generation of the app when it was read. No write of the
    /// agent's moves it, a key included (measured in archived ADR 0528), so
    /// a later one is always the owner's.
    generation: u64,
}

/// The AX agent's memory: the latest capture of up to
/// [`rules::CAPTURES`] apps, recent operation outcomes, and the gateway.
pub(crate) struct State {
    captures: Mutex<Vec<Captured>>,
    ops: Mutex<Ops>,
    /// The last capture id. It starts at a random point, so a reference
    /// kept from before musterd restarted names no capture of this run.
    next: AtomicU64,
    /// Held across every settings change and session opening, so a change
    /// read from one state never lands on another and no session opens
    /// with a key or endpoint a concurrent change just replaced.
    #[cfg(target_os = "macos")]
    pub(crate) recovery: crate::ax_recovery::Cooldown,
    pub(super) settings: tokio::sync::Mutex<()>,
    pub(crate) gateway: crate::ax_gateway::Gateway,
}

impl Default for State {
    fn default() -> Self {
        State {
            captures: Mutex::default(),
            ops: Mutex::default(),
            // At most 2^24 − 1: short enough to type, far apart across
            // restarts.
            next: AtomicU64::new(u64::from(rand::random::<u32>() & 0x00ff_ffff)),
            #[cfg(target_os = "macos")]
            recovery: Default::default(),
            settings: tokio::sync::Mutex::new(()),
            gateway: crate::ax_gateway::Gateway::default(),
        }
    }
}

impl State {
    fn keep(&self, captured: Captured) {
        let mut captures = self.captures.lock().unwrap();
        captures.retain(|c| c.bundle != captured.bundle && c.at.elapsed() < rules::CAPTURE_TTL);
        if captures.len() >= rules::CAPTURES {
            captures.remove(0);
        }
        captures.push(captured);
    }

    /// The parts of capture `id` a write needs, if it is still kept.
    fn find(&self, id: u64, index: usize) -> Option<Target> {
        let captures = self.captures.lock().unwrap();
        let captured = captures
            .iter()
            .find(|c| c.id == id && c.at.elapsed() < rules::CAPTURE_TTL)?;
        Some(Target {
            bundle: captured.bundle.clone(),
            pid: captured.pid,
            node: captured.nodes.get(index)?.clone(),
            secure: captured.secure.get(index).copied().unwrap_or(true),
            handle: captured.handles.get(index)?.clone(),
            backend: captured.backend,
            generation: captured.generation,
        })
    }
}

struct Target {
    bundle: String,
    pid: u32,
    node: Node,
    secure: bool,
    handle: Handle,
    backend: rules::Backend,
    generation: u64,
}

/// Why the stored settings cannot be read.
enum Unreadable {
    /// The store failed; the record itself may be fine.
    Store(String),
    /// The record is not in a form this build reads: a later build wrote
    /// it, or it is damaged.
    Form(String),
}

impl Unreadable {
    fn reason(&self) -> Text {
        match self {
            Unreadable::Store(error) => display!(ax::SETTINGS_STORE_FAILED, error = error),
            Unreadable::Form(error) => display!(ax::SETTINGS_UNKNOWN, error = error),
        }
    }

    fn settings(&self) -> v1::ax_agent_status::Settings {
        match self {
            Unreadable::Store(_) => v1::ax_agent_status::Settings::StoreFailed,
            Unreadable::Form(_) => v1::ax_agent_status::Settings::UnknownForm,
        }
    }
}

/// The stored settings, or the defaults when none were ever saved. A
/// store or decode failure is never taken for the defaults: a change built
/// on them would overwrite the stored endpoint and app list, and a session
/// would pair the stored key with the default endpoint.
fn read(daemon: &Daemon) -> Result<Config, Unreadable> {
    match daemon.store().kv_get(CONFIG_KEY) {
        Ok(None) => Ok(Config::default()),
        Ok(Some(bytes)) => {
            serde_json::from_slice(&bytes).map_err(|e| Unreadable::Form(e.to_string()))
        }
        Err(error) => Err(Unreadable::Store(error.to_string())),
    }
}

/// The stored settings, for an action that needs them: settings that
/// cannot be read refuse it before it does anything.
pub(super) fn stored(daemon: &Daemon) -> Result<Config, Error> {
    read(daemon).map_err(|unreadable| {
        Error::Unavailable(keyed_with(
            k::ax::SETTINGS_UNREADABLE,
            &[],
            &[("reason", unreadable.reason())],
        ))
    })
}

/// What a request answers: the settings as stored now and what the request
/// did. Settings that cannot be read are reported in the message, never
/// shown as the defaults; what the request did is done, so the message
/// says that first.
fn answer(daemon: &Daemon, message: Option<Text>) -> v1::AxAgentStatus {
    match read(daemon) {
        Ok(config) => v1::AxAgentStatus {
            gateways: gateways(),
            ..config.status(true, key::exists(), message)
        },
        Err(unreadable) => {
            let reason = unreadable.reason();
            let settings = unreadable.settings() as i32;
            let message = match message {
                Some(done) => keyed_with(
                    k::ax::DONE_SETTINGS_UNREADABLE,
                    &[],
                    &[("done", done), ("reason", reason)],
                ),
                None => reason,
            };
            let (message, message_text) = message.split();
            v1::AxAgentStatus {
                supported: true,
                key_stored: key::exists(),
                message,
                message_text,
                settings,
                ..Default::default()
            }
        }
    }
}

fn save_config(daemon: &Daemon, config: &Config) -> Result<(), Error> {
    let bytes = serde_json::to_vec(config).map_err(|e| Error::Invalid(e.to_string().into()))?;
    daemon.store().kv_set(CONFIG_KEY, &bytes)?;
    Ok(())
}

/// One background AX command of the local owner.
pub async fn ax(daemon: &Arc<Daemon>, r: v1::AxRequest) -> Result<v1::AxReply, Error> {
    let os = |daemon: &Daemon| {
        crate::ax_backend::os(daemon).ok_or_else(|| Error::Unavailable(display!(ax::MACOS_ONLY)))
    };
    let reader = os(daemon)?;
    let act = Act::of(&r)?;
    let Some(act) = act else {
        let console = || Console {
            locked: daemon.platform().locked(),
            covered: daemon.covered(),
            busy: daemon.locked_use.writes.clone().try_read_owned().is_err(),
        };
        return handle(
            &daemon.ax_agent,
            reader,
            &stored(daemon)?,
            &console,
            r,
            None,
        )
        .await;
    };
    // A repeat is answered at once, before it waits for a turn or the
    // console: it never acts, so nothing may refuse it (SECURITY.md I4).
    if let Some(outcome) = repeated(&daemon.ax_agent, &r, &act)? {
        return Ok(v1::AxReply {
            outcome: Some(outcome),
            ..Default::default()
        });
    }
    // A write settles even when its caller goes away, so its op id records
    // the real outcome; it runs in a task of its own with its own OS-work
    // lifetime, like a dispatched send.
    let daemon = daemon.clone();
    let op_id = r.op_id.clone();
    let written = tokio::spawn(async move {
        let work = muster_agent::control_guard::WorkQueue::default();
        work.clone()
            .scope(async move {
                // It waits its turn among desktop tasks and holds off a
                // Locked Use transaction until its last AX call has
                // returned, like every other write to the console (D2.9).
                let turn = daemon.desktop_tasks.enter().await;
                let guard = daemon
                    .locked_use
                    .writes
                    .clone()
                    .try_read_owned()
                    .map_err(|_| Error::Conflict(display!(ax::CONSOLE_BUSY)))?;
                let _held = Held(work, Some(guard));
                // The list and the backend as they are now, after the wait:
                // an app removed meanwhile is not driven, and an element of
                // a backend switched away from is stale.
                let config = stored(&daemon)?;
                let os = os(&daemon)?;
                let console = || Console {
                    locked: daemon.platform().locked(),
                    covered: daemon.covered(),
                    busy: false,
                };
                turn.run(handle(
                    &daemon.ax_agent,
                    os,
                    &config,
                    &console,
                    r,
                    Some(act),
                ))
                .await
            })
            .await
    })
    .await;
    match written {
        Ok(reply) => reply,
        // The task failed with the write in flight or done: say so, never
        // "nothing was done". Its op id keeps the UNKNOWN it began with,
        // so a repeat never acts again.
        Err(error) => {
            log::warn!("AX agent: a write failed in musterd: {error}");
            Ok(v1::AxReply {
                outcome: Some(rules::outcome(
                    Status::Unknown,
                    &op_id,
                    display!(ax::WRITE_FAILED),
                )),
                ..Default::default()
            })
        }
    }
}

/// The Locked Use write guard, released only after the write's last
/// blocking AX call.
struct Held(
    muster_agent::control_guard::WorkQueue,
    Option<tokio::sync::OwnedRwLockReadGuard<()>>,
);

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(guard) = self.1.take() {
            self.0.retain_until_idle(guard);
        }
    }
}

/// [`ax`] after its guards, with the platform and console given: the whole
/// decision, so tests can drive it with a fake `Os`.
pub(crate) async fn handle(
    state: &State,
    os: Arc<dyn Os>,
    config: &Config,
    console: &(dyn Fn() -> Console + Sync),
    r: v1::AxRequest,
    act: Option<Act>,
) -> Result<v1::AxReply, Error> {
    use v1::ax_request::Verb;
    if let Some(act) = act {
        return Ok(v1::AxReply {
            outcome: Some(write(state, os, config, console, &r, act).await?),
            ..Default::default()
        });
    }
    if r.verb == Verb::Apps as i32 {
        return Ok(v1::AxReply {
            apps: apps(os, config).await?,
            ..Default::default()
        });
    }
    console().check()?;
    trusted(&os).await?;
    let bundle = rules::checked_bundle_id(&r.app)?;
    let pid = target(&os, config, &bundle).await?;
    let max = match r.max_nodes as usize {
        0 => rules::DEFAULT_NODES,
        n => n.min(rules::MAX_NODES),
    };
    let reader = os.clone();
    let (generation, capture) = blocking(move || {
        let generation = reader.input_generation(pid);
        // Input is sampled for as long as a write may name this capture,
        // so the generation still tells input to the app from input
        // elsewhere then (archived ADR 0534 D2).
        reader.watch_input(pid, rules::CAPTURE_TTL);
        let capture = reader.capture(pid, max, rules::SNAPSHOT_TIME);
        (generation, capture)
    })
    .await?;
    let capture = capture.map_err(|why| Error::Unavailable(why.into()))?;
    let id = state.next.fetch_add(1, Ordering::Relaxed) + 1;
    let snapshot = v1::AxSnapshot {
        pid,
        bundle_id: bundle.clone(),
        capture: rules::capture_name(id),
        window: rules::project(
            id,
            &[Node {
                title: capture.window.clone(),
                ..Default::default()
            }],
        )[0]
        .title
        .clone(),
        nodes: rules::project(id, &capture.nodes),
        complete: capture.complete,
    };
    log::info!(
        "AX agent: snapshot app={bundle} pid={pid} capture=c{id} backend={} nodes={} complete={}",
        os.backend().name(),
        capture.nodes.len(),
        capture.complete
    );
    state.keep(Captured {
        id,
        bundle,
        pid,
        secure: rules::secure_flags(&capture.nodes),
        nodes: capture.nodes,
        handles: capture.handles,
        backend: os.backend(),
        at: Instant::now(),
        generation,
    });
    Ok(v1::AxReply {
        snapshot: Some(snapshot),
        ..Default::default()
    })
}

/// The running apps, each with whether the agent may drive it.
async fn apps(os: Arc<dyn Os>, config: &Config) -> Result<Vec<v1::AxApp>, Error> {
    let config = config.clone();
    blocking(move || {
        os.apps()
            .into_iter()
            .map(|app| {
                let refused = config
                    .admit(&app.bundle_id)
                    .err()
                    .map(Error::from)
                    .or_else(|| {
                        (!os.signed(app.pid, &rules::requirement(&app.bundle_id))).then(|| {
                            Error::Unavailable(display!(ax::UNSIGNED, app = app.bundle_id))
                        })
                    });
                let (refused, refused_text) = match refused {
                    Some(error) => error_text(error).split(),
                    None => Default::default(),
                };
                v1::AxApp {
                    pid: app.pid,
                    allowed: refused.is_empty(),
                    bundle_id: app.bundle_id,
                    name: app.name,
                    frontmost: app.frontmost,
                    refused,
                    refused_text,
                }
            })
            .collect()
    })
    .await
}

fn error_text(error: Error) -> Text {
    match error {
        Error::NotFound(text)
        | Error::Invalid(text)
        | Error::Unavailable(text)
        | Error::Conflict(text)
        | Error::UnknownOutcome(text) => text,
        other => other.to_string().into(),
    }
}

async fn trusted(os: &Arc<dyn Os>) -> Result<(), Error> {
    let os = os.clone();
    if blocking(move || os.trusted()).await? {
        Ok(())
    } else {
        Err(Error::Unavailable(display!(ax::NO_ACCESSIBILITY)))
    }
}

/// The pid of `bundle`, admitted and validly signed.
async fn target(os: &Arc<dyn Os>, config: &Config, bundle: &str) -> Result<u32, Error> {
    config.admit(bundle)?;
    let os = os.clone();
    let bundle = bundle.to_owned();
    blocking(move || {
        let apps: Vec<_> = os
            .apps()
            .into_iter()
            .filter(|app| app.bundle_id == bundle)
            .collect();
        let app = apps
            .iter()
            .find(|app| app.frontmost)
            .or_else(|| apps.first())
            .ok_or_else(|| Error::NotFound(display!(ax::NOT_RUNNING, app = bundle)))?;
        if !os.signed(app.pid, &rules::requirement(&bundle)) {
            return Err(Error::Unavailable(display!(ax::UNSIGNED, app = bundle)));
        }
        Ok(app.pid)
    })
    .await?
}

fn checked_op_id(op_id: &str) -> Result<String, Error> {
    if op_id.is_empty() {
        return Ok(format!("ax-{}", hex::encode(rand::random::<[u8; 8]>())));
    }
    let valid = op_id.len() <= MAX_OP_ID
        && op_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c));
    if valid {
        Ok(op_id.to_owned())
    } else {
        // i18n: diagnostic detail for a malformed local request
        Err(Error::Invalid("the operation id is not valid".into()))
    }
}

/// The recorded outcome of `r`'s op id, if it was used: the same write is
/// answered with it, marked repeated, and a different one is refused.
fn repeated(state: &State, r: &v1::AxRequest, act: &Act) -> Result<Option<v1::AxOutcome>, Error> {
    if r.op_id.is_empty() {
        return Ok(None);
    }
    let reference = Ref::parse(&r.r#ref)?;
    let op_id = checked_op_id(&r.op_id)?;
    let recorded = state
        .ops
        .lock()
        .unwrap()
        .recorded(&op_id, &act.body(reference));
    match recorded {
        None | Some(Begin::Fresh) => Ok(None),
        Some(Begin::Repeat(outcome)) => Ok(Some(outcome)),
        Some(Begin::Different) => Err(Error::Conflict(display!(ax::OP_REUSED, op = op_id))),
    }
}

/// One write: checked, recorded under its op id, then attempted.
async fn write(
    state: &State,
    os: Arc<dyn Os>,
    config: &Config,
    console: &(dyn Fn() -> Console + Sync),
    r: &v1::AxRequest,
    act: Act,
) -> Result<v1::AxOutcome, Error> {
    // A repeated op id gets its recorded outcome even after the capture
    // was replaced: it never acts twice.
    if let Some(outcome) = repeated(state, r, &act)? {
        return Ok(outcome);
    }
    let reference = Ref::parse(&r.r#ref)?;
    let op_id = checked_op_id(&r.op_id)?;
    console().check()?;
    trusted(&os).await?;
    let app = if r.app.is_empty() {
        "?"
    } else {
        r.app.as_str()
    };
    let stale = || Error::Conflict(display!(ax::STALE_REF, reference = reference, app = app));
    let target_node = state
        .find(reference.capture, reference.index as usize)
        .ok_or_else(stale)?;
    if !r.app.is_empty() && r.app != target_node.bundle {
        return Err(stale());
    }
    if os.backend() != target_node.backend {
        return Err(stale());
    }
    // The list or the app may have changed since the snapshot.
    if target(&os, config, &target_node.bundle).await? != target_node.pid {
        return Err(stale());
    }
    let begun = state
        .ops
        .lock()
        .unwrap()
        .begin(&op_id, &act.body(reference));
    match begun {
        Begin::Fresh => {}
        Begin::Repeat(outcome) => return Ok(outcome),
        Begin::Different => return Err(Error::Conflict(display!(ax::OP_REUSED, op = op_id))),
    }
    let outcome = attempt(&os, console, reference, &op_id, &act, target_node).await;
    state.ops.lock().unwrap().finish(&op_id, &outcome);
    log::info!(
        "AX agent: op={op_id} {} app={} status={} took_foreground={}",
        match &act {
            Act::Press => format!("press {reference}"),
            Act::Focus => format!("focus {reference}"),
            // Never the text itself.
            Act::SetValue(text) => format!("set-value {reference} chars={}", text.chars().count()),
            Act::Key(key) => format!("key {reference} {}", key.name()),
        },
        r.app,
        outcome.status,
        outcome.took_foreground
    );
    Ok(outcome)
}

async fn attempt(
    os: &Arc<dyn Os>,
    console: &(dyn Fn() -> Console + Sync),
    reference: Ref,
    op_id: &str,
    act: &Act,
    target: Target,
) -> v1::AxOutcome {
    let rejected = |text: Text| rules::outcome(Status::Rejected, op_id, text);
    // Local input wins (ADR 0006): wait for the owner to stop using the app.
    let deadline = Instant::now() + rules::QUIET_WAIT;
    loop {
        let reader = os.clone();
        let pid = target.pid;
        let idle = blocking(move || reader.input_idle(pid))
            .await
            .unwrap_or_default();
        if idle >= rules::QUIET_FOR {
            break;
        }
        if Instant::now() >= deadline {
            return rejected(display!(ax::OWNER_BUSY, app = target.bundle));
        }
        tokio::time::sleep(QUIET_POLL).await;
    }
    if let Err(error) = console().check() {
        return rejected(error_text(error));
    }
    let os = os.clone();
    let to_do = act.clone();
    // Set just before the act: a worker that fails after it may have acted.
    let acting = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let started = acting.clone();
    let checked = blocking(move || {
        let act = to_do;
        if os.input_generation(target.pid) != target.generation {
            return Err(display!(ax::OWNER_USED_APP, app = target.bundle));
        }
        let changed = || display!(ax::CHANGED, reference = reference);
        let node = os.read(&target.handle).map_err(|_| changed())?;
        if node.fingerprint() != target.node.fingerprint() {
            return Err(changed());
        }
        act.check(reference, &node, target.secure || node.is_secure())
            .map_err(|error| error_text(error.into()))?;
        if matches!(act, Act::Key(_)) && !os.focused(target.pid, &target.handle) {
            return Err(display!(
                ax::NOT_FOCUSED,
                reference = reference,
                app = target.bundle
            ));
        }
        // The checks above ask the app, which may take seconds to answer; the
        // owner may have started typing into this element meanwhile.
        if os.input_generation(target.pid) != target.generation {
            return Err(display!(ax::OWNER_USED_APP, app = target.bundle));
        }
        let before = os.frontmost();
        started.store(true, std::sync::atomic::Ordering::SeqCst);
        let acted = os.act(target.pid, &target.handle, &act);
        let after = os.frontmost();
        let took_foreground = after == Some(target.pid) && before != Some(target.pid);
        Ok((acted, took_foreground))
    })
    .await;
    let (acted, took_foreground) = match checked {
        Ok(Ok(done)) => done,
        Ok(Err(text)) => return rejected(text),
        Err(_) if acting.load(std::sync::atomic::Ordering::SeqCst) => {
            return rules::outcome(Status::Unknown, op_id, display!(ax::WRITE_FAILED));
        }
        Err(error) => return rejected(error_text(error)),
    };
    let mut outcome = match acted {
        Acted::Applied { value } => {
            let message = match (&act, &value) {
                (Act::SetValue(_), None) => display!(ax::VALUE_UNREAD),
                (Act::SetValue(text), Some(value)) if value != text => {
                    display!(ax::VALUE_DIFFERS)
                }
                _ => display!(ax::APPLIED),
            };
            let mut outcome = rules::outcome(Status::Applied, op_id, message);
            outcome.value_read = value.is_some();
            outcome.value = value.unwrap_or_default();
            outcome
        }
        Acted::NotDone(why) => rejected(display!(ax::REFUSED_BEFORE, why = why)),
        Acted::Unknown(why) => rules::outcome(
            Status::Unknown,
            op_id,
            display!(ax::ACTION_FAILED, why = why),
        ),
    };
    outcome.took_foreground = took_foreground;
    outcome
}

/// AX IPC on a blocking worker, counted in the write's OS work so its turn
/// and guards outlive an uninterruptible call.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Error> {
    muster_agent::control_guard::spawn_blocking(work)
        .await
        .map_err(|e| Error::Unavailable(e.to_string().into()))
}

/// The local owner's settings request: get, save, test, clear the key,
/// change the app list, or open or end a gateway session for the addon.
pub async fn request(
    daemon: &Arc<Daemon>,
    r: v1::AxAgentRequest,
) -> Result<v1::AxAgentStatus, Error> {
    use v1::ax_agent_request::Action;
    let action = Action::try_from(r.action).map_err(|_| {
        // i18n: diagnostic detail for a malformed local request
        Error::Invalid("unknown AX agent action".into())
    })?;
    if daemon.platform().ax_agent().is_none() {
        let (message, message_text) = display!(ax::MACOS_ONLY).split();
        return Ok(v1::AxAgentStatus {
            message,
            message_text,
            ..Default::default()
        });
    }
    // Reads and the endpoint test change nothing; a new session and every
    // change wait for the change before them, and answer with the settings
    // they leave before the next change runs. The test takes the lock only
    // while it reads. Ending a session takes no lock, so a change waiting
    // on a keychain dialog never keeps a run from ending its session.
    Ok(match action {
        Action::Get => answer(daemon, None),
        Action::Test => {
            let message = test(daemon).await?;
            answer(daemon, Some(message))
        }
        Action::EndSession => {
            let message = if daemon.ax_agent.gateway.end(r.session_token.trim()) {
                display!(ax::SESSION_ENDED)
            } else {
                display!(ax::NO_SESSION)
            };
            answer(daemon, Some(message))
        }
        Action::Session => {
            let _settings = daemon.ax_agent.settings.lock().await;
            let session = open_session(daemon).await?;
            v1::AxAgentStatus {
                session: Some(session),
                ..answer(daemon, None)
            }
        }
        // A change runs to its end in a task of its own that holds the lock:
        // when its caller gives up (a keychain dialog nobody answers) the
        // request is dropped, but a keychain call it began still lands, and
        // it must neither land unlocked, after a later change, nor skip the
        // steps that follow it.
        Action::Save
        | Action::ClearKey
        | Action::Allow
        | Action::Remove
        | Action::UseGateway
        | Action::SetRecoveryImages
        | Action::SetAllowlist => {
            let daemon = daemon.clone();
            let change = tokio::spawn(async move {
                let _settings = daemon.ax_agent.settings.lock().await;
                let message = change(&daemon, action, &r).await?;
                Ok::<_, Error>(answer(&daemon, Some(message)))
            });
            change
                .await
                .map_err(|e| Error::Unavailable(e.to_string().into()))??
        }
    })
}

/// One change to the settings, under the settings lock.
async fn change(
    daemon: &Daemon,
    action: v1::ax_agent_request::Action,
    r: &v1::AxAgentRequest,
) -> Result<Text, Error> {
    use v1::ax_agent_request::Action;
    match action {
        Action::Save => save(daemon, r).await,
        Action::UseGateway => use_gateway(daemon, r).await,
        // Sessions end before the key goes, so none keeps using it even if
        // the deletion waits on a keychain dialog.
        Action::ClearKey => {
            daemon.ax_agent.gateway.end_all();
            key_call(key::delete).await?;
            // Settings this build cannot read in any form go too, so the
            // owner can save again: with no key left, the defaults pair no
            // key with an endpoint, and they allow no app. A failing store
            // leaves them as they are.
            if let Err(Unreadable::Form(_)) = read(daemon) {
                save_config(
                    daemon,
                    &Config {
                        allowlist_enabled: Some(true),
                        ..Config::default()
                    },
                )?;
                return Ok(display!(ax::SETTINGS_RESET));
            }
            Ok(display!(ax::KEY_REMOVED))
        }
        Action::SetRecoveryImages => {
            let mut config = stored(daemon)?;
            config.recovery_images = r.recovery_images.ok_or_else(|| {
                // i18n: diagnostic detail for a malformed local request
                Error::Invalid("missing AX image mode".into())
            })?;
            save_config(daemon, &config)?;
            Ok(display!(ax::SAVED))
        }
        Action::SetAllowlist => {
            let mut config = stored(daemon)?;
            let enabled = r
                .allowlist_enabled
                // i18n: diagnostic detail for a malformed local request
                .ok_or_else(|| Error::Invalid("missing AX allowlist mode".into()))?;
            config.allowlist_enabled = Some(enabled);
            save_config(daemon, &config)?;
            Ok(display!(ax::SAVED))
        }
        Action::Allow => {
            save_config(daemon, &stored(daemon)?.allowed(&r.apps)?)?;
            Ok(display!(ax::SAVED))
        }
        Action::Remove => {
            save_config(daemon, &stored(daemon)?.removed(&r.apps)?)?;
            Ok(display!(ax::SAVED))
        }
        // i18n: diagnostic detail for a malformed local request
        _ => Err(Error::Invalid("not a settings change".into())),
    }
}

async fn save(daemon: &Daemon, r: &v1::AxAgentRequest) -> Result<Text, Error> {
    let current = stored(daemon)?;
    let next = current.saved(r)?;
    let new_key = r.api_key.trim().to_owned();
    if !new_key.is_empty()
        && (new_key.len() > MAX_KEY || new_key.chars().any(|c| c.is_control() || c.is_whitespace()))
    {
        return Err(Error::Invalid(display!(daemon_errors::API_KEY_NOT_VALID)));
    }
    // A stored key stays with the endpoint it was saved for.
    if new_key.is_empty() && current.moves_endpoint(&next) && key::exists() {
        return Err(Error::Invalid(display!(ax::KEY_FOR_ENDPOINT)));
    }
    // Sessions carry the endpoint, auth style and key they began with, so
    // they end before anything changes; a new model name leaves running
    // agents alone. Then, when the endpoint moves, the old key goes before
    // the new endpoint is written, and the new key comes last. Wherever
    // this stops (a keychain failure, musterd quitting), no stored state
    // pairs the old key with the new endpoint, and no session outlives the
    // change. A dropped request does not stop it: it runs to its end under
    // the lock (see request()).
    if current.moves_sessions(&next, !new_key.is_empty()) {
        daemon.ax_agent.gateway.end_all();
    }
    // Deleting a key that is not there succeeds, and one that cannot be
    // checked (a locked keychain) must still go, so this asks no question
    // first.
    if current.moves_endpoint(&next) {
        key_call(key::delete).await?;
    }
    save_config(daemon, &next)?;
    if !new_key.is_empty() {
        if let Err(error) = key_call(move || key::set(&new_key)).await {
            // The endpoint and auth style come back. A key deleted above
            // stays deleted: the owner enters it again.
            if let Err(rollback) = save_config(daemon, &current) {
                log::warn!("AX agent: the settings could not be put back: {rollback:?}");
            }
            return Err(error);
        }
    }
    Ok(display!(ax::SAVED))
}

/// Points the endpoint at a gateway running on this Mac (ADR 0024 §5),
/// through SAVE's own steps: the API root and the `x-api-key` style it
/// takes, with [`rules::GATEWAY_KEY`] when the endpoint moves or no key is
/// stored. A key already saved for that gateway stays. The model and the
/// app list stay. With `if_unset`, settings someone set up, or a gateway
/// filled in before, are left as they are.
async fn use_gateway(daemon: &Daemon, r: &v1::AxAgentRequest) -> Result<Text, Error> {
    let name = r.gateway.trim();
    let label = rules::gateway_label(name).ok_or_else(|| {
        // i18n: diagnostic detail for a malformed local request
        Error::Invalid("unknown gateway".into())
    })?;
    let Some(gateway) = gateways().into_iter().find(|gateway| gateway.name == name) else {
        return Err(Error::Unavailable(display!(
            ax::GATEWAY_NOT_RUNNING,
            gateway = label
        )));
    };
    let current = stored(daemon)?;
    if r.if_unset
        && (current.moves_endpoint(&Config::default())
            || key::exists()
            || daemon.store().kv_get(GATEWAY_FILLED_KEY)?.is_some())
    {
        return Ok(Text::default());
    }
    let mut save_request = v1::AxAgentRequest {
        action: v1::ax_agent_request::Action::Save as i32,
        base_url: Some(gateway.base_url.clone()),
        auth: Some(rules::Auth::ApiKey.name().into()),
        ..Default::default()
    };
    if current.moves_endpoint(&current.saved(&save_request)?) || !key::exists() {
        save_request.api_key = rules::GATEWAY_KEY.into();
    }
    save(daemon, &save_request).await?;
    if r.if_unset {
        daemon.store().kv_set(GATEWAY_FILLED_KEY, b"1")?;
    }
    log::info!("AX agent: endpoint set to the local {label} gateway");
    Ok(display!(
        ax::GATEWAY_USED,
        gateway = label,
        url = gateway.base_url
    ))
}

/// The gateways running on this Mac, preferred first.
fn gateways() -> Vec<v1::AxAgentGateway> {
    config_dir().map_or_else(Vec::new, |dir| rules::local_gateways(&dir, alive))
}

/// The owner's `~/.config`, where Magpie writes `gateway.json`.
#[cfg(not(test))]
fn config_dir() -> Option<std::path::PathBuf> {
    std::env::home_dir().map(|home| home.join(".config"))
}

/// The tests' own directory: no test reads the owner's gateways.
#[cfg(test)]
fn config_dir() -> Option<std::path::PathBuf> {
    tests::CONFIG_DIR.with(|dir| dir.borrow().clone())
}

/// Whether process `pid` runs. Another user's process counts too; it is
/// still not this owner's gateway, but its file is in this owner's home.
fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        pid > 0
            && (unsafe { libc::kill(pid, 0) } == 0
                || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// The endpoint test's result; settings that cannot be read refuse it.
async fn test(daemon: &Daemon) -> Result<Text, Error> {
    // The endpoint and the key are read as one pair, between changes; the
    // probe itself waits for no one. A key that needs the owner (a locked
    // keychain, an access dialog) is asked for without the lock, so the
    // dialog holds up no other action; the pair then still holds only if
    // the endpoint and auth style are as they were, else it is read again.
    let (config, key) = {
        let _settings = daemon.ax_agent.settings.lock().await;
        let config = stored(daemon)?;
        let key = key_call(|| key::get(false)).await;
        (config, key)
    };
    let (config, key) = match key {
        Ok(key) => (config, key),
        Err(_) => {
            let asked = match key_call(|| key::get(true)).await {
                Ok(key) => key,
                Err(error) => return Ok(display!(ax::KEY_UNREADABLE, error = error_text(error))),
            };
            let _settings = daemon.ax_agent.settings.lock().await;
            let now = stored(daemon)?;
            if !config.moves_endpoint(&now) && config.auth == now.auth {
                (now, asked)
            } else {
                match key_call(|| key::get(false)).await {
                    Ok(key) => (now, key),
                    Err(error) => {
                        return Ok(display!(ax::KEY_UNREADABLE, error = error_text(error)));
                    }
                }
            }
        }
    };
    if crate::llm::retired(&config.base_url) {
        return Err(Error::Invalid(display!(daemon_errors::GATEWAY_SETTINGS)));
    }
    let endpoint = match config.endpoint() {
        Ok(endpoint) => endpoint,
        Err(error) => return Ok(error_text(error.into())),
    };
    let Some(key) = key else {
        return Ok(display!(ax::NO_KEY));
    };
    Ok(
        match crate::ax_gateway::probe(&endpoint, config.auth, &key).await {
            Ok(status) if (200..300).contains(&status) => display!(ax::TEST_OK, status = status),
            Ok(status) => display!(ax::TEST_FAILED, status = status),
            Err(error) => display!(ax::TEST_UNREACHABLE, error = error),
        },
    )
}

#[cfg(target_os = "macos")]
pub(super) async fn recovery_session(daemon: &Daemon) -> Result<v1::AxAgentSession, Error> {
    let _settings = daemon.ax_agent.settings.lock().await;
    open_session(daemon).await
}

async fn open_session(daemon: &Daemon) -> Result<v1::AxAgentSession, Error> {
    let (model, destination) = match crate::llm::ax(daemon).await? {
        Some(pair) => pair,
        None => crate::ax_gateway::direct(
            {
                let c = stored(daemon)?;
                if crate::llm::retired(&c.base_url) {
                    return Err(Error::Unavailable(display!(
                        daemon_errors::GATEWAY_SETTINGS
                    )));
                }
                c
            },
            key_call(|| key::get(false))
                .await?
                .ok_or_else(|| Error::Unavailable(display!(ax::NO_KEY)))?,
        )?,
    };
    let (base_url, token, expires_unix) = daemon
        .ax_agent
        .gateway
        .open(destination)
        .await
        .map_err(|error| Error::Unavailable(display!(ax::GATEWAY_FAILED, error = error)))?;
    log::info!("AX agent: gateway session opened at {base_url}");
    Ok(v1::AxAgentSession {
        base_url,
        token,
        model,
        expires_unix,
    })
}

async fn key_call<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| Error::Unavailable(e.to_string().into()))?
        .map_err(|e| Error::Unavailable(e.into()))
}

#[cfg(all(target_os = "macos", not(test)))]
mod key {
    use muster_platform::macos::keychain::Secret;

    fn secret() -> Secret {
        Secret::new(
            super::KEY_SERVICE,
            super::KEY_ACCOUNT,
            "Muster AX agent API key",
        )
    }
    pub fn exists() -> bool {
        secret().exists()
    }
    pub fn get(interactive: bool) -> Result<Option<String>, String> {
        secret().get(interactive)
    }
    pub fn set(key: &str) -> Result<(), String> {
        secret().set(key)
    }
    pub fn delete() -> Result<(), String> {
        secret().delete()
    }
}

#[cfg(all(not(target_os = "macos"), not(test)))]
mod key {
    pub fn exists() -> bool {
        false
    }
    pub fn get(_interactive: bool) -> Result<Option<String>, String> {
        Ok(None)
    }
    pub fn set(_key: &str) -> Result<(), String> {
        Err("not supported on this platform".into())
    }
    pub fn delete() -> Result<(), String> {
        Ok(())
    }
}

/// The tests' key, held in memory: no test reaches the owner's keychain.
#[cfg(test)]
mod key {
    use std::sync::Mutex;

    pub static STORED: Mutex<Option<String>> = Mutex::new(None);

    pub fn exists() -> bool {
        STORED.lock().unwrap().is_some()
    }
    pub fn get(_interactive: bool) -> Result<Option<String>, String> {
        Ok(STORED.lock().unwrap().clone())
    }
    pub fn set(key: &str) -> Result<(), String> {
        *STORED.lock().unwrap() = Some(key.to_owned());
        Ok(())
    }
    pub fn delete() -> Result<(), String> {
        *STORED.lock().unwrap() = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_agent::ax_agent::{Capture, RunningApp};
    use muster_agent::native_key::Key;
    use std::sync::atomic::AtomicBool;

    const APP: &str = "com.example.notes";

    /// A pretend Mac: one listed app with a window of three elements.
    struct FakeOs {
        signed: AtomicBool,
        generation: AtomicU64,
        idle: Mutex<Duration>,
        nodes: Mutex<Vec<Node>>,
        focused: AtomicBool,
        acted: Mutex<Vec<Act>>,
        result: Mutex<Acted>,
        take_foreground: AtomicBool,
        front: Mutex<Option<u32>>,
        watched: Mutex<Vec<(u32, Duration)>>,
        captured: Mutex<Vec<u32>>,
        backend: Mutex<rules::Backend>,
        /// The owner types while the app answers a read, or a write.
        typed_in_read: AtomicBool,
        typed_in_act: AtomicBool,
    }

    impl Default for FakeOs {
        fn default() -> Self {
            let button = Node {
                depth: 1,
                role: "AXButton".into(),
                title: "Save".into(),
                enabled: true,
                actions: vec!["AXPress".into()],
                ..Default::default()
            };
            let field = Node {
                depth: 1,
                role: "AXTextField".into(),
                identifier: "name".into(),
                enabled: true,
                value_settable: true,
                ..Default::default()
            };
            let secret = Node {
                depth: 1,
                role: "AXTextField".into(),
                subrole: "AXSecureTextField".into(),
                enabled: true,
                value_settable: true,
                ..Default::default()
            };
            FakeOs {
                signed: AtomicBool::new(true),
                generation: AtomicU64::new(7),
                idle: Mutex::new(Duration::from_secs(10)),
                nodes: Mutex::new(vec![
                    Node {
                        role: "AXWindow".into(),
                        enabled: true,
                        ..Default::default()
                    },
                    button,
                    field,
                    secret,
                ]),
                focused: AtomicBool::new(true),
                acted: Mutex::new(Vec::new()),
                result: Mutex::new(Acted::Applied { value: None }),
                take_foreground: AtomicBool::new(false),
                front: Mutex::new(Some(1)),
                watched: Mutex::default(),
                captured: Mutex::default(),
                backend: Mutex::new(rules::Backend::Cua),
                typed_in_read: AtomicBool::new(false),
                typed_in_act: AtomicBool::new(false),
            }
        }
    }

    impl Os for FakeOs {
        fn backend(&self) -> rules::Backend {
            *self.backend.lock().unwrap()
        }
        fn apps(&self) -> Vec<RunningApp> {
            vec![
                RunningApp {
                    pid: 42,
                    bundle_id: APP.into(),
                    name: "Notes".into(),
                    frontmost: false,
                },
                RunningApp {
                    pid: 43,
                    bundle_id: "com.apple.Terminal".into(),
                    name: "Terminal".into(),
                    frontmost: true,
                },
                RunningApp {
                    pid: 44,
                    bundle_id: "com.example.other".into(),
                    name: "Other".into(),
                    frontmost: false,
                },
            ]
        }
        fn signed(&self, _pid: u32, requirement: &str) -> bool {
            assert!(requirement.contains("anchor apple generic"));
            self.signed.load(Ordering::SeqCst)
        }
        fn trusted(&self) -> bool {
            true
        }
        fn capture(&self, pid: u32, max: usize, _budget: Duration) -> Result<Capture, String> {
            self.captured.lock().unwrap().push(pid);
            let nodes: Vec<Node> = self
                .nodes
                .lock()
                .unwrap()
                .iter()
                .take(max)
                .cloned()
                .collect();
            let handles = (0..nodes.len()).map(|i| Arc::new(i) as Handle).collect();
            Ok(Capture {
                window: "Untitled".into(),
                complete: nodes.len() == self.nodes.lock().unwrap().len(),
                nodes,
                handles,
            })
        }
        fn read(&self, element: &Handle) -> Result<Node, String> {
            if self.typed_in_read.load(Ordering::SeqCst) {
                self.generation.fetch_add(1, Ordering::SeqCst);
            }
            let index = *element.downcast_ref::<usize>().unwrap();
            self.nodes
                .lock()
                .unwrap()
                .get(index)
                .cloned()
                .ok_or_else(|| "gone".into())
        }
        fn focused(&self, _pid: u32, _element: &Handle) -> bool {
            self.focused.load(Ordering::SeqCst)
        }
        fn act(&self, pid: u32, _element: &Handle, act: &Act) -> Acted {
            self.acted.lock().unwrap().push(act.clone());
            if self.typed_in_act.load(Ordering::SeqCst) {
                self.generation.fetch_add(1, Ordering::SeqCst);
            }
            if self.take_foreground.load(Ordering::SeqCst) {
                *self.front.lock().unwrap() = Some(pid);
            }
            self.result.lock().unwrap().clone()
        }
        fn input_generation(&self, _pid: u32) -> u64 {
            self.generation.load(Ordering::SeqCst)
        }
        fn input_idle(&self, _pid: u32) -> Duration {
            *self.idle.lock().unwrap()
        }
        fn watch_input(&self, pid: u32, period: Duration) {
            self.watched.lock().unwrap().push((pid, period));
        }
        fn frontmost(&self) -> Option<u32> {
            *self.front.lock().unwrap()
        }
    }

    /// A state whose captures count from c1.
    fn fresh() -> State {
        State {
            next: AtomicU64::new(0),
            ..State::default()
        }
    }

    fn listed() -> Config {
        Config {
            apps: vec![APP.into(), "com.apple.Terminal".into()],
            ..Default::default()
        }
    }

    fn open() -> Console {
        Console::default()
    }

    fn request(verb: v1::ax_request::Verb) -> v1::AxRequest {
        v1::AxRequest {
            verb: verb as i32,
            app: APP.into(),
            ..Default::default()
        }
    }

    async fn run(
        state: &State,
        os: &Arc<FakeOs>,
        r: v1::AxRequest,
        console: Console,
    ) -> Result<v1::AxReply, Error> {
        let act = Act::of(&r)?;
        handle(state, os.clone(), &listed(), &move || console, r, act).await
    }

    async fn snapshot(state: &State, os: &Arc<FakeOs>) -> v1::AxSnapshot {
        run(state, os, request(v1::ax_request::Verb::Snapshot), open())
            .await
            .unwrap()
            .snapshot
            .unwrap()
    }

    fn write(verb: v1::ax_request::Verb, reference: &str, op: &str) -> v1::AxRequest {
        v1::AxRequest {
            r#ref: reference.into(),
            op_id: op.into(),
            ..request(verb)
        }
    }

    fn status(reply: &v1::AxReply) -> Status {
        status_of(reply.outcome.as_ref().unwrap())
    }

    fn status_of(outcome: &v1::AxOutcome) -> Status {
        Status::try_from(outcome.status).unwrap()
    }

    #[tokio::test]
    async fn apps_say_which_the_agent_may_drive() {
        let state = fresh();
        let os = Arc::new(FakeOs::default());
        let apps = run(&state, &os, request(v1::ax_request::Verb::Apps), open())
            .await
            .unwrap()
            .apps;
        assert!(apps[0].allowed && apps[0].refused.is_empty());
        // Listed by the owner, still denied.
        assert!(!apps[1].allowed && !apps[1].refused.is_empty());
        os.signed.store(false, Ordering::SeqCst);
        let apps = run(&state, &os, request(v1::ax_request::Verb::Apps), open())
            .await
            .unwrap()
            .apps;
        assert!(!apps[0].allowed);
    }

    #[tokio::test]
    async fn a_snapshot_withholds_secure_values_and_names_its_capture() {
        let state = fresh();
        let os = Arc::new(FakeOs::default());
        os.nodes.lock().unwrap()[3].value = "hunter2".into();
        let snap = snapshot(&state, &os).await;
        assert_eq!(snap.capture, "c1");
        assert_eq!(snap.window, "Untitled");
        assert_eq!(snap.nodes[1].r#ref, "c1.1");
        assert!(snap.nodes[3].secure && snap.nodes[3].value.is_empty());
        assert!(snap.complete);
        let again = snapshot(&state, &os).await;
        assert_eq!(again.capture, "c2");
        // Input to the app is told apart for as long as a write may name
        // the capture.
        assert_eq!(
            *os.watched.lock().unwrap(),
            vec![
                (snap.pid, rules::CAPTURE_TTL),
                (snap.pid, rules::CAPTURE_TTL)
            ]
        );
    }

    #[test]
    fn capture_ids_start_somewhere_new_each_run() {
        let (one, two) = (State::default(), State::default());
        let (one, two) = (
            one.next.load(Ordering::Relaxed),
            two.next.load(Ordering::Relaxed),
        );
        assert!(one < 1 << 24 && two < 1 << 24);
        // A 1 in 2^24 chance of a false failure.
        assert_ne!(one, two);
    }

    #[tokio::test]
    async fn nothing_runs_while_locked_covered_or_under_locked_use() {
        let state = fresh();
        let os = Arc::new(FakeOs::default());
        for console in [
            Console {
                locked: true,
                ..open()
            },
            Console {
                covered: true,
                ..open()
            },
            Console {
                busy: true,
                ..open()
            },
        ] {
            assert!(
                run(
                    &state,
                    &os,
                    request(v1::ax_request::Verb::Snapshot),
                    console
                )
                .await
                .is_err()
            );
        }
        snapshot(&state, &os).await;
        let locked = Console {
            locked: true,
            ..open()
        };
        assert!(
            run(
                &state,
                &os,
                write(v1::ax_request::Verb::Press, "c1.1", "p"),
                locked
            )
            .await
            .is_err()
        );
        assert!(os.acted.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn unlisted_denied_or_unsigned_apps_are_never_read() {
        let state = fresh();
        let os = Arc::new(FakeOs::default());
        // Running and signed, so only the list and the deny list stop
        // them: on the list but denied, and not on the list.
        let refusal = |reply: Result<v1::AxReply, Error>| match reply {
            Err(Error::Unavailable(text)) => text.split().0,
            other => panic!("not refused: {other:?}"),
        };
        for (app, expected) in [
            (
                "com.apple.Terminal",
                display!(ax::DENIED, app = "com.apple.Terminal"),
            ),
            (
                "com.example.other",
                display!(ax::NOT_LISTED, app = "com.example.other"),
            ),
        ] {
            let snapshot = v1::AxRequest {
                app: app.into(),
                ..request(v1::ax_request::Verb::Snapshot)
            };
            assert_eq!(
                refusal(run(&state, &os, snapshot, open()).await),
                expected.split().0
            );
        }
        os.signed.store(false, Ordering::SeqCst);
        assert_eq!(
            refusal(run(&state, &os, request(v1::ax_request::Verb::Snapshot), open()).await),
            display!(ax::UNSIGNED, app = APP).split().0
        );
        assert!(os.captured.lock().unwrap().is_empty(), "nothing was read");
    }

    #[tokio::test]
    async fn locked_use_waits_for_a_writes_last_ax_call() {
        let writes = Arc::new(tokio::sync::RwLock::new(()));
        let work = muster_agent::control_guard::WorkQueue::default();
        let (finish, wait) = std::sync::mpsc::channel::<()>();
        let worker = tokio::spawn(work.clone().scope(blocking(move || wait.recv().unwrap())));
        while work.is_idle() {
            tokio::task::yield_now().await;
        }
        // The write's task is over; its AX call is not.
        drop(Held(work, Some(writes.clone().try_read_owned().unwrap())));
        assert!(writes.clone().try_write_owned().is_err());
        finish.send(()).unwrap();
        worker.await.unwrap().unwrap();
        assert!(writes.try_write_owned().is_ok());
    }

    #[tokio::test]
    async fn a_press_acts_once_per_op_id() {
        let state = fresh();
        let os = Arc::new(FakeOs::default());
        snapshot(&state, &os).await;
        let press = || write(v1::ax_request::Verb::Press, "c1.1", "op-1");
        let first = run(&state, &os, press(), open()).await.unwrap();
        assert_eq!(status(&first), Status::Applied);
        let again = run(&state, &os, press(), open()).await.unwrap();
        assert_eq!(status(&again), Status::Applied);
        assert!(again.outcome.unwrap().repeated);
        // A newer capture replaced c1 and the screen locked: the retry
        // still gets the recorded outcome instead of a refusal.
        snapshot(&state, &os).await;
        let locked = Console {
            locked: true,
            ..Console::default()
        };
        let late = run(&state, &os, press(), locked).await.unwrap();
        assert_eq!(status(&late), Status::Applied);
        assert!(late.outcome.unwrap().repeated);
        assert_eq!(os.acted.lock().unwrap().len(), 1);
        let other = write(v1::ax_request::Verb::Focus, "c1.1", "op-1");
        assert!(matches!(
            run(&state, &os, other.clone(), open()).await,
            Err(Error::Conflict(_))
        ));
        // What `ax` answers before it waits for a turn or the Locked Use
        // guard: the recorded outcome, or the refusal, and nothing for a
        // new op id or none.
        let repeat = repeated(&state, &press(), &Act::Press).unwrap().unwrap();
        assert!(repeat.repeated && status_of(&repeat) == Status::Applied);
        assert!(matches!(
            repeated(&state, &other, &Act::Focus),
            Err(Error::Conflict(_))
        ));
        let new = write(v1::ax_request::Verb::Press, "c1.1", "op-2");
        assert!(repeated(&state, &new, &Act::Press).unwrap().is_none());
        let unnamed = write(v1::ax_request::Verb::Press, "c1.1", "");
        assert!(repeated(&state, &unnamed, &Act::Press).unwrap().is_none());
    }

    #[tokio::test]
    async fn the_owners_input_since_the_snapshot_stops_a_write() {
        let state = fresh();
        let os = Arc::new(FakeOs::default());
        snapshot(&state, &os).await;
        os.generation.store(8, Ordering::SeqCst);
        let reply = run(
            &state,
            &os,
            write(v1::ax_request::Verb::Press, "c1.1", "a"),
            open(),
        )
        .await
        .unwrap();
        assert_eq!(status(&reply), Status::Rejected);
        assert!(os.acted.lock().unwrap().is_empty());
    }

    /// The app may take seconds to answer the checks before a write.
    #[tokio::test]
    async fn the_owners_input_during_the_checks_stops_the_write() {
        let state = fresh();
        let os = Arc::new(FakeOs::default());
        snapshot(&state, &os).await;
        os.typed_in_read.store(true, Ordering::SeqCst);
        let press = write(v1::ax_request::Verb::Press, "c1.1", "a");
        let reply = run(&state, &os, press, open()).await.unwrap();
        assert_eq!(status(&reply), Status::Rejected);
        assert!(os.acted.lock().unwrap().is_empty());
    }

    /// A write's own time, in which its value settles, hides no input of
    /// the owner's.
    #[tokio::test]
    async fn the_owners_input_during_a_write_stops_the_next_one() {
        for verb in [v1::ax_request::Verb::Press, v1::ax_request::Verb::Key] {
            let state = fresh();
            let os = Arc::new(FakeOs::default());
            snapshot(&state, &os).await;
            os.typed_in_act.store(true, Ordering::SeqCst);
            let mut first = write(verb, "c1.2", "a");
            if verb == v1::ax_request::Verb::Key {
                first.key = "tab".into();
            } else {
                first.r#ref = "c1.1".into();
            }
            let reply = run(&state, &os, first, open()).await.unwrap();
            assert_eq!(status(&reply), Status::Applied);
            let second = write(v1::ax_request::Verb::Press, "c1.1", "b");
            let reply = run(&state, &os, second, open()).await.unwrap();
            assert_eq!(status(&reply), Status::Rejected, "{verb:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_write_waits_for_the_owner_and_gives_up() {
        let state = fresh();
        let os = Arc::new(FakeOs::default());
        snapshot(&state, &os).await;
        *os.idle.lock().unwrap() = Duration::ZERO;
        let reply = run(
            &state,
            &os,
            write(v1::ax_request::Verb::Press, "c1.1", "a"),
            open(),
        )
        .await
        .unwrap();
        assert_eq!(status(&reply), Status::Rejected);
        assert!(os.acted.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_changed_element_or_a_stale_capture_is_refused() {
        let state = fresh();
        let os = Arc::new(FakeOs::default());
        snapshot(&state, &os).await;
        os.nodes.lock().unwrap()[1].title = "Delete".into();
        let reply = run(
            &state,
            &os,
            write(v1::ax_request::Verb::Press, "c1.1", "a"),
            open(),
        )
        .await
        .unwrap();
        assert_eq!(status(&reply), Status::Rejected);
        snapshot(&state, &os).await;
        // c1 was replaced by c2.
        assert!(
            run(
                &state,
                &os,
                write(v1::ax_request::Verb::Press, "c1.1", "b"),
                open()
            )
            .await
            .is_err()
        );
        assert!(
            run(
                &state,
                &os,
                write(v1::ax_request::Verb::Press, "c2.99", "c"),
                open()
            )
            .await
            .is_err()
        );
        assert!(os.acted.lock().unwrap().is_empty());
    }

    /// After a switch an element of the other backend is stale, not acted
    /// on, and its op id is not spent.
    #[tokio::test]
    async fn an_element_of_another_backend_is_stale() {
        let state = fresh();
        let os = Arc::new(FakeOs::default());
        snapshot(&state, &os).await;
        *os.backend.lock().unwrap() = rules::Backend::Native;
        let press = || write(v1::ax_request::Verb::Press, "c1.1", "a");
        let refused = run(&state, &os, press(), open()).await;
        assert!(matches!(refused, Err(Error::Conflict(_))));
        assert!(os.acted.lock().unwrap().is_empty());
        *os.backend.lock().unwrap() = rules::Backend::Cua;
        let reply = run(&state, &os, press(), open()).await.unwrap();
        assert_eq!(status(&reply), Status::Applied);
        // The outcome of a write already made is answered after a switch.
        *os.backend.lock().unwrap() = rules::Backend::Native;
        let again = run(&state, &os, press(), open()).await.unwrap();
        assert!(again.outcome.unwrap().repeated);
        assert_eq!(os.acted.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn secure_text_is_never_written_or_keyed() {
        let state = fresh();
        let os = Arc::new(FakeOs::default());
        snapshot(&state, &os).await;
        let set = v1::AxRequest {
            text: "x".into(),
            ..write(v1::ax_request::Verb::SetValue, "c1.3", "a")
        };
        assert_eq!(
            status(&run(&state, &os, set, open()).await.unwrap()),
            Status::Rejected
        );
        let key = v1::AxRequest {
            key: "return".into(),
            ..write(v1::ax_request::Verb::Key, "c1.3", "b")
        };
        assert_eq!(
            status(&run(&state, &os, key, open()).await.unwrap()),
            Status::Rejected
        );
        assert!(os.acted.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn set_value_reports_what_reads_back_and_keys_need_focus() {
        let state = fresh();
        let os = Arc::new(FakeOs::default());
        snapshot(&state, &os).await;
        *os.result.lock().unwrap() = Acted::Applied {
            value: Some("Ada".into()),
        };
        let set = v1::AxRequest {
            text: "Ada".into(),
            ..write(v1::ax_request::Verb::SetValue, "c1.2", "a")
        };
        let reply = run(&state, &os, set.clone(), open()).await.unwrap();
        let outcome = reply.outcome.unwrap();
        assert_eq!(outcome.value, "Ada");
        assert!(outcome.value_read);
        assert_eq!(outcome.message, "done");
        // Written, but what the field holds now is not known.
        *os.result.lock().unwrap() = Acted::Applied { value: None };
        let unread = v1::AxRequest {
            op_id: "a2".into(),
            ..set.clone()
        };
        let outcome = run(&state, &os, unread, open())
            .await
            .unwrap()
            .outcome
            .unwrap();
        assert_eq!(status_of(&outcome), Status::Applied);
        assert!(!outcome.value_read && outcome.value.is_empty());
        assert_eq!(outcome.message, "written; the value could not be read back");
        *os.result.lock().unwrap() = Acted::Applied {
            value: Some("Ad".into()),
        };
        let short = v1::AxRequest {
            op_id: "a3".into(),
            ..set
        };
        let outcome = run(&state, &os, short, open())
            .await
            .unwrap()
            .outcome
            .unwrap();
        assert!(outcome.value_read);
        assert_eq!(
            outcome.message,
            "the value read back differs from the text written"
        );
        os.focused.store(false, Ordering::SeqCst);
        let key = v1::AxRequest {
            key: "tab".into(),
            ..write(v1::ax_request::Verb::Key, "c1.2", "b")
        };
        assert_eq!(
            status(&run(&state, &os, key, open()).await.unwrap()),
            Status::Rejected
        );
        os.focused.store(true, Ordering::SeqCst);
        let key = v1::AxRequest {
            key: "tab".into(),
            ..write(v1::ax_request::Verb::Key, "c1.2", "c")
        };
        run(&state, &os, key, open()).await.unwrap();
        assert_eq!(os.acted.lock().unwrap().last(), Some(&Act::Key(Key::Tab)));
    }

    #[tokio::test]
    async fn an_ambiguous_result_is_unknown_and_never_repeated() {
        let state = fresh();
        let os = Arc::new(FakeOs::default());
        snapshot(&state, &os).await;
        *os.result.lock().unwrap() = Acted::Unknown("Accessibility error -25204".into());
        os.take_foreground.store(true, Ordering::SeqCst);
        let press = || write(v1::ax_request::Verb::Press, "c1.1", "u");
        let reply = run(&state, &os, press(), open()).await.unwrap();
        let outcome = reply.outcome.unwrap();
        assert_eq!(outcome.status, Status::Unknown as i32);
        assert!(outcome.took_foreground);
        let again = run(&state, &os, press(), open()).await.unwrap();
        assert_eq!(status(&again), Status::Unknown);
        assert_eq!(os.acted.lock().unwrap().len(), 1);
    }

    #[test]
    fn op_ids_are_plain_and_bounded() {
        assert!(checked_op_id("4f1c-aa_b.c:d").is_ok());
        assert!(checked_op_id("has space").is_err());
        assert!(checked_op_id(&"x".repeat(MAX_OP_ID + 1)).is_err());
        assert!(checked_op_id("").unwrap().starts_with("ax-"));
    }

    /// A platform whose AX agent is the pretend Mac.
    struct AxPlatform(Arc<FakeOs>);

    impl crate::Platform for AxPlatform {
        fn ax_agent(&self) -> Option<Arc<dyn Os>> {
            Some(self.0.clone())
        }
    }

    /// The tests that use the key take turns: there is one in-memory key.
    static KEY_TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    async fn daemon(dir: &std::path::Path) -> Arc<Daemon> {
        let mut config = crate::DaemonConfig::new(dir);
        config.listen = false;
        config.agent = None;
        config.cloud = false;
        config.bind = "127.0.0.1:0".parse().unwrap();
        let platform = AxPlatform(Arc::new(FakeOs::default()));
        Daemon::start_with(config, Arc::new(platform), None)
            .await
            .unwrap()
    }

    fn settings(action: v1::ax_agent_request::Action) -> v1::AxAgentRequest {
        v1::AxAgentRequest {
            action: action as i32,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn settings_that_cannot_be_read_are_never_taken_for_the_defaults() {
        use v1::ax_agent_request::Action;
        use v1::ax_agent_status::Settings;
        let _turn = KEY_TESTS.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path()).await;
        let url = "https://gateway.example.com/anthropic";
        let saved = request_for_test(
            &daemon,
            v1::AxAgentRequest {
                base_url: Some(url.into()),
                api_key: "key-1".into(),
                apps: vec![APP.into()],
                ..settings(Action::Save)
            },
        )
        .await
        .unwrap();
        assert_eq!((saved.base_url.as_str(), saved.key_stored), (url, true));
        assert_eq!(saved.settings(), Settings::Readable);
        let allowed = request_for_test(
            &daemon,
            v1::AxAgentRequest {
                apps: vec![APP.into()],
                ..settings(Action::Allow)
            },
        )
        .await
        .unwrap();
        assert_eq!(allowed.apps, [APP]);
        assert_eq!(allowed.allowlist_enabled, Some(false));
        assert_eq!(allowed.recovery_images, Some(false));
        for enabled in [true, false] {
            let status = request_for_test(
                &daemon,
                v1::AxAgentRequest {
                    recovery_images: Some(enabled),
                    ..settings(Action::SetRecoveryImages)
                },
            )
            .await
            .unwrap();
            assert_eq!(status.recovery_images, Some(enabled));
            assert_eq!(status.apps, [APP]);
            assert_eq!(status.allowlist_enabled, Some(false));
        }
        for enabled in [true, false] {
            let status = request_for_test(
                &daemon,
                v1::AxAgentRequest {
                    allowlist_enabled: Some(enabled),
                    ..settings(Action::SetAllowlist)
                },
            )
            .await
            .unwrap();
            assert_eq!(status.allowlist_enabled, Some(enabled));
            assert_eq!(status.apps, [APP]);
            assert!(status.key_stored);
        }

        daemon.store().kv_set(CONFIG_KEY, b"{not json").unwrap();
        // Reading them says so, and shows no settings in their place.
        let get = request_for_test(&daemon, settings(Action::Get))
            .await
            .unwrap();
        assert!(get.supported && get.key_stored, "{get:?}");
        assert!(get.base_url.is_empty() && get.apps.is_empty(), "{get:?}");
        assert_eq!(get.settings(), Settings::UnknownForm);
        assert!(get.message.contains("cannot read"), "{}", get.message);
        // Every action that needs them is refused before it does anything.
        for action in [
            Action::Session,
            Action::Save,
            Action::Allow,
            Action::Remove,
            Action::Test,
        ] {
            let request = v1::AxAgentRequest {
                model: Some("m".into()),
                api_key: "key-2".into(),
                apps: vec!["com.example.other".into()],
                ..settings(action)
            };
            match request_for_test(&daemon, request).await {
                Err(Error::Unavailable(text)) => {
                    assert!(text.contains("nothing was changed"), "{action:?}: {text}")
                }
                other => panic!("{action:?}: {other:?}"),
            }
        }
        assert_eq!(
            daemon.store().kv_get(CONFIG_KEY).unwrap().as_deref(),
            Some(&b"{not json"[..])
        );
        assert_eq!(key::get(false).unwrap().as_deref(), Some("key-1"));
        // An action that needs no settings is done, and says so.
        let ended = request_for_test(
            &daemon,
            v1::AxAgentRequest {
                session_token: "no-such-session".into(),
                ..settings(Action::EndSession)
            },
        )
        .await
        .unwrap();
        let no_session = display!(ax::NO_SESSION);
        assert!(
            ended.message.starts_with(no_session.as_str()),
            "{}",
            ended.message
        );
        assert!(ended.message.contains("cannot read"), "{}", ended.message);
        // Resetting them deletes the key, and they can be saved again.
        let cleared = request_for_test(&daemon, settings(Action::ClearKey))
            .await
            .unwrap();
        assert_eq!(cleared.message, display!(ax::SETTINGS_RESET).as_str());
        assert_eq!(cleared.settings(), Settings::Readable);
        assert!(
            !cleared.key_stored && cleared.apps.is_empty(),
            "{cleared:?}"
        );
        assert_eq!(key::get(false).unwrap(), None);
        assert!(stored(&daemon).unwrap().restricted());
        assert_eq!(cleared.allowlist_enabled, Some(true));
        let again = request_for_test(
            &daemon,
            v1::AxAgentRequest {
                model: Some("m2".into()),
                ..settings(Action::Save)
            },
        )
        .await
        .unwrap();
        assert_eq!(
            (again.model.as_str(), again.message.as_str()),
            ("m2", "Saved")
        );
    }

    #[tokio::test]
    async fn deleting_the_key_keeps_settings_that_can_be_read() {
        use v1::ax_agent_request::Action;
        let _turn = KEY_TESTS.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path()).await;
        key::set("key-1").unwrap();
        let model = v1::AxAgentRequest {
            model: Some("m1".into()),
            ..settings(Action::Save)
        };
        request_for_test(&daemon, model).await.unwrap();
        let cleared = request_for_test(&daemon, settings(Action::ClearKey))
            .await
            .unwrap();
        assert_eq!(cleared.message, display!(ax::KEY_REMOVED).as_str());
        assert_eq!((cleared.model.as_str(), cleared.key_stored), ("m1", false));
    }

    // Each change answers with the settings it left, not with those of a
    // change that ran after it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_change_answers_with_what_it_saved() {
        use v1::ax_agent_request::Action;
        let _turn = KEY_TESTS.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path()).await;
        for round in 0..40 {
            let saves = (0..4).map(|i| {
                let daemon = daemon.clone();
                let model = format!("m{round}-{i}");
                tokio::spawn(async move {
                    let request = v1::AxAgentRequest {
                        model: Some(model.clone()),
                        ..settings(Action::Save)
                    };
                    (
                        model,
                        request_for_test(&daemon, request).await.unwrap().model,
                    )
                })
            });
            for save in futures_util::future::join_all(saves).await {
                let (sent, answered) = save.unwrap();
                assert_eq!(sent, answered);
            }
        }
    }

    thread_local! {
        /// The `~/.config` of a test on this thread; none for every other
        /// test. A single-threaded test's spawned changes run here too.
        pub(super) static CONFIG_DIR: std::cell::RefCell<Option<std::path::PathBuf>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Only a Mac runs the AX agent, so only there are gateways looked for.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_running_gateway_fills_in_settings_never_set_up_once() {
        use v1::ax_agent_request::Action;
        let _turn = KEY_TESTS.lock().await;
        key::delete().unwrap();
        let config = tempfile::tempdir().unwrap();
        std::fs::create_dir(config.path().join("magpie")).unwrap();
        std::fs::write(
            config.path().join("magpie/gateway.json"),
            format!(r#"{{"addr":"0.0.0.0:4000","pid":{}}}"#, std::process::id()),
        )
        .unwrap();
        CONFIG_DIR.with(|dir| *dir.borrow_mut() = Some(config.path().into()));
        let dir = tempfile::tempdir().unwrap();
        let daemon = daemon(dir.path()).await;
        let model = v1::AxAgentRequest {
            model: Some("m1".into()),
            ..settings(Action::Save)
        };
        request_for_test(&daemon, model).await.unwrap();
        let status = request_for_test(&daemon, settings(Action::Get))
            .await
            .unwrap();
        let found: Vec<_> = status
            .gateways
            .iter()
            .map(|g| (g.name.as_str(), g.label.as_str(), g.base_url.as_str()))
            .collect();
        assert_eq!(found, [("magpie", "Magpie", "http://127.0.0.1:4000")]);
        let use_gateway = |name: &str, if_unset: bool| v1::AxAgentRequest {
            gateway: name.into(),
            if_unset,
            ..settings(Action::UseGateway)
        };

        // The app's fill: the endpoint, auth style and a key; the model stays.
        let filled = request_for_test(&daemon, use_gateway("magpie", true))
            .await
            .unwrap();
        assert_eq!(filled.base_url, "http://127.0.0.1:4000");
        assert_eq!(
            (filled.auth.as_str(), filled.model.as_str()),
            ("x-api-key", "m1")
        );
        assert_eq!(
            key::get(false).unwrap().as_deref(),
            Some(rules::GATEWAY_KEY)
        );
        assert_eq!(
            filled.message,
            display!(
                ax::GATEWAY_USED,
                gateway = "Magpie",
                url = "http://127.0.0.1:4000"
            )
            .as_str()
        );

        // The owner sets up another endpoint, then deletes its key: the
        // settings look unset again, but the fill never comes back.
        let elsewhere = v1::AxAgentRequest {
            base_url: Some("https://api.anthropic.com".into()),
            api_key: "sk-owner".into(),
            ..settings(Action::Save)
        };
        request_for_test(&daemon, elsewhere).await.unwrap();
        request_for_test(&daemon, settings(Action::ClearKey))
            .await
            .unwrap();
        let kept = request_for_test(&daemon, use_gateway("magpie", true))
            .await
            .unwrap();
        assert_eq!(
            (kept.base_url.as_str(), kept.key_stored),
            ("https://api.anthropic.com", false)
        );

        // A button press still moves it, and keeps a key the owner saved
        // for the gateway itself.
        let pressed = request_for_test(&daemon, use_gateway("magpie", false))
            .await
            .unwrap();
        assert_eq!(
            (pressed.base_url.as_str(), pressed.key_stored),
            ("http://127.0.0.1:4000", true)
        );
        let own_key = v1::AxAgentRequest {
            api_key: "gateway-key".into(),
            ..settings(Action::Save)
        };
        request_for_test(&daemon, own_key).await.unwrap();
        request_for_test(&daemon, use_gateway("magpie", false))
            .await
            .unwrap();
        assert_eq!(key::get(false).unwrap().as_deref(), Some("gateway-key"));

        // The retired name and unknown names are refused.
        let error = request_for_test(&daemon, use_gateway("catboss", false))
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Invalid(_)), "{error:?}");
        let error = request_for_test(&daemon, use_gateway("other", false))
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Invalid(_)), "{error:?}");
        CONFIG_DIR.with(|dir| *dir.borrow_mut() = None);
    }

    async fn request_for_test(
        daemon: &Arc<Daemon>,
        r: v1::AxAgentRequest,
    ) -> Result<v1::AxAgentStatus, Error> {
        Box::pin(super::request(daemon, r)).await
    }
}
