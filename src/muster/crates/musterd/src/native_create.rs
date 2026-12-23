//! Local scheduler desktop creation under the same console/provider ownership.
//! One UI submission happens while the console is owned; its receipt is the
//! unique new session whose transcript shows the exact prompt. When that
//! receipt is not seen while the console is owned, `receipt` looks for it
//! later from transcripts alone, never touching the desktop (ADR 0004).
//! DeepSeek Harness is created through Muster's plugin inside it instead,
//! without Accessibility and only on a direct request to an unlocked Mac, in
//! a session named from the operation (ADR 0012). Orca is created through
//! the runtime interface it serves, on the same terms (ADR 0011).
use crate::{Daemon, Error};
use muster_agent::native_options::valid_name;
use muster_proto::v1::{self, response::Resp};
use std::sync::Arc;
use std::time::Duration;

/// How long an unlocked creation waits for its receipt (the legacy RPC).
#[cfg(target_os = "macos")]
const UNLOCKED_RECEIPT: Duration = Duration::from_secs(15);

/// A creation through the app's windows (Codex, Claude): the only kind the
/// scheduler and Locked Use run.
pub(crate) fn validate(r: &v1::AgentNativeCreateRequest) -> Result<(), Error> {
    if through_plugin_app(&r.provider) {
        let label = muster_core::apps::app(&r.provider).map_or("These", |app| app.agent_label);
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::CREATED_ONLY_ON_DIRECT_REQUEST,
            app = label
        )));
    }
    well_formed(r, &["codex", "claude"])
}

fn well_formed(r: &v1::AgentNativeCreateRequest, providers: &[&str]) -> Result<(), Error> {
    if (!r.orca_agent.is_empty()
        && (r.provider != "orca-ide"
            || r.orca_agent.len() > 64
            || !r
                .orca_agent
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')))
        || r.op_id.is_empty()
        || r.prompt.trim().is_empty()
        || r.prompt.len() > 1024 * 1024
        || !providers.contains(&r.provider.as_str())
        || !std::path::Path::new(&r.directory).is_absolute()
    {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::NATIVE_CREATION_REQUIRES_OPERATION_PROVIDER_ABSO
        )));
    }
    if !valid_name(&r.model) || !valid_name(&r.effort) {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::NATIVE_CREATION_MODEL_EFFORT_MUST_NAMES
        )));
    }
    Ok(())
}

/// Whether a creation asks for a model or an effort (ADR 0007).
fn has_options(r: &v1::AgentNativeCreateRequest) -> bool {
    !r.model.is_empty() || !r.effort.is_empty()
}

/// Whether the provider's sessions are created through a local interface
/// its app serves rather than its windows (DeepSeek Harness, ADR 0012;
/// Orca, ADR 0011).
fn through_plugin_app(provider: &str) -> bool {
    muster_agent::route::Route::of_app(provider) == muster_agent::route::Route::Plugin
}

/// The providers whose sessions are created through a local interface.
fn local_interface_providers() -> Vec<&'static str> {
    muster_agent::model::Provider::all()
        .map(|provider| provider.as_str())
        .filter(|provider| through_plugin_app(provider))
        .collect()
}

pub(crate) async fn create(
    daemon: &Arc<Daemon>,
    r: v1::AgentNativeCreateRequest,
) -> Result<Resp, Error> {
    let windows = !through_plugin_app(&r.provider);
    if windows {
        validate(&r)?;
    } else {
        well_formed(&r, &local_interface_providers())?;
        // Neither the plugin's task contract (ADR 0012) nor Orca's launch
        // as Muster uses it (ADR 0011) takes a model or an effort.
        if has_options(&r) {
            let label = muster_core::apps::app(&r.provider).map_or("These", |app| app.agent_label);
            return Err(muster_agent::native_options::create_refused(format!(
                "{label} sessions take no model or effort from Muster"
            ))
            .into());
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = daemon;
        Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::NATIVE_DESKTOP_CREATION_REQUIRES_MACOS
        )))
    }
    #[cfg(target_os = "macos")]
    {
        if (windows && daemon.platform().accessibility() != Some(true))
            || daemon.platform().locked()
        {
            return Err(Error::Unavailable(if windows {
                "Native creation requires an unlocked desktop with Accessibility".into()
            } else {
                "Native creation requires an unlocked desktop".into()
            }));
        }
        let console = daemon
            .locked_use
            .writes
            .clone()
            .try_read_owned()
            .map_err(|_| {
                Error::Conflict(muster_agent::display!(
                    daemon_errors::LOCKED_USE_TRANSACTION_OWNS_CONSOLE
                ))
            })?;
        // Boxed: these state machines are large, and inline they overflow
        // a 2 MiB stack in unoptimized builds.
        Box::pin(owned(daemon, r, UNLOCKED_RECEIPT, Some(console), false)).await
    }
}

