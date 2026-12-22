//! The one new-session form (ADR 0020). It lists every provider a device can
//! start a session in — the native CLIs anywhere Muster runs them, the
//! desktop apps on a Mac — and routes the creation to the CLI or the app
//! path that already exists (`cli::create`, `native_create::create`). The
//! shell keeps only what is typed; the choices, places, model suggestions
//! and folder listing are this module's.
use super::*;
use crate::daemon_text::Shown;
use muster_i18n::t;
use std::collections::HashMap;

/// What the form remembers between renders.
#[derive(Default)]
pub struct NewSessionState {
    pub device_id: String,
    pub provider: String,
    pub browser: app::NewSessionBrowser,
    /// The latest listing request; an older answer is dropped.
    pub browse_seq: u64,
    /// Projects and environments each device reported.
    pub places: HashMap<String, Vec<v1::DirectoryPlace>>,
    /// Model names each (device, provider) offered when a session's options
    /// were read, as suggestions for the next session there.
    pub models: HashMap<(String, String), Vec<String>>,
}

/// Claude Code's own model aliases, offered until a catalog is read.
const CLAUDE_ALIASES: [&str; 3] = ["opus", "sonnet", "haiku"];
/// Recent folders shown per device.
const RECENT: usize = 8;

fn cli_providers(state: &State, device: &str) -> Vec<app::NewSessionProvider> {
    let services = crate::render::host_services(state, device).map(|(_, s)| s);
    muster_core::apps::NATIVE_CLIS
        .iter()
        .filter(|cli| {
            // A host this client has not heard from may still have it;
            // creation checks again before it sends anything.
            services.is_none_or(|s| {
                s.iter()
                    .any(|x| x == "agent.orca.v1" || *x == format!("agent.{}.v1", cli.provider))
            })
        })
        .map(|cli| app::NewSessionProvider {
            id: cli.provider.into(),
            label: cli.label.into(),
            kind: "cli".into(),
            needs_prompt: false,
        })
        .collect()
}

fn app_label(provider: &str) -> String {
    let name = match provider {
        "claude" => "Claude",
        "codex" => "Codex",
        "orca-ide" => "Orca",
        "deepseek" => "DSH",
        other => other,
    };
    t!(new_session::APP_LABEL, name = name)
}

// The menu IDs are local shortcuts. Only a canonical provider participates
// in access checks, the operation ledger and the new session's identity.
const ORCA_TARGETS: &[&str] = &["orca-codex", "orca-claude", "orca-dsh", "orca-agent"];

fn orca_id(name: &str) -> &str {
    match name {
        "orca-agent" => name,
        _ => name.strip_prefix("orca-").unwrap_or(name),
    }
}

fn fixed(provider: &str) -> bool {
    provider == "deepseek" || ORCA_TARGETS.contains(&provider)
}

fn native_target<'a>(provider: &'a str, choice: &'a str) -> Option<(&'a str, &'a str)> {
    match provider {
        "deepseek" => Some(("deepseek", "")),
        id if ORCA_TARGETS.contains(&id) => Some(("orca-ide", orca_id(id))),
        "orca-ide" if choice == "orca-" => None,
        "orca-ide" => Some(("orca-ide", orca_id(choice))),
        _ => Some((provider, choice)),
    }
}

/// Every device a session can be created on, this one first, each with the
/// providers it offers.
pub(crate) fn devices(state: &State) -> Vec<app::NewSessionDevice> {
    let mac_hosts: Vec<String> = native_create::hosts(state)
        .into_iter()
        .map(|m| m.device_id)
        .collect();
    let mut devices: Vec<app::NewSessionDevice> = state
        .reachable_service_devices()
        .into_iter()
        .filter_map(|m| {
            let mut providers = cli_providers(state, &m.device_id);
            if mac_hosts.contains(&m.device_id) {
                let apps = native_create::apps_on(state, &m.device_id);
                for id in apps {
                    let mut add = |id: &str, label: String| {
                        providers.push(app::NewSessionProvider {
                            id: id.into(),
                            label,
                            kind: "app".into(),
                            needs_prompt: true,
                        })
                    };
                    add(id, app_label(id));
                    if id == "orca-ide"
                        && crate::render::host_services(state, &m.device_id).is_some_and(
                            |(_, s)| s.iter().any(|x| x == muster_proto::ORCA_AGENT_CREATE),
                        )
                    {
                        for target in ORCA_TARGETS {
                            add(target, (*target).into());
                        }
                    }
                }
            }
            (!providers.is_empty()).then_some(app::NewSessionDevice {
                device_id: m.device_id,
                name: m.name,
                is_self: m.is_self,
                providers,
            })
        })
        .collect();
    devices.sort_by(|a, b| {
        (!a.is_self, a.name.to_lowercase()).cmp(&(!b.is_self, b.name.to_lowercase()))
    });
    devices
}

