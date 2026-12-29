//! Attaches Accessibility controllers to sessions visible in desktop apps.

use std::collections::HashMap;
use std::sync::Arc;
#[cfg(target_os = "macos")]
use std::time::Duration;

use muster_agent::AgentService;
#[cfg(target_os = "macos")]
use muster_agent::controller::Controller;
use muster_agent::profile::{APPS, App};
use muster_platform::Platform;
#[cfg(target_os = "macos")]
use muster_platform::macos::native_app::Resolver;

#[cfg(target_os = "macos")]
mod discovery;

/// Sessions shown in a desktop app (Claude Code in Claude, Codex in ChatGPT)
/// get an Accessibility controller (macOS only).
/// `queues` lets the scan stand aside while an operation drives the app:
/// a concurrent AX walk of the same app only slows that operation down.
#[cfg(target_os = "macos")]
pub(crate) async fn native_apps(
    daemon: std::sync::Weak<crate::Daemon>,
    agent: Arc<AgentService>,
    queues: ProviderQueues,
) {
    use muster_platform::macos::native_app::{
        NativeAppController, discover, discovery_processes, profiles, still_candidate,
    };
    let mut last_error: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut warned = false;
    let profiles = profiles();
    let resolvers: Vec<_> = profiles
        .iter()
        .map(|profile| resolver(profile, &agent))
        .collect();
    use discovery::{Schedule, Wake};
    use muster_platform::macos::{native_discovery, procs};
    // Subscribe before inventory so changes during registration survive.
    let mut events = native_discovery::subscribe();
    let mut schedule = Schedule::new();
    let mut candidates = vec![Vec::new(); profiles.len()];
    let mut observers = HashMap::<u32, native_discovery::Observer>::new();
    let mut retry = std::collections::HashSet::new();
    let mut can_skip = false;
    // One aggregate on the first reconciliation, without paths, PIDs or
    // session identifiers. Per-window traces are diagnostic-level only.
    let mut inventories = 0u64;
    let mut window_checks = 0u64;
    let mut event_batches = 0u64;
    loop {
        let wake = schedule
            .next(&mut events, agent.discovery_requested())
            .await;
        let mut runtime_files = None;
        let mut dirty = std::collections::HashSet::new();
        let mut all = false;
        let runtime_tick = matches!(wake, Wake::Tick);
        match wake {
            Wake::Inventory => {
                if inventories == 1 {
                    log::info!(
                        "native discovery first interval: observers={} event_batches={event_batches} window_checks={window_checks}",
                        observers.len()
                    );
                }
                inventories += 1;
                let (groups, files) = discovery_processes(&profiles).await;
                candidates = groups;
                runtime_files = Some(files);
                all = true;
            }
            Wake::Changed(pids) => {
                event_batches += 1;
                for pid in &pids {
                    for (profile, group) in profiles.iter().zip(&mut candidates) {
                        if still_candidate(profile, *pid) {
                            if !group.contains(pid) {
                                group.push(*pid);
                            }
                        } else {
                            group.retain(|p| p != pid);
                        }
                    }
                }
                dirty = pids;
            }
            Wake::Demand => all = true,
            Wake::Tick => {
                dirty = std::mem::take(&mut retry);
                if can_skip && !agent.needs_native_discovery() {
                    can_skip = false;
                } else {
                    let roots = candidates.iter().flatten().copied().collect::<Vec<_>>();
                    runtime_files = Some(procs::runtime_files(&roots).await);
                }
            }
        }
        if let Some(files) = runtime_files {
            can_skip = true;
            let observer = agent.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let claude = muster_platform::macos::procs::claude_runtime_sessions();
                observer.observe_runtime(files, claude);
            })
            .await;
        }
        if !muster_platform::macos::ax::trusted() {
            observers.clear();
            if !warned {
                log::warn!(
                    "Accessibility not granted to musterd: desktop agent apps stay view-only \
                     (Muster › Settings › Accessibility, or System Settings › Privacy & Security)"
                );
                warned = true;
            }
            continue;
        }
        all |= warned;
        warned = false;
        observers.retain(|pid, handle| {
            candidates.iter().any(|group| group.contains(pid)) && handle.current(*pid)
        });
        retry.retain(|pid| candidates.iter().any(|group| group.contains(pid)));
        for ((profile, resolver), pids) in profiles.iter().zip(&resolvers).zip(&candidates) {
            // The app's main process by executable path (pgrep does not
            // list it); the controller verifies its signature.
            for &pid in pids {
                if !all && !dirty.contains(&pid) && observers.contains_key(&pid) {
                    continue;
                }
                if queues.busy(profile.app.provider) {
                    retry.insert(pid);
                    continue;
                }
                if !still_candidate(profile, pid) {
                    continue;
                }
                if let std::collections::hash_map::Entry::Vacant(entry) = observers.entry(pid) {
                    // Registration can involve IPC. Do not block a runtime thread.
                    if let Ok(Some(observer)) = tokio::task::spawn_blocking(move || {
                        native_discovery::Observer::install(pid)
                    })
                    .await
                    {
                        entry.insert(observer);
                    }
                    // A launch or tab replacement can precede its accessible content.
                    retry.insert(pid);
                }
                if queues.busy(profile.app.provider) || !still_candidate(profile, pid) {
                    retry.insert(pid);
                    continue;
                }
                log::debug!(
                    "native discovery window check provider={} observed={}",
                    profile.provider(),
                    observers.contains_key(&pid)
                );
                // A single discovery returns one batch of visible sessions.
                // Missing rows share its inventory refresh, never a negative
                // cache across observations or an explicit recovery request.
                let mut rescanned = false;
                window_checks += 1;
                let shown = discover(profile, pid, resolver);
                // A window notification may arrive before its web area or
                // session URL. Give an empty event one delayed follow-up.
                if shown.is_empty() && !all && dirty.contains(&pid) && !runtime_tick {
                    retry.insert(pid);
                }
                for session in shown {
                    // A CLI in an Orca terminal is driven through Orca
                    // (ADR 0011), also while the desktop app shows it.
                    if agent.retains_native_controller(&session)
                        || agent.driven_by_plugin(&session)
                        || agent.orca_only(&session)
                    {
                        continue;
                    }
                    if !agent.has_session(&session) {
                        if !rescanned {
                            agent.rescan().await;
                            rescanned = true;
                        }
                        if !agent.has_session(&session) {
                            retry.insert(pid);
                            continue;
                        }
                    }
                    let run = crate::ax_recovery::task(
                        daemon.clone(),
                        profile.provider(),
                        &session,
                        muster_agent::ax_recovery::Purpose::Background,
                    );
                    match run
                        .scope(NativeAppController::attach(
                            profile,
                            pid,
                            &session,
                            resolver.clone(),
                            agent.controller_events(),
                            agent.question_source(&session),
                            agent.send_receipt_source(&session),
                            agent.queue_source(&session),
                            agent.desktop_write_guard(&session),
                            agent.observation_demand(&session),
                            agent.controller_runtime(),
                        ))
                        .await
                    {
                        Ok(controller) => {
                            if agent.attach_native(controller as Arc<dyn Controller>) {
                                log::info!(
                                    "{} desktop shows session {}; AX controller attached",
                                    profile.app.provider,
                                    &session[..8]
                                );
                            } else {
                                log::info!(
                                    "{} desktop shows session {}; kept the controller an operation attached",
                                    profile.app.provider,
                                    &session[..8]
                                );
                            }
                        }
                        Err(error) => {
                            retry.insert(pid);
                            let text = error.to_string();
                            if last_error.get(&session) != Some(&text) {
                                log::warn!("AX attach {}: {text}", &session[..8]);
                                last_error.insert(session.clone(), text);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The sessions of every app driven through an interface of its own
/// (DeepSeek Harness through Muster's plugin inside it, ADR 0012): read
/// each app's link on the link's period and keep the service's controllers
/// bound to the app launch that serves it. No Accessibility is involved.
/// An app the registry gives no signing requirement cannot be verified and
/// is not driven.
#[cfg(target_os = "macos")]
pub(crate) async fn app_links(agent: Arc<AgentService>) {
    let mut loops = tokio::task::JoinSet::new();
    for (provider, link) in agent.app_links() {
        let host = match (
            muster_agent::profile::app(provider.as_str()),
            muster_core::apps::app(provider.as_str()),
        ) {
            (Some(profile), _) => Arc::new(SignedApp::of(profile)),
            (None, Some(app)) => Arc::new(SignedApp::new(app.requirement())),
            (None, None) => {
                log::warn!("{}: no signing requirement; not driven", provider.as_str());
                continue;
            }
        };
        let agent = agent.clone();
        let name = provider.as_str().to_owned();
        loops.spawn(async move {
            let mut tick = tokio::time::interval(link.period());
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                let (agent, link, host) = (agent.clone(), link.clone(), host.clone());
                let read = tokio::task::spawn_blocking(move || {
                    link.refresh(&agent, &*host);
                })
                .await;
                // A read that panicked is tried again at the next tick; it
                // is not lost without a trace.
                if let Err(error) = read {
                    log::error!("{name}: reading the app's local interface failed: {error}");
                }
            }
        });
    }
    while loops.join_next().await.is_some() {}
}

/// Whether DeepSeek Harness's plugin runs inside the signed desktop App
/// itself rather than a standalone launch of its host: the only plugin a
/// session is created or reopened through (ADR 0012).
pub(crate) fn deepseek_desktop(
    platform: &dyn Platform,
    host: &muster_agent::deepseek_app::TaskHost,
) -> bool {
    platform.signed_app_child(
        host.process.pid,
        host.process.start,
        &muster_core::apps::DEEPSEEK.requirement(),
    )
}

/// The process serving an app's local interface is that app when it
/// satisfies the app's code signing requirement, as the registry states
/// it; its launch time, read on both sides of that check, binds a pid that
/// is not reused meanwhile.
///
/// A launch that passed is trusted again without a new signature check for
/// [`SIGNATURE_RECHECK`]: the app links read every second or two and Orca
/// checks its peer on every exchange, which made the check one of the
/// daemon's largest idle costs (ADR 0005). The launch time is still read on
/// every call, so a reused pid never inherits a pass.
#[cfg(target_os = "macos")]
struct SignedApp {
    requirement: String,
    passed: std::sync::Mutex<Option<(u32, u64, std::time::Instant)>>,
    /// The app's bundle id and main executable, for a link that starts the
    /// app when it is not running (Orca, ADR 0011).
    launch: Option<(&'static str, &'static str)>,
}

/// How long one launch's passed signature check stands.
#[cfg(target_os = "macos")]
const SIGNATURE_RECHECK: std::time::Duration = std::time::Duration::from_secs(60);

#[cfg(target_os = "macos")]
impl SignedApp {
    fn new(requirement: String) -> Self {
        Self {
            requirement,
            passed: std::sync::Mutex::new(None),
            launch: None,
        }
    }

    /// The host of `app`'s link, which can start the app hidden.
    fn of(app: &'static muster_agent::profile::App) -> Self {
        Self {
            launch: Some((app.app.bundle_id, app.executable)),
            ..Self::new(app.app.requirement())
        }
    }

    /// Whether `pid`, launched at `start`, passed the check recently.
    fn recently_passed(&self, pid: u32, start: u64, now: std::time::Instant) -> bool {
        self.passed.lock().unwrap().is_some_and(|(p, s, at)| {
            p == pid && s == start && now.saturating_duration_since(at) < SIGNATURE_RECHECK
        })
    }

    fn remember(&self, pid: u32, start: u64, now: std::time::Instant) {
        *self.passed.lock().unwrap() = Some((pid, start, now));
    }
}

#[cfg(target_os = "macos")]
impl muster_agent::app_link::Host for SignedApp {
    fn verify(&self, pid: u32) -> Option<muster_agent::controller::ProcessIdentity> {
        use muster_platform::macos::codesign;
        let start = codesign::process_start(pid)?;
        let now = std::time::Instant::now();
        if self.recently_passed(pid, start, now) {
            return Some(muster_agent::controller::ProcessIdentity { pid, start });
        }
        if !codesign::process_satisfies(pid, &self.requirement)
            || codesign::process_start(pid) != Some(start)
        {
            *self.passed.lock().unwrap() = None;
            return None;
        }
        self.remember(pid, start, now);
        Some(muster_agent::controller::ProcessIdentity { pid, start })
    }
    fn exited(&self, process: muster_agent::controller::ProcessIdentity) -> bool {
        let current =
            muster_platform::macos::codesign::observe_process_start(process.pid).map_err(|_| ());
        process.observe(current) == muster_agent::controller::ProcessState::Ended
    }
    fn private_file(&self, path: &std::path::Path) -> bool {
        muster_platform::macos::local_socket::private_file(path)
    }
    fn socket_peer(&self, socket: &std::os::unix::net::UnixStream) -> Option<u32> {
        muster_platform::macos::local_socket::peer_pid(socket)
    }
    fn start_hidden(&self, args: &[&str]) -> bool {
        self.launch.is_some_and(|(bundle, executable)| {
            muster_platform::macos::hidden_launch::start_hidden(bundle, executable, args)
        })
    }
}

/// How a desktop app's web areas map to the session ids the service knows:
/// the engine's implementation of the profile's `SessionKey` strategy.
#[cfg(target_os = "macos")]
fn resolver(profile: &App, agent: &Arc<AgentService>) -> Resolver {
    use muster_agent::profile::SessionKey;
    use muster_platform::macos::native_app::claude_resolver;
    match profile.session_key {
        Some(SessionKey::Url) => claude_resolver(),
        // An app that is not driven names no session in any window.
        None => Arc::new(|_| None),
        Some(SessionKey::Title) => {
            let agent = agent.clone();
            let provider = profile.provider();
            Arc::new(move |key| {
                key.url
                    .as_deref()
                    .and_then(muster_agent::native_sidebar::codex_thread_id)
                    .or_else(|| {
                        key.title
                            .as_deref()
                            .and_then(|title| agent.native_session_by_title(provider, title))
                    })
            })
        }
    }
}

/// Each daemon is one host. Every profiled app has its own FIFO queue;
/// chat/code modes of the same app share the queue and its app controls.
#[derive(Clone)]
pub(crate) struct ProviderQueues {
    queues: Arc<HashMap<&'static str, Arc<tokio::sync::Mutex<()>>>>,
}
impl Default for ProviderQueues {
    fn default() -> Self {
        Self {
            queues: Arc::new(
                APPS.iter()
                    .map(|app| (app.provider(), Arc::new(tokio::sync::Mutex::new(()))))
                    .collect(),
            ),
        }
    }
}
impl ProviderQueues {
    fn queue(&self, app: &App) -> &Arc<tokio::sync::Mutex<()>> {
        // Every `App` is one of `APPS`, which the map was built from.
        self.queues
            .get(app.provider())
            .expect("every profiled app has a queue")
    }
    /// Whether an operation currently holds this provider's queue.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn busy(&self, provider: &str) -> bool {
        self.queues
            .get(provider)
            .is_some_and(|queue| queue.try_lock().is_err())
    }
    async fn acquire(
        &self,
        app: &App,
        wait: std::time::Duration,
    ) -> Result<tokio::sync::OwnedMutexGuard<()>, crate::Error> {
        let queue = self.queue(app);
        tokio::time::timeout(wait, queue.clone().lock_owned())
            .await
            .map_err(|_| {
                crate::Error::Timeout(muster_agent::display!(
                    daemon_errors::PROVIDER_QUEUE_TIMED_OUT,
                    lock = app.lock
                ))
            })
    }
}
pub struct ProviderGuard {
    permits: Option<ProviderPermits>,
    work: Option<muster_agent::control_guard::WorkQueue>,
}
struct ProviderPermits {
    _file: Option<muster_agent::desktop_lock::LockGuard>,
    _queue: tokio::sync::OwnedMutexGuard<()>,
}
impl ProviderGuard {
    fn new(
        queue: tokio::sync::OwnedMutexGuard<()>,
        file: Option<muster_agent::desktop_lock::LockGuard>,
    ) -> Self {
        Self {
            permits: Some(ProviderPermits {
                _queue: queue,
                _file: file,
            }),
            work: muster_agent::control_guard::current_work_queue(),
        }
    }
}
impl Drop for ProviderGuard {
    fn drop(&mut self) {
        if let Some(permits) = self.permits.take() {
            if let Some(work) = &self.work {
                work.retain_until_idle(permits);
            }
        }
    }
}

/// Holds `app` on this Mac for one operation: the file lock every daemon of
/// this user shares (keyed by the profile's `lock` name), released when the
/// guard drops and its outstanding OS workers finish, whether the operation
/// succeeded or not (and by its TTL, at most five minutes, if the daemon dies
/// holding it). The FIFO permit is
/// acquired before the cross-process app lock. Platforms without desktop
/// control still use the queue, without a file lock.
async fn reserve(
    daemon: &crate::Daemon,
    app: &App,
    kind: muster_agent::desktop_lock::LockKind,
    detail: &str,
) -> Result<ProviderGuard, crate::Error> {
    use muster_agent::desktop_lock::{MAX_TTL, patience};
    let queue = daemon
        .agent_operations
        .acquire(app, std::time::Duration::from_secs(30))
        .await?;
    let file = if let Some(locks) = daemon.desktop_locks.as_ref() {
        Some(
            locks
                .acquire(app.lock, kind, detail, MAX_TTL, |holder| {
                    patience(kind, holder)
                })
                .await
                .map_err(|busy| crate::Error::Busy(format!("{}: {busy}", daemon.name()).into()))?,
        )
    } else {
        None
    };
    Ok(ProviderGuard::new(queue, file))
}

/// Plugin prompts share the provider FIFO and lock. They never type into
/// the catalog provider's window, even when that app is in front (ADR 0011).
pub async fn hold_plugin_prompt(
    daemon: &crate::Daemon,
    agent: &AgentService,
    session: &str,
) -> Result<Option<ProviderGuard>, crate::Error> {
    let (app, kind) =
        session_app(agent, session).ok_or_else(|| crate::Error::NotFound(session.into()))?;
    let short: String = session.chars().take(20).collect();
    reserve(daemon, app, kind, &format!("send {short}"))
        .await
        .map(Some)
}

pub async fn hold(
    daemon: &crate::Daemon,
    app: &App,
    kind: muster_agent::desktop_lock::LockKind,
    detail: &str,
) -> Result<Option<ProviderGuard>, crate::Error> {
    let guard = reserve(daemon, app, kind, detail).await?;
    quiet_window(daemon, app).await?;
    Ok(Some(guard))
}

/// Holds a session's app for a send without looking at the foreground
/// window. Only a send that turns out to drive the app's controls checks it
/// afterwards (`quiet_window`); a Codex app-server IPC delivery
/// never touches the window, so a busy or missing one cannot stop it
/// (ADR 0005).
pub async fn hold_send(
    daemon: &crate::Daemon,
    agent: &AgentService,
    session: &str,
) -> Result<Option<ProviderGuard>, crate::Error> {
    hold_without_window(daemon, agent, session, "send").await
}

/// Holds a session's app for an operation that never touches its window,
/// such as an approval answered over app-server IPC (ADR 0005).
pub async fn hold_without_window(
    daemon: &crate::Daemon,
    agent: &AgentService,
    session: &str,
    what: &str,
) -> Result<Option<ProviderGuard>, crate::Error> {
    let short: String = session.chars().take(20).collect();
    let Some((app, kind)) = session_app(agent, session) else {
        return Ok(None);
    };
    reserve(daemon, app, kind, &format!("{what} {short}"))
        .await
        .map(Some)
}

/// Refuses while a person may be using the app's foreground window: when the
/// app is in front, its focused window must exist and have been quiet.
pub async fn quiet_window(daemon: &crate::Daemon, app: &App) -> Result<(), crate::Error> {
    // A platform without desktop control never reads the host's foreground
    // window: the operation is refused for lack of control (ADR 0006).
    // Under a Locked Use lease the cover owns the focus and the lease's own
    // input, revocation and relock guards protect the window (ADR 0004).
    #[cfg(target_os = "macos")]
    if !crate::locked_use::navigation_is_covered()?
        && drives_desktop(daemon.platform().as_ref())
        && let Some(profile) =
            muster_agent::profile::app(app.provider()).filter(|p| !p.local_interface())
    {
        muster_agent::control_guard::spawn_blocking_async(async move {
            if let muster_agent::local_input::Owner::Process(front) =
                muster_platform::macos::events::foreground_owner()
                && muster_platform::macos::native_app::app_pids(profile).contains(&front)
            {
                muster_platform::macos::input::quiet_foreground(front)
                    .await?
                    .check()?;
            }
            Ok::<_, muster_agent::Error>(())
        })
        .await
        .map_err(|e| crate::Error::Unavailable(e.to_string().into()))??;
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (daemon, app);
    Ok(())
}

/// Holds the app a session lives in: a desktop chat's app for a chat
/// operation, an agent session's app (Claude, or ChatGPT for Codex) for an
/// agent operation.
pub async fn hold_session(
    daemon: &crate::Daemon,
    agent: &AgentService,
    session: &str,
    what: &str,
) -> Result<Option<ProviderGuard>, crate::Error> {
    let short: String = session.chars().take(20).collect();
    let Some((app, kind)) = session_app(agent, session) else {
        return Ok(None);
    };
    hold(daemon, app, kind, &format!("{what} {short}")).await
}

pub(crate) fn session_app(
    agent: &AgentService,
    session: &str,
) -> Option<(&'static App, muster_agent::desktop_lock::LockKind)> {
    use muster_agent::desktop_lock::LockKind;
    match muster_agent::desktop_chat::app_of(session) {
        Some(app) => Some((app.profile(), LockKind::Chat)),
        None => agent
            .session(session)
            .and_then(|s| muster_agent::profile::app(&s.provider))
            .map(|app| (app, LockKind::Agent)),
    }
}

/// Whether a process of the desktop app a session lives in runs on this Mac
/// (any of the provider's apps: ChatGPT or Codex for Codex). Read only;
/// nothing here starts the app (ADR 0005).
#[cfg(target_os = "macos")]
pub(crate) fn session_app_running(agent: &AgentService, session: &str) -> bool {
    use muster_platform::macos::native_app::{app_pids, profiles};
    let Some((app, _)) = session_app(agent, session) else {
        return false;
    };
    profiles()
        .into_iter()
        .filter(|profile| profile.app.provider == app.app.provider)
        .any(|profile| !app_pids(profile).is_empty())
}

/// How long input that could reach the app a session lives in has been
/// quiet (ADR 0006). Every local input counts while that app is unknown or
/// not running.
#[cfg(target_os = "macos")]
pub fn session_input_idle(agent: &AgentService, session: &str) -> impl Fn() -> Duration + use<> {
    use muster_platform::macos::input::{target_input_idle, user_input_idle};
    let pids = session_app(agent, session)
        .map(|(app, _)| muster_platform::macos::native_app::app_pids(app))
        .unwrap_or_default();
    move || {
        if pids.is_empty() {
            user_input_idle()
        } else {
            target_input_idle(&pids)
        }
    }
}

/// Who holds `app` on this Mac now, if anyone.
pub fn holder(daemon: &crate::Daemon, app: &App) -> Option<muster_agent::desktop_lock::Holder> {
    daemon.desktop_locks.as_ref()?.holder(app.lock)
}

/// Whether the daemon's platform drives other apps' controls. Every
/// Accessibility entry point below asks the injected platform, not the
/// build target: a daemon started with `DefaultPlatform` (a Linux server,
/// a test) never touches the host's desktop apps.
pub(crate) fn drives_desktop(platform: &dyn Platform) -> bool {
    platform.accessibility().is_some()
}

fn no_desktop_control() -> crate::Error {
    crate::Error::Unavailable(muster_agent::display!(
        daemon_errors::DEVICE_HAS_NO_DESKTOP_ACCESSIBILITY_CONTROL
    ))
}

/// What a desktop app's Chat mode lists (read-only).
pub async fn chat_catalog(
    platform: &dyn Platform,
    agent: Arc<AgentService>,
    app: muster_agent::desktop_chat::ChatApp,
    full_history: bool,
) -> Result<muster_proto::v1::AgentChatCatalog, crate::Error> {
    if !drives_desktop(platform) {
        return Err(no_desktop_control());
    }
    // Shared Rust chooses the typed source and merges only live OS state.
    let local = if app == muster_agent::desktop_chat::ChatApp::ChatGpt {
        let reader = agent.clone();
        Some(
            tokio::task::spawn_blocking(move || reader.local_chatgpt_catalog())
                .await
                .map_err(|e| crate::Error::Unavailable(e.to_string().into()))??,
        )
    } else {
        None
    };
    #[cfg(any(windows, target_os = "macos"))]
    {
        let live =
            muster_platform::native_chat::catalog(app, &agent, full_history && local.is_none())
                .await?;
        if let Some(mut catalog) = local {
            catalog.app_running = live.app_running;
            catalog.chat_mode = live.chat_mode;
            catalog.current = live.current;
            for chat in &mut catalog.chats {
                chat.current = chat.id == catalog.current;
            }
            Ok(catalog)
        } else {
            Ok(live)
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (agent, app, full_history, local);
        Err(crate::Error::Unavailable(muster_agent::display!(
            daemon_errors::DESKTOP_CHAT_CONTROL_UNAVAILABLE_PLATFORM
        )))
    }
}

/// Shows a desktop chat (or a new one, `None`) in its app's Chat mode and
/// attaches its controller. Callers hold the provider queue.
pub async fn open_chat(
    platform: &dyn Platform,
    agent: Arc<AgentService>,
    app: muster_agent::desktop_chat::ChatApp,
    chat: Option<&str>,
) -> Result<String, crate::Error> {
    if !drives_desktop(platform) {
        return Err(no_desktop_control());
    }
    if app == muster_agent::desktop_chat::ChatApp::ChatGpt
        && let Some(id) = chat.filter(|s| !muster_agent::desktop_chat::is_new_session(s))
        && (muster_agent::desktop_chat::dot_id(id).is_some() || agent.chat_entry(id).is_none())
    {
        let reader = agent.clone();
        let target = id.to_owned();
        let found = tokio::task::spawn_blocking(move || {
            if muster_agent::desktop_chat::dot_id(&target).is_some() {
                reader
                    .local_dots()
                    .map(|rows| rows.iter().filter(|r| r.id == target).count() == 1)
            } else {
                reader
                    .local_chatgpt_catalog()
                    .map(|catalog| catalog.chats.iter().any(|c| c.id == target))
            }
        })
        .await
        .map_err(|e| crate::Error::Unavailable(e.to_string().into()))??;
        if !found {
            return Err(crate::Error::Unavailable(muster_agent::display!(
                daemon_errors::NOT_CURRENT_CHATGPT_CHAT_LOCAL_CATALOG
            )));
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        Ok(muster_platform::native_chat::open(app, &agent, chat).await?)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (agent, app, chat);
        Err(crate::Error::Unavailable(muster_agent::display!(
            daemon_errors::DESKTOP_CHAT_CONTROL_UNAVAILABLE_PLATFORM
        )))
    }
}

/// Shows a desktop chat and reads its model / effort choices, first
/// choosing `set` (model, effort; empty keeps) when given. Callers hold
/// the provider queue.
pub async fn chat_options(
    platform: &dyn Platform,
    agent: Arc<AgentService>,
    app: muster_agent::desktop_chat::ChatApp,
    session: &str,
    set: Option<(&str, &str)>,
) -> Result<muster_proto::v1::AgentChatOptions, crate::Error> {
    if !drives_desktop(platform) {
        return Err(no_desktop_control());
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        Ok(muster_platform::native_chat::options(app, &agent, session, set).await?)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (agent, app, session, set);
        Err(crate::Error::Unavailable(muster_agent::display!(
            daemon_errors::DESKTOP_CHAT_CONTROL_UNAVAILABLE_PLATFORM
        )))
    }
}

/// Local diagnosis: list the model / effort menus next to the prompt.
pub async fn inspect_chat_options(
    platform: &dyn Platform,
    app: muster_agent::desktop_chat::ChatApp,
) -> Result<String, crate::Error> {
    if !drives_desktop(platform) {
        return Err(no_desktop_control());
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        Ok(muster_platform::native_chat::inspect_options(app).await?)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = app;
        Err(crate::Error::Unavailable(muster_agent::display!(
            daemon_errors::DESKTOP_CHAT_CONTROL_UNAVAILABLE_PLATFORM
        )))
    }
}

/// Local diagnosis: switch an app to its Chat mode or back.
pub async fn set_chat_mode(
    platform: &dyn Platform,
    app: muster_agent::desktop_chat::ChatApp,
    chat: bool,
) -> Result<(), crate::Error> {
    if !drives_desktop(platform) {
        return Err(no_desktop_control());
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        Ok(muster_platform::native_chat::set_mode(app, chat).await?)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (app, chat);
        Err(crate::Error::Unavailable(muster_agent::display!(
            daemon_errors::DESKTOP_CHAT_CONTROL_UNAVAILABLE_PLATFORM
        )))
    }
}

pub(crate) enum NativePreparation {
    Send,
    /// Answers to a question card (`AgentRespondRequest.answers`).
    Answer,
    Inspect,
    Other,
}

/// The app whose window carries out `action` for `session` on a Windows
/// host (ADR 0005): a Codex thread takes a prompt and answers to its
/// question cards, a Claude Code session a prompt. `None` for everything
/// this host does not do.
#[cfg_attr(not(windows), allow(dead_code))]
fn window_adapter(
    session: &muster_proto::v1::AgentSession,
    action: &NativePreparation,
) -> Option<&'static muster_agent::profile::App> {
    use muster_agent::{claude, codex, profile};
    if session.mode != "code" || session.read_only {
        return None;
    }
    let provider = session.provider.as_str();
    let adapted = match action {
        NativePreparation::Send => {
            provider == codex::PROVIDER.as_str() || provider == claude::PROVIDER.as_str()
        }
        NativePreparation::Answer => provider == codex::PROVIDER.as_str(),
        NativePreparation::Inspect | NativePreparation::Other => false,
    };
    adapted.then(|| profile::app(provider)).flatten()
}

pub(crate) async fn prepare_native_request(
    daemon: &crate::Daemon,
    agent: Arc<AgentService>,
    session: &str,
    action: NativePreparation,
) -> Result<(), crate::Error> {
    // A Windows host sends to a desktop session through its app's own
    // window, answers a Codex question card there, and does nothing else
    // (ADR 0005).
    #[cfg(windows)]
    if drives_desktop(daemon.platform().as_ref())
        && let Some(app) = agent
            .session(session)
            .and_then(|s| window_adapter(&s, &action))
    {
        if !agent.retains_native_controller(session) {
            let source = agent.send_receipt_source(session);
            let questions = agent.question_source(session);
            let id = session.to_owned();
            let pending = agent.desktop_write_guard(session);
            let controller = muster_agent::control_guard::spawn_blocking(move || {
                let to = muster_agent::native_code_send::Conversation::of(app, &id)?;
                muster_platform::attach_code(to, source, questions, pending)
            })
            .await
            .map_err(|_| {
                crate::Error::Unavailable(muster_agent::display!(
                    daemon_errors::DESKTOP_PREPARATION_WORKER_STOPPED,
                    app = app.app.source_label
                ))
            })??;
            agent.attach_native(controller);
        }
        return Ok(());
    }
    ensure_native(
        daemon,
        agent,
        session,
        matches!(action, NativePreparation::Inspect),
    )
    .await
}

/// The Codex thread a prompt continues in Muster's own `codex app-server`
/// child (ADR 0005): Shared Rust decides from what this Mac shows, whether
/// a Codex app process runs and who has the thread's writer lock or rollout
/// open. `Ok(None)` leaves the prompt on its route. A thread another
/// process has open is refused before anything is sent, as before, with
/// words that say so. Nothing here opens the app or reads its window.
#[cfg(target_os = "macos")]
pub(crate) async fn closed_app_thread(
    agent: &AgentService,
    session: &str,
) -> Result<Option<muster_agent::codex_resume::Thread>, crate::Error> {
    use muster_agent::route::{ClosedApp, ClosedAppRoute, Holders, closed_app_route};
    use muster_platform::macos::native_app::{app_pids, profiles};
    let Some(thread) = agent.closed_app_thread(session) else {
        return Ok(None);
    };
    let provider = muster_agent::codex::PROVIDER.as_str();
    let app_running = profiles()
        .into_iter()
        .filter(|profile| profile.app.provider == provider)
        .any(|profile| !app_pids(profile).is_empty());
    let resumed_turn = agent.resumed_turn_running(session);
    // Open files are read only when they decide anything.
    let holders = if thread.orca || resumed_turn || app_running {
        Holders::Unknown
    } else {
        muster_platform::macos::procs::holders(&thread.marks).await
    };
    let facts = ClosedApp {
        provider,
        app_running,
        orca: thread.orca,
        resumed_turn,
        holders,
    };
    let route = closed_app_route(&facts);
    log::info!(
        "Agent send target={session:?}: closed-app route={route:?} app_running={app_running} orca={} holders={:?}",
        facts.orca,
        facts.holders
    );
    match route {
        ClosedAppRoute::Unchanged => Ok(None),
        ClosedAppRoute::Resume => Ok(Some(thread)),
        ClosedAppRoute::Busy => Err(crate::Error::Conflict(
            muster_agent::route::RESUMED_TURN_RUNNING.into(),
        )),
        ClosedAppRoute::Held => Err(crate::Error::Unavailable(
            muster_agent::route::thread_held(provider, thread.launch)
                .unwrap_or_default()
                .into(),
        )),
    }
}

/// Select and verify the requested native session through Accessibility.
/// Never create an owned provider CLI when the desktop is unavailable; a
/// Codex thread whose app is closed and that no other process has open was
/// already sent to Muster's own child before this (ADR 0005).
/// A platform without desktop Accessibility selects nothing: only a
/// controller attached in-process (by an embedder or a test) can act.
pub async fn ensure_native(
    daemon: &crate::Daemon,
    agent: Arc<AgentService>,
    session: &str,
    inspect: bool,
) -> Result<(), crate::Error> {
    let platform = daemon.platform().as_ref();
    if !drives_desktop(platform) {
        return if agent.has_controller(session) {
            Ok(())
        } else {
            Err(no_desktop_control())
        };
    }
    if let Some(app) = muster_agent::desktop_chat::app_of(session) {
        return open_chat(platform, agent, app, Some(session))
            .await
            .map(|_| ());
    }
    #[cfg(target_os = "macos")]
    let preparation_started = std::time::Instant::now();
    #[cfg(target_os = "macos")]
    let visible = {
        let agent = agent.clone();
        let session = session.to_owned();
        muster_agent::control_guard::spawn_blocking_async(async move {
            agent.native_surface_ready(&session).await
        })
        .await
        .map_err(|e| {
            crate::Error::Unavailable(muster_agent::display!(
                daemon_errors::AX_PREPARATION_FAILED,
                e = e
            ))
        })??
    };
    #[cfg(target_os = "macos")]
    if visible {
        log::info!(
            "native preparation target={session:?} path=visible_controller ready elapsed_ms={}",
            preparation_started.elapsed().as_millis()
        );
        return Ok(());
    }
    // An agent session lives in its app's Code (Codex) mode: leave Chat
    // mode, the settings or a dialog first.
    #[cfg(target_os = "macos")]
    if let Some(app) = agent
        .session(session)
        .and_then(|s| muster_agent::desktop_chat::ChatApp::from_provider(&s.provider))
        && app != muster_agent::desktop_chat::ChatApp::Claude
        && muster_platform::macos::ax::trusted()
        && muster_agent::native_sidebar::catalog_session_route(app.profile().provider(), session)
            .is_none()
    {
        log::info!("native preparation target={session:?} phase=return_to_code begin");
        muster_platform::macos::native_chat::return_to_code(app).await?;
        log::info!(
            "native preparation target={session:?} phase=return_to_code ready elapsed_ms={}",
            preparation_started.elapsed().as_millis()
        );
    }
    #[cfg(target_os = "macos")]
    {
        use muster_platform::macos::native_app::{NativeAppController, app_pids, profiles};
        if !muster_platform::macos::ax::trusted() {
            return Err(crate::Error::Unavailable(muster_agent::display!(
                daemon_errors::ACCESSIBILITY_NOT_GRANTED_MUSTERD_TARGET_MAC
            )));
        }
        let target = agent
            .session(session)
            .ok_or_else(|| crate::Error::NotFound(session.into()))?;
        let (navigation_title, title_is_unique) = agent
            .native_navigation_title(session)
            .ok_or_else(|| crate::Error::NotFound(session.into()))?;
        // Whether the session's app has a profile but no running process:
        // then the refusal names the app and the session's origin (ADR
        // 0007) instead of the generic words below.
        let mut app_closed = false;
        for profile in profiles() {
            if profile.app.provider != target.provider {
                continue;
            }
            app_closed = true;
            let resolver = resolver(profile, &agent);
            if let Some(pid) = app_pids(profile).into_iter().next() {
                log::info!(
                    "native preparation target={session:?} phase=select begin elapsed_ms={}",
                    preparation_started.elapsed().as_millis()
                );
                let prepared = muster_platform::macos::native_app::select_session(
                    profile,
                    pid,
                    session,
                    &navigation_title,
                    title_is_unique,
                    &resolver,
                    crate::locked_use::navigation_is_covered()?,
                    inspect,
                )
                .await?;
                if agent.retains_native_controller(session) {
                    return Ok(());
                }
                muster_agent::control_guard::check()?;
                log::info!(
                    "native preparation target={session:?} phase=attach begin elapsed_ms={}",
                    preparation_started.elapsed().as_millis()
                );
                let controller = NativeAppController::attach_prepared(
                    prepared,
                    resolver.clone(),
                    agent.controller_events(),
                    agent.question_source(session),
                    agent.send_receipt_source(session),
                    agent.queue_source(session),
                    agent.desktop_write_guard(session),
                    agent.observation_demand(session),
                    agent.controller_runtime(),
                )?;
                // A background scan may have attached one meanwhile; keep it.
                agent.attach_native(controller as Arc<dyn Controller>);
                log::info!(
                    "native preparation target={session:?} phase=attach ready elapsed_ms={}",
                    preparation_started.elapsed().as_millis()
                );
                return Ok(());
            }
        }
        if app_closed
            && let Some(reason) =
                muster_agent::route::app_not_running(&target.provider, &target.launch)
        {
            return Err(crate::Error::Unavailable(reason.into()));
        }
    }
    let _ = (agent, session, inspect);
    Err(crate::Error::Unavailable(muster_agent::display!(
        daemon_errors::SESSION_NOT_VISIBLE_NATIVE_APP
    )))
}

#[cfg(test)]
mod adapter_tests {
    use super::*;

    /// What a Windows host does with a desktop session is exactly what
    /// `route::host_limit` says it offers there (ADR 0005).
    #[test]
    fn a_windows_host_has_an_adapter_for_what_it_offers() {
        use muster_agent::{
            route::{Capability, host_limit},
            session_ref::Domain,
        };
        let session = |provider: &str| muster_proto::v1::AgentSession {
            id: "10000000-0000-4000-8000-000000000001".into(),
            provider: provider.into(),
            mode: "code".into(),
            ..Default::default()
        };
        for provider in ["codex", "claude"] {
            let limit = host_limit(
                provider,
                Domain::App,
                "windows",
                &[muster_proto::APP_QUESTIONS],
            );
            for (action, capability) in [
                (NativePreparation::Send, Capability::Send),
                (NativePreparation::Answer, Capability::Questions),
                (NativePreparation::Inspect, Capability::Inspect),
                (NativePreparation::Other, Capability::Interrupt),
            ] {
                let adapter = window_adapter(&session(provider), &action);
                assert_eq!(
                    adapter.map(|app| app.provider()),
                    limit.offers(capability).then_some(provider),
                    "{provider} {capability:?}"
                );
            }
            // A chat, and a session nothing may write to, have none.
            for other in [
                muster_proto::v1::AgentSession {
                    mode: "chat".into(),
                    ..session(provider)
                },
                muster_proto::v1::AgentSession {
                    read_only: true,
                    ..session(provider)
                },
            ] {
                assert!(window_adapter(&other, &NativePreparation::Send).is_none());
            }
        }
        assert!(window_adapter(&session("deepseek"), &NativePreparation::Send).is_none());
    }
}

#[cfg(test)]
mod queue_tests {
    use super::*;
    use muster_agent::desktop_chat::ChatApp;
    use std::time::Duration;
    #[tokio::test]
    async fn cancelled_provider_operation_holds_queue_until_os_work_finishes() {
        use muster_agent::control_guard::{WorkQueue, spawn_blocking};
        let queues = ProviderQueues::default();
        let permit = queues
            .acquire(ChatApp::Claude.profile(), Duration::from_secs(1))
            .await
            .unwrap();
        let work = WorkQueue::default();
        let dir = tempfile::tempdir().unwrap();
        let locks = muster_agent::desktop_lock::DesktopLocks::new(dir.path());
        let file = locks
            .try_acquire(
                "Claude",
                muster_agent::desktop_lock::LockKind::Agent,
                "cancelled operation",
                Duration::from_secs(60),
            )
            .unwrap();
        let (started, ready) = tokio::sync::oneshot::channel();
        let (finish, wait) = std::sync::mpsc::channel();
        let worker = work.clone();
        let task = tokio::spawn(async move {
            worker
                .scope(async move {
                    let _guard = ProviderGuard::new(permit, Some(file));
                    spawn_blocking(move || {
                        started.send(()).unwrap();
                        wait.recv_timeout(Duration::from_secs(5)).unwrap();
                    })
                    .await
                    .unwrap();
                })
                .await;
        });
        ready.await.unwrap();
        task.abort();
        let _ = task.await;
        assert!(!work.is_idle());
        assert!(
            locks
                .try_acquire(
                    "Claude",
                    muster_agent::desktop_lock::LockKind::Chat,
                    "another process",
                    Duration::from_secs(60),
                )
                .is_err(),
            "cancellation must retain the cross-process lock too"
        );
        let next = queues
            .acquire(ChatApp::Claude.profile(), Duration::from_millis(30))
            .await;
        finish.send(()).unwrap();
        assert!(
            next.is_err(),
            "a cancelled RPC released the provider while its OS worker was still running"
        );
        tokio::time::timeout(Duration::from_secs(1), async {
            while !work.is_idle() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        // Released once the worker is idle; a loaded CI runner can take
        // longer than a moment to get there.
        assert!(
            queues
                .acquire(ChatApp::Claude.profile(), Duration::from_secs(2))
                .await
                .is_ok()
        );
        assert!(locks.holder("Claude").is_none());
    }

    #[tokio::test]
    async fn background_scan_sees_only_the_held_provider_as_busy() {
        let queues = ProviderQueues::default();
        assert!(!queues.busy("codex") && !queues.busy("claude"));
        let held = queues
            .clone()
            .acquire(ChatApp::ChatGpt.profile(), Duration::from_secs(1))
            .await
            .unwrap();
        assert!(queues.busy("codex"), "a clone shares the operation's queue");
        assert!(!queues.busy("claude") && !queues.busy("deepseek"));
        let deepseek = queues
            .clone()
            .acquire(&muster_agent::profile::DEEPSEEK_APP, Duration::from_secs(1))
            .await
            .unwrap();
        assert!(
            queues.busy("deepseek"),
            "DeepSeek Harness has its own queue"
        );
        assert!(!queues.busy("unknown"));
        drop(deepseek);
        drop(held);
        assert!(!queues.busy("codex"));
    }
    #[tokio::test]
    async fn provider_queues_are_fifo_and_other_providers_and_hosts_are_independent() {
        let host = Arc::new(ProviderQueues::default());
        let first = host
            .acquire(ChatApp::Claude.profile(), Duration::from_secs(1))
            .await
            .unwrap();
        let (started, mut starts) = tokio::sync::mpsc::channel(2);
        let (finished, mut order) = tokio::sync::mpsc::channel(2);
        for index in 0..2 {
            let host = host.clone();
            let started = started.clone();
            let finished = finished.clone();
            tokio::spawn(async move {
                let next = host.acquire(ChatApp::Claude.profile(), Duration::from_secs(1));
                tokio::pin!(next);
                tokio::select! { biased;
                    _ = &mut next => panic!("same provider must wait"),
                    _ = async {} => {}
                }
                started.send(index).await.unwrap();
                let _guard = next.await.unwrap();
                finished.send(index).await.unwrap();
            });
            assert_eq!(starts.recv().await, Some(index));
        }
        let other_provider = host
            .acquire(ChatApp::ChatGpt.profile(), Duration::from_millis(50))
            .await
            .unwrap();
        let other_host = ProviderQueues::default();
        let other_host_guard = other_host
            .acquire(ChatApp::Claude.profile(), Duration::from_millis(50))
            .await
            .unwrap();
        assert!(matches!(
            host.acquire(ChatApp::Claude.profile(), Duration::from_millis(20))
                .await,
            Err(crate::Error::Timeout(_))
        ));
        drop(first);
        assert_eq!(order.recv().await, Some(0));
        assert_eq!(order.recv().await, Some(1));
        // A timed-out waiter must never run later or retain the provider.
        let _again = host
            .acquire(ChatApp::Claude.profile(), Duration::from_millis(50))
            .await
            .unwrap();
        drop((other_provider, other_host_guard));
    }
}

/// Opt-in installed checks report counts only. Never create, open or send a conversation.
#[cfg(all(test, target_os = "macos"))]
#[tokio::test]
#[ignore = "requires the installed ChatGPT desktop catalog"]
async fn installed_dots_catalog_read_only() {
    let config = muster_agent::AgentConfig::default();
    let mut source = muster_agent::chat_catalog::LocalCatalog::default();
    let home = config.codex_home.expect("ChatGPT home");
    let chats = source.read_home(&home).unwrap();
    let agent = AgentService::start(muster_agent::AgentConfig {
        codex_home: Some(home),
        claude_home: None,
        deepseek_home: None,
        claude_desktop: None,
        ..Default::default()
    });
    let dots = agent.local_dots().unwrap();
    assert_eq!(dots.len(), 1);
    assert!(muster_agent::desktop_chat::is_dot_home(&dots[0].id));
    assert!(dots.iter().all(muster_agent::desktop_chat::is_dot));
    assert!(dots.iter().all(|dot| {
        let id = muster_agent::desktop_chat::dot_id(&dot.id).unwrap();
        let ordinary = format!("codex-chat-{id}");
        !chats.chats.iter().any(|chat| chat.id == ordinary)
    }));
    println!(
        "Installed catalog: {} Dots and {} chats",
        dots.len(),
        chats.chats.len()
    );
}

#[cfg(all(test, target_os = "macos"))]
#[tokio::test]
#[ignore = "requires installed Orca"]
async fn installed_orca_rpc_read_only() {
    use muster_agent::orca_ide;
    // Orca's control is always on (ADR 0011); this test only reads.
    let host = SignedApp::new(muster_core::apps::app("orca-ide").unwrap().requirement());
    let agent = AgentService::start(muster_agent::AgentConfig {
        codex_home: None,
        claude_home: None,
        deepseek_home: None,
        claude_desktop: None,
        orca: orca_ide::Settings {
            home: orca_ide::store::home(),
        },
        ..Default::default()
    });
    let link = agent
        .app_links()
        .into_iter()
        .find(|(p, _)| *p == orca_ide::PROVIDER)
        .unwrap()
        .1;
    link.clone().refresh(&agent, &host);
    link.as_any()
        .downcast::<orca_ide::live::Bridge>()
        .unwrap()
        .serving()
        .unwrap();
    let rows = agent.list(Some(orca_ide::PROVIDER), 0);
    println!("Verified Orca RPC: {} local chats", rows.len());
    if let Some(row) = rows.first() {
        let (messages, _) = agent.messages(&row.id, 10, None).await.unwrap();
        println!("Read {} messages", messages.len());
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn a_passed_signature_check_stands_only_for_that_launch_and_a_minute() {
    let host = SignedApp::new(String::new());
    let now = std::time::Instant::now();
    assert!(!host.recently_passed(7, 100, now));
    host.remember(7, 100, now);
    assert!(host.recently_passed(7, 100, now + std::time::Duration::from_secs(59)));
    // A reused pid is another launch; another pid is another process.
    assert!(!host.recently_passed(7, 101, now));
    assert!(!host.recently_passed(8, 100, now));
    assert!(!host.recently_passed(7, 100, now + SIGNATURE_RECHECK));
}