/// A creation whose caller already owns the console: a scheduled Locked Use
/// lease, or the scheduler's quiet unlocked path holding the console guard.
/// `receipt` bounds the wait for the receipt inside that ownership; an
/// unseen receipt is an unknown outcome, never a replay.
pub(crate) async fn scheduled(
    daemon: &Arc<Daemon>,
    r: v1::AgentNativeCreateRequest,
    receipt: Duration,
    covered: bool,
) -> Result<Resp, Error> {
    validate(&r)?;
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (daemon, receipt, covered);
        Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::NATIVE_DESKTOP_CREATION_REQUIRES_MACOS
        )))
    }
    #[cfg(target_os = "macos")]
    {
        if daemon.platform().accessibility() != Some(true) {
            return Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::NATIVE_CREATION_REQUIRES_ACCESSIBILITY
            )));
        }
        Box::pin(owned(daemon, r, receipt, None, covered)).await
    }
}

#[cfg(target_os = "macos")]
async fn owned(
    daemon: &Arc<Daemon>,
    r: v1::AgentNativeCreateRequest,
    receipt_budget: Duration,
    console: Option<tokio::sync::OwnedRwLockReadGuard<()>>,
    covered: bool,
) -> Result<Resp, Error> {
    use muster_agent::{control_guard, desktop_lock::LockKind};
    use muster_proto::Message;
    let app = muster_agent::profile::app(&r.provider).unwrap();
    if !daemon
        .policy()
        .read()
        .unwrap()
        .allows_app(app.app.bundle_id)
    {
        return Err(Error::Unauthorized(muster_agent::display!(
            daemon_errors::NATIVE_APP_NOT_ALLOWLISTED
        )));
    }
    let path = std::fs::canonicalize(&r.directory).map_err(|_| {
        Error::Invalid(muster_agent::display!(
            daemon_errors::NATIVE_DIRECTORY_UNAVAILABLE
        ))
    })?;
    if !path.is_dir() {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::NATIVE_DIRECTORY_MUST_DIRECTORY
        )));
    }
    let agent = daemon
        .agent()
        .ok_or_else(|| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::AGENT_SERVICE_UNAVAILABLE
            ))
        })?
        .clone();
    if app.local_interface() {
        return Box::pin(through_plugin(
            daemon,
            r,
            agent,
            path,
            receipt_budget,
            console,
        ))
        .await;
    }
    control_guard::check()?;
    let provider_lock =
        crate::agent_bridge::hold(daemon, app, LockKind::Agent, "create native session").await?;
    let ownership = Arc::new((provider_lock, console));
    let body = r.encode_to_vec();
    let operation = crate::handler::ledgered(
        daemon,
        &r.op_id,
        "agent.native_create",
        &r.provider,
        true,
        &body,
        // A rejected duplicate never enters this scope. The live ledger
        // operation binds the form until the provider assigns a session.
        crate::ax_recovery::guarded(daemon, app.provider(), &r.op_id, "create", async {
            let before: Vec<String> = agent
                .list(None, usize::MAX)
                .into_iter()
                .map(|s| s.id)
                .collect();
            let held = ownership.clone();
            let provider = r.provider.clone();
            let cwd = path.clone();
            let prompt = r.prompt.clone();
            let (model, effort) = (r.model.clone(), r.effort.clone());
            let slot = muster_platform::macos::navigation_restore::current_form();
            let form = control_guard::spawn_blocking_async(
                muster_platform::macos::navigation_restore::track_form(slot, async move {
                    let _held = held;
                    muster_platform::macos::native_create::submit(
                        &provider, &cwd, &prompt, &model, &effort, covered,
                    )
                    .await
                }),
            )
            .await
            .map_err(|e| Error::UnknownOutcome(e.to_string().into()))??;
            let deadline = tokio::time::Instant::now() + receipt_budget;
            loop {
                control_guard::check().map_err(|e| Error::UnknownOutcome(e.to_string().into()))?;
                let mut matches = candidates(&agent, &r.provider, &path, &r.prompt, &before).await;
                if matches.len() == 1
                    && form
                        .visible()
                        .map_err(|e| Error::UnknownOutcome(e.to_string().into()))?
                {
                    let id = matches.remove(0);
                    muster_agent::native_navigation::restore::created(&id);
                    return Ok(id);
                }
                if matches.len() > 1 || tokio::time::Instant::now() >= deadline {
                    return Err(Error::UnknownOutcome(muster_agent::display!(
                        daemon_errors::NATIVE_SUBMISSION_HAS_NO_UNIQUE_RECEIPT
                    )));
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }),
    );
    crate::navigation_restore::run(
        daemon,
        app,
        None,
        covered,
        ownership.clone(),
        Default::default(),
        operation,
    )
    .await
}

/// Creation through the app's local interface. Which interface is decided
/// by the type of the link the app's driver built, never by the provider's
/// name: a link this function does not know creates nothing. An app with
/// no link is answered by what its profile says it would be driven through.
#[cfg(target_os = "macos")]
async fn through_plugin(
    daemon: &Arc<Daemon>,
    r: v1::AgentNativeCreateRequest,
    agent: Arc<muster_agent::AgentService>,
    path: std::path::PathBuf,
    receipt_budget: Duration,
    console: Option<tokio::sync::OwnedRwLockReadGuard<()>>,
) -> Result<Resp, Error> {
    let app = muster_agent::profile::app(&r.provider).unwrap();
    let link = agent
        .app_links()
        .into_iter()
        .find(|(provider, _)| provider.as_str() == r.provider)
        .map(|(_, link)| link.as_any());
    match link {
        Some(link) if link.is::<muster_agent::deepseek_app::Link>() => {
            Box::pin(through_deepseek(
                daemon,
                r,
                agent,
                path,
                receipt_budget,
                console,
            ))
            .await
        }
        Some(link) => match link.downcast::<muster_agent::orca_ide::live::Bridge>() {
            Ok(bridge) => {
                Box::pin(through_orca(
                    daemon,
                    r,
                    agent,
                    bridge,
                    path,
                    receipt_budget,
                    console,
                ))
                .await
            }
            Err(_) => Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::CANNOT_CREATE_FROM_MUSTER,
                app = app.app.agent_label
            ))),
        },
        // The plugin's own path says what is missing.
        None if app.plugin.is_some() => {
            Box::pin(through_deepseek(
                daemon,
                r,
                agent,
                path,
                receipt_budget,
                console,
            ))
            .await
        }
        None => Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::NATIVE_APP_UNAVAILABLE,
            app = app.app.agent_label
        ))),
    }
}