/// The device the form shows: the one chosen, else the catalog's, else this
/// one, else the first.
fn chosen_device(state: &State, devices: &[app::NewSessionDevice]) -> String {
    let has = |id: &str| devices.iter().any(|d| d.device_id == id);
    [
        state.new_session.device_id.as_str(),
        state.agents.device_id.as_str(),
    ]
    .into_iter()
    .find(|id| !id.is_empty() && *id != "*" && has(id))
    .map(str::to_owned)
    .or_else(|| devices.first().map(|d| d.device_id.clone()))
    .unwrap_or_default()
}

fn chosen_provider(state: &State, device: Option<&app::NewSessionDevice>) -> String {
    let Some(device) = device else {
        return String::new();
    };
    if device
        .providers
        .iter()
        .any(|p| p.id == state.new_session.provider)
    {
        return state.new_session.provider.clone();
    }
    device
        .providers
        .first()
        .map(|p| p.id.clone())
        .unwrap_or_default()
}

fn can_browse(state: &State, device: &str) -> bool {
    crate::render::host_services(state, device)
        .is_none_or(|(_, s)| s.iter().any(|x| x == muster_proto::AGENT_DIRECTORIES))
}

/// Folders sessions on `device` ran in, most recent first, then the
/// device's projects and environments.
fn places(state: &State, device: &str) -> Vec<app::NewSessionPlace> {
    let mut sessions: Vec<&v1::AgentSession> = state
        .agents
        .sections
        .iter()
        .flat_map(|s| s.rows.iter().filter_map(|r| r.session.as_ref()))
        .chain(state.agents.sessions.iter())
        .filter(|s| s.device_id == device && !s.cwd.is_empty())
        .collect();
    sessions.sort_by_key(|s| std::cmp::Reverse(s.updated_unix));
    let mut out: Vec<app::NewSessionPlace> = Vec::new();
    for s in sessions {
        if out.len() == RECENT {
            break;
        }
        if out.iter().any(|p| p.path == s.cwd) {
            continue;
        }
        out.push(app::NewSessionPlace {
            kind: "recent".into(),
            name: folder_name(&s.cwd),
            path: s.cwd.clone(),
            detail: t!(new_session::RECENT),
        });
    }
    for p in state.new_session.places.get(device).into_iter().flatten() {
        out.push(app::NewSessionPlace {
            kind: p.kind.clone(),
            name: p.name.clone(),
            path: p.path.clone(),
            detail: match (p.provider.as_str(), p.kind.as_str()) {
                ("codex", "project") => t!(new_session::CODEX_PROJECT),
                ("claude", "environment") => t!(new_session::CLAUDE_ENVIRONMENT),
                (provider, kind) => format!("{provider} {kind}"),
            },
        });
    }
    out
}

fn folder_name(path: &str) -> String {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or(path)
        .to_owned()
}

fn models(state: &State, device: &str, provider: &str) -> Vec<String> {
    if fixed(provider) {
        return Vec::new();
    }
    if provider == "orca-ide" {
        return [
            "dsh",
            "codex",
            "claude",
            "claude-agent-teams",
            "opencode",
            "gemini",
            "antigravity",
            "cursor",
            "orca",
            "orca-agent",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
    }
    let seen = state
        .new_session
        .models
        .get(&(device.to_owned(), provider.to_owned()))
        .or_else(|| {
            state
                .new_session
                .models
                .iter()
                .find(|((_, p), _)| p == provider)
                .map(|(_, names)| names)
        });
    match seen {
        Some(names) => names.clone(),
        None if provider == "claude-cli" => CLAUDE_ALIASES.iter().map(|m| (*m).into()).collect(),
        None => Vec::new(),
    }
}

pub(crate) fn view(state: &State) -> app::NewSessionView {
    let devices = devices(state);
    let device_id = chosen_device(state, &devices);
    let provider = chosen_provider(state, devices.iter().find(|d| d.device_id == device_id));
    let browser = if state.new_session.browser.device_id == device_id {
        state.new_session.browser.clone()
    } else {
        app::NewSessionBrowser::default()
    };
    app::NewSessionView {
        places: places(state, &device_id),
        fixed_target: fixed(&provider),
        requires_unlocked: fixed(&provider) || provider == "orca-ide",
        selects_orca_agent: provider == "orca-ide",
        models: models(state, &device_id, &provider),
        can_browse: !device_id.is_empty() && can_browse(state, &device_id),
        creating: state.agents.creating || state.agents.native_creating,
        browser: Some(browser),
        devices,
        device_id,
        provider,
    }
}

/// The form opened, or its device or provider changed. A device's folders
/// and places are listed the first time it is shown.
pub(super) fn select(state: &mut State, ctx: &Ctx, s: app::NewSessionSelect) {
    if !s.device_id.is_empty() {
        state.new_session.device_id = s.device_id;
    } else if s.provider.is_empty() && !matches!(state.agents.device_id.as_str(), "" | "*") {
        // Opening the form starts on the device the Agents screen shows.
        state.new_session.device_id = state.agents.device_id.clone();
    }
    if !s.provider.is_empty() {
        state.new_session.provider = s.provider;
    }
    let devices = devices(state);
    let device = chosen_device(state, &devices);
    if device.is_empty() || !can_browse(state, &device) {
        return;
    }
    let listed = state.new_session.browser.device_id == device
        && (state.new_session.browser.loading || !state.new_session.browser.path.is_empty());
    if !listed {
        list(state, ctx, device, String::new(), true);
    }
}

pub(super) fn browse(state: &mut State, ctx: &Ctx, b: app::NewSessionBrowse) {
    if !devices(state).iter().any(|d| d.device_id == b.device_id) {
        return;
    }
    let places = !state.new_session.places.contains_key(&b.device_id);
    list(state, ctx, b.device_id, b.path, places);
}

fn list(state: &mut State, ctx: &Ctx, device: String, path: String, places: bool) {
    state.new_session.browse_seq += 1;
    let seq = state.new_session.browse_seq;
    let previous = std::mem::take(&mut state.new_session.browser);
    state.new_session.browser = app::NewSessionBrowser {
        loading: true,
        // The folder stays on screen while its neighbour loads.
        ..if previous.device_id == device {
            app::NewSessionBrowser {
                error: String::new(),
                ..previous
            }
        } else {
            app::NewSessionBrowser {
                device_id: device.clone(),
                ..Default::default()
            }
        }
    };
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    spawn(ctx, async move {
        let result = async {
            let client = backend.client_for(&device, &self_id).await?;
            match unary(
                &client,
                Req::DirectoryList(v1::DirectoryListRequest { path, places }),
            )
            .await?
            {
                Resp::DirectoryList(list) => Ok(list),
                _ => Err(unexpected()),
            }
        }
        .await;
        Msg::NewSessionListed {
            seq,
            device,
            result,
        }
    });
}

pub(super) fn listed(
    state: &mut State,
    seq: u64,
    device: String,
    result: Result<v1::DirectoryList, Error>,
) {
    if seq != state.new_session.browse_seq || state.new_session.browser.device_id != device {
        return;
    }
    let browser = &mut state.new_session.browser;
    browser.loading = false;
    match result {
        Ok(mut list) => {
            if !list.places.is_empty() || !state.new_session.places.contains_key(&device) {
                state
                    .new_session
                    .places
                    .insert(device.clone(), std::mem::take(&mut list.places));
            }
            state.new_session.browser = app::NewSessionBrowser {
                device_id: device,
                path: list.path,
                parent: list.parent,
                home: list.home,
                entries: list.entries,
                truncated: list.truncated,
                loading: false,
                error: String::new(),
            };
        }
        Err(error) => browser.error = error.shown(),
    }
}

/// Keeps the model names a session's options offered, for the form.
pub(super) fn remember_models(
    state: &mut State,
    device: &str,
    provider: &str,
    options: &v1::AgentChatOptions,
) {
    if options.model_fixed || options.models.is_empty() || provider.is_empty() {
        return;
    }
    let names = options
        .models
        .iter()
        .map(|m| m.name.clone())
        .filter(|n| !n.is_empty())
        .collect();
    state
        .new_session
        .models
        .insert((device.to_owned(), provider.to_owned()), names);
}

pub(super) fn create(state: &mut State, ctx: &Ctx, c: app::NewSessionCreate) {
    let devices = devices(state);
    let Some(provider) = devices
        .iter()
        .find(|d| d.device_id == c.device_id)
        .and_then(|d| d.providers.iter().find(|p| p.id == c.provider))
        .cloned()
    else {
        state.toast(t!(new_session::CHOOSE_DEVICE_PROVIDER), true);
        return;
    };
    state.new_session.device_id = c.device_id.clone();
    state.new_session.provider = c.provider.clone();
    let directory = c.directory.trim().to_owned();
    let model = c.model.trim().to_owned();
    if provider.kind == "app" {
        let Some((target, choice)) = native_target(&c.provider, &model) else {
            state.toast(t!(new_session::CHOOSE_DEVICE_PROVIDER), true);
            return;
        };
        native_create::create(
            state,
            ctx,
            app::NativeCreate {
                device_id: c.device_id,
                provider: target.into(),
                directory,
                prompt: c.prompt,
                model: choice.into(),
            },
        );
    } else {
        let (catboss_model, model) = if c.catboss {
            (model, String::new())
        } else {
            (String::new(), model)
        };
        cli::create(
            state,
            ctx,
            app::OrcaCreate {
                device_id: c.device_id,
                directory,
                agent: c.provider,
                catboss_model,
                model,
            },
        );
    }
}