/// Creation through Orca's runtime interface (ADR 0011, section 11): Orca
/// starts a chat in the workspace at the canonical directory, under its own
/// default agent, with the prompt as the first message, and names the
/// session. Nothing is asked of Orca before the link shows a verified
/// launch, so until then the operation stays retryable and unledgered. No
/// window is touched.
#[cfg(target_os = "macos")]
async fn through_orca(
    daemon: &Arc<Daemon>,
    r: v1::AgentNativeCreateRequest,
    agent: Arc<muster_agent::AgentService>,
    bridge: Arc<muster_agent::orca_ide::live::Bridge>,
    path: std::path::PathBuf,
    receipt_budget: Duration,
    console: Option<tokio::sync::OwnedRwLockReadGuard<()>>,
) -> Result<Resp, Error> {
    use muster_agent::orca_ide::create::FirstMessage;
    use muster_agent::{control_guard, desktop_lock::LockKind};
    use muster_proto::Message;
    let app = muster_agent::profile::app(&r.provider).unwrap();
    let cwd = path
        .to_str()
        .ok_or_else(|| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::NATIVE_DIRECTORY_NOT_UTF_8
            ))
        })?
        .to_owned();
    // An Orca that is not running is started hidden, and waited for
    // (ADR 0011).
    let process = bridge.serving_or_start().await?;
    let provider_lock =
        crate::agent_bridge::hold(daemon, app, LockKind::Agent, "create native session").await?;
    let body = r.encode_to_vec();
    crate::handler::ledgered(
        daemon,
        &r.op_id,
        "agent.native_create",
        &r.provider,
        true,
        &body,
        async {
            let held = (provider_lock, console);
            let platform = daemon.platform().clone();
            let (operation, prompt) = (r.op_id.clone(), r.prompt.clone());
            let selected = (!r.orca_agent.is_empty()).then(|| r.orca_agent.clone());
            let launched = control_guard::spawn_blocking(move || {
                let _held = held;
                // The queue may have waited: check the Mac again just
                // before Orca is asked.
                if platform.locked() {
                    return Err(muster_agent::Error::Unavailable(muster_agent::display!(
                        daemon_errors::MAC_NO_LONGER_UNLOCKED_NOTHING_CREATED
                    )));
                }
                bridge.create_as(process, &operation, &cwd, &prompt, selected.as_deref())
            })
            .await
            .map_err(|e| Error::UnknownOutcome(e.to_string().into()))?;
            let launched = match launched {
                Ok(launched) => launched,
                Err(muster_agent::Error::UnknownOutcome(why)) => {
                    return Err(Error::UnknownOutcome(why));
                }
                Err(refused) => return Err(refused.into()),
            };
            let session = launched.session_id;
            match launched.first_message {
                FirstMessage::Journaled(_) => Ok(session),
                // The chat exists, so this is not "nothing happened", and
                // the creation must not be asked for again.
                FirstMessage::NotDelivered => Err(Error::UnknownOutcome(muster_agent::display!(
                    daemon_errors::ORCA_FIRST_MESSAGE_UNDELIVERED,
                    session = session
                ))),
                FirstMessage::Unconfirmed => {
                    // Orca named the session; its journal says whether the
                    // message is in it.
                    let deadline = tokio::time::Instant::now() + receipt_budget;
                    loop {
                        agent.rescan().await;
                        if first_message_is(&agent, &r.provider, &session, &r.prompt).await {
                            return Ok(session);
                        }
                        if tokio::time::Instant::now() >= deadline
                            || control_guard::check().is_err()
                        {
                            return Err(Error::UnknownOutcome(muster_agent::display!(
                                daemon_errors::ORCA_FIRST_MESSAGE_PENDING,
                                session = session
                            )));
                        }
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                }
            }
        },
    )
    .await
}

/// Creation through Muster's plugin inside the app (ADR 0012): the plugin's
/// `task.create.v1` makes the session named from the operation in the
/// canonical directory, then its first message is sent as any prompt is. The
/// receipt is exact, and a retry of the operation can only name the same
/// session. No window is touched.
#[cfg(target_os = "macos")]
async fn through_deepseek(
    daemon: &Arc<Daemon>,
    r: v1::AgentNativeCreateRequest,
    agent: Arc<muster_agent::AgentService>,
    path: std::path::PathBuf,
    receipt_budget: Duration,
    console: Option<tokio::sync::OwnedRwLockReadGuard<()>>,
) -> Result<Resp, Error> {
    use crate::agent_bridge::deepseek_desktop;
    use muster_agent::{control_guard, desktop_lock::LockKind};
    use muster_proto::Message;
    let app = muster_agent::profile::app(&r.provider).unwrap();
    let cwd = path
        .to_str()
        .ok_or_else(|| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::NATIVE_DIRECTORY_NOT_UTF_8
            ))
        })?
        .to_owned();
    let store = agent.deepseek_task_store()?;
    let link = agent.deepseek_link().ok_or_else(|| {
        Error::Unavailable(muster_agent::display!(
            daemon_errors::DEEPSEEK_HARNESS_NOT_SET_UP_MUSTER
        ))
    })?;
    // Before the ledger: while the App, its desktop plugin or the task
    // contract is missing, the operation stays retryable.
    let host = link.task_host()?;
    if !deepseek_desktop(daemon.platform().as_ref(), &host) {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::PLUGIN_NOT_HOSTED_RUNNING_DSH_DESKTOP
        )));
    }
    let provider_lock =
        crate::agent_bridge::hold(daemon, app, LockKind::Agent, "create native session").await?;
    let session = muster_agent::plugin_control::created_session(&r.op_id);
    let body = r.encode_to_vec();
    crate::handler::ledgered(
        daemon,
        &r.op_id,
        "agent.native_create",
        &r.provider,
        true,
        &body,
        async {
            let held = (provider_lock, console);
            let platform = daemon.platform().clone();
            let (named, operation, prompt) = (session.clone(), r.op_id.clone(), r.prompt.clone());
            let created = control_guard::spawn_blocking(move || {
                let _held = held;
                // The queue may have waited: check the Mac and the App again
                // just before the App is touched.
                if platform.locked() || !deepseek_desktop(platform.as_ref(), &host) {
                    return Err(muster_agent::Error::Unavailable(muster_agent::display!(
                        daemon_errors::UNLOCKED_DSH_DESKTOP_APP_NO_LONGER
                    )));
                }
                link.create(&host, &named, &operation, &cwd, &store, &prompt)
            })
            .await
            .map_err(|e| Error::UnknownOutcome(e.to_string().into()))?;
            let created = match created {
                Ok(()) => Ok(session.clone()),
                Err(muster_agent::Error::UnknownOutcome(why)) => Err(Error::UnknownOutcome(why)),
                Err(refused) => return Err(refused.into()),
            };
            // Wait for the app's transcript, which the session's later reads
            // need; an acknowledged creation is applied even before it shows,
            // and an unacknowledged one is applied once it does.
            let deadline = tokio::time::Instant::now() + receipt_budget;
            loop {
                if shows(&agent, &session, &path, &r.prompt).await {
                    return Ok(session);
                }
                if tokio::time::Instant::now() >= deadline || control_guard::check().is_err() {
                    return created;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        },
    )
    .await
}

/// Whether `session` is listed in this directory with the prompt as its
/// first user message.
#[cfg(target_os = "macos")]
async fn shows(
    agent: &Arc<muster_agent::AgentService>,
    session: &str,
    path: &std::path::Path,
    prompt: &str,
) -> bool {
    agent.rescan().await;
    let Some(s) = agent.session(session) else {
        return false;
    };
    std::path::Path::new(&s.cwd) == path
        && first_message_is(agent, &s.provider, session, prompt).await
}

async fn first_message_is(
    agent: &Arc<muster_agent::AgentService>,
    provider: &str,
    session: &str,
    prompt: &str,
) -> bool {
    agent
        .messages(session, 2000, None)
        .await
        .is_ok_and(|(messages, _)| {
            messages.iter().find(|m| m.role == "user").is_some_and(|m| {
                muster_agent::native_runtime::first_prompt_matches(provider, &m.text, prompt)
            })
        })
}

/// New sessions of this provider in this directory, outside `exclude`, whose
/// first user message is exactly the prompt.
async fn candidates(
    agent: &Arc<muster_agent::AgentService>,
    provider: &str,
    path: &std::path::Path,
    prompt: &str,
    exclude: &[String],
) -> Vec<String> {
    agent.rescan().await;
    let mut matches = Vec::new();
    let excluded: std::collections::HashSet<_> = exclude.iter().collect();
    for s in agent.list(None, usize::MAX) {
        if s.provider != provider || s.mode != "code" || excluded.contains(&s.id) {
            continue;
        }
        let actual = std::path::Path::new(&s.cwd);
        if actual != path
            && !(provider == "codex" && agent.codex_project_worktree(path, &s.id, actual))
        {
            continue;
        }
        if first_message_is(agent, provider, &s.id, prompt).await {
            matches.push(s.id)
        }
    }
    matches
}

/// Exclude all existing Codex sessions, including managed worktrees whose
/// project association may only become visible after submission.
pub(crate) fn baseline(daemon: &Daemon, provider: &str, directory: &str) -> Vec<String> {
    let path = std::path::Path::new(directory);
    daemon
        .agent()
        .map(|agent| {
            agent
                .list(None, usize::MAX)
                .into_iter()
                .filter(|s| {
                    s.provider == provider
                        && (provider == "codex" || std::path::Path::new(&s.cwd) == path)
                })
                .map(|s| s.id)
                .collect()
        })
        .unwrap_or_default()
}

/// Read-only receipt lookup after the console is given back: the unique new
/// session (outside `exclude`) whose transcript starts with the exact prompt.
/// `Ok(None)`: not seen yet. More than one match is an integrity anomaly.
pub(crate) async fn receipt(
    daemon: &Daemon,
    r: &v1::AgentNativeCreateRequest,
    exclude: &[String],
) -> Result<Option<String>, Error> {
    let agent = daemon.agent().ok_or_else(|| {
        Error::Unavailable(muster_agent::display!(
            daemon_errors::AGENT_SERVICE_UNAVAILABLE
        ))
    })?;
    let path = std::path::Path::new(&r.directory);
    let mut matches = candidates(agent, &r.provider, path, &r.prompt, exclude).await;
    match matches.len() {
        0 => Ok(None),
        1 => Ok(Some(matches.remove(0))),
        _ => Err(Error::Conflict(muster_agent::display!(
            daemon_errors::MORE_THAN_ONE_NEW_SESSION_SHOWS
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(provider: &str) -> v1::AgentNativeCreateRequest {
        v1::AgentNativeCreateRequest {
            op_id: "op".into(),
            provider: provider.into(),
            directory: std::env::temp_dir().to_string_lossy().into_owned(),
            prompt: "hi".into(),
            ..Default::default()
        }
    }

    /// The scheduler and Locked Use run only the windows path; DeepSeek
    /// Harness is created through its plugin on a direct request alone.
    #[test]
    fn only_window_providers_pass_the_shared_validation() {
        for provider in ["codex", "claude"] {
            validate(&request(provider)).unwrap();
        }
        // The wording names the app, and DeepSeek Harness's is unchanged.
        match validate(&request("deepseek")) {
            Err(Error::Unavailable(why)) => assert_eq!(
                why,
                "DeepSeek Harness sessions are created only on a direct request to an unlocked Mac"
            ),
            other => panic!("{other:?}"),
        }
        match validate(&request("orca-ide")) {
            Err(Error::Unavailable(why)) => assert_eq!(
                why,
                "Orca sessions are created only on a direct request to an unlocked Mac"
            ),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            validate(&request("gemini")),
            Err(Error::Invalid(_))
        ));
    }

    /// Direct creation through a local interface is well formed for every
    /// app on that route and for no other.
    #[test]
    fn local_interface_creation_covers_the_plugin_route() {
        let providers = local_interface_providers();
        assert!(providers.contains(&"deepseek"));
        assert!(providers.contains(&"orca-ide"));
        assert!(!providers.contains(&"codex") && !providers.contains(&"claude"));
        well_formed(&request("orca-ide"), &providers).unwrap();
        assert!(well_formed(&request("claude"), &providers).is_err());
    }

    /// A model or effort is a name exactly as the app shows it; anything
    /// else is refused before the ledger, the console or the app.
    #[test]
    fn only_orca_accepts_an_explicit_agent() {
        let mut r = request("codex");
        r.orca_agent = "dsh".into();
        assert!(validate(&r).is_err());
        r.provider = "orca-ide".into();
        assert!(well_formed(&r, &["orca-ide"]).is_ok());
        r.orca_agent = "dsh --debug".into();
        assert!(well_formed(&r, &["orca-ide"]).is_err());
    }

    #[test]
    fn options_are_exact_short_names() {
        let mut r = request("claude");
        r.model = "Opus 5.5".into();
        r.effort = "High".into();
        validate(&r).unwrap();
        assert!(has_options(&r));
        assert!(!has_options(&request("claude")));
        for (model, effort) in [
            (" Opus 5.5", ""),
            ("", "High\n"),
            (&*"m".repeat(129), ""),
            ("Opus\u{0}5.5", ""),
        ] {
            let r = v1::AgentNativeCreateRequest {
                model: model.into(),
                effort: effort.into(),
                ..request("codex")
            };
            assert!(
                matches!(validate(&r), Err(Error::Invalid(_))),
                "{model:?} {effort:?}"
            );
        }
    }
}
