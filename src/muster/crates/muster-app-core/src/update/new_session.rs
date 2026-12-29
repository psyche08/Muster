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
    /// Separate from browsing so navigating folders cannot cancel a refresh.
    pub places_seq: u64,
    pub places_loading: bool,
    pub places_error: String,
    pub places: Vec<app::NewSessionPlace>,
    pub choices: Vec<v1::CreationModel>,
    pub gateways: Vec<v1::GatewayOption>,
    pub gateway_error: String,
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

fn place_kind(provider: &str) -> &'static str {
    match provider {
        "codex" => "project",
        "claude" => "environment",
        "orca-ide" | "deepseek" => "workspace",
        id if ORCA_TARGETS.contains(&id) => "workspace",
        _ => "recent",
    }
}

fn registered(provider: &str, places: Vec<v1::DirectoryPlace>) -> Vec<app::NewSessionPlace> {
    let mut seen = std::collections::HashSet::new();
    places
        .into_iter()
        .filter(|p| {
            p.provider == provider
                && p.kind == place_kind(provider)
                && !p.path.is_empty()
                && seen.insert(p.path.clone())
        })
        .map(|p| app::NewSessionPlace {
            kind: p.kind,
            name: p.name,
            path: p.path,
            detail: if provider == "codex" {
                t!(new_session::CODEX_PROJECT)
            } else {
                t!(new_session::CLAUDE_ENVIRONMENT)
            },
        })
        .collect()
}

fn recent(provider: &str, mut sessions: Vec<v1::AgentSession>) -> Vec<app::NewSessionPlace> {
    sessions.sort_by_key(|s| std::cmp::Reverse(s.updated_unix));
    let mut seen = std::collections::HashSet::new();
    sessions
        .into_iter()
        .filter(|s| {
            s.provider == provider
                && !s.cwd.is_empty()
                && !(provider == "deepseek" && s.launch == "orca-dsh")
                && seen.insert(s.cwd.clone())
        })
        .take(RECENT)
        .map(|s| app::NewSessionPlace {
            kind: "recent".into(),
            name: folder_name(&s.cwd),
            path: s.cwd,
            detail: t!(new_session::RECENT),
        })
        .collect()
}

#[derive(Default)]
pub(crate) struct SessionPlaces {
    pub places: Vec<app::NewSessionPlace>,
    pub choices: Vec<v1::CreationModel>,
    pub gateways: Vec<v1::GatewayOption>,
    pub gateway_error: String,
}

async fn fetch_places(client: &Client, selected: &str) -> Result<SessionPlaces, Error> {
    if matches!(selected, "codex" | "claude") {
        let Resp::DirectoryList(list) = unary(
            client,
            Req::DirectoryList(v1::DirectoryListRequest {
                places: true,
                places_provider: selected.into(),
                ..Default::default()
            }),
        )
        .await?
        else {
            return Err(unexpected());
        };
        return Ok(SessionPlaces {
            places: registered(selected, list.places),
            gateways: Vec::new(),
            gateway_error: String::new(),
            choices: if selected == "codex" {
                list.creation_models
            } else {
                Vec::new()
            },
        });
    }
    // Named Orca agents can use any Orca workspace. Standalone DSH is separate.
    let provider = if ORCA_TARGETS.contains(&selected) {
        "orca-ide"
    } else {
        selected
    };
    let Resp::AgentSessions(page) = unary(
        client,
        Req::AgentList(v1::AgentListRequest {
            provider: provider.into(),
            limit: 100,
            ..Default::default()
        }),
    )
    .await?
    else {
        return Err(unexpected());
    };
    Ok(SessionPlaces {
        places: recent(provider, page.sessions),
        ..Default::default()
    })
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
    if provider == "codex" || provider == "claude" {
        if provider == "codex"
            && state.new_session.device_id == device
            && state.new_session.provider == provider
            && !state.new_session.choices.is_empty()
        {
            return state
                .new_session
                .choices
                .iter()
                .map(|c| c.name.clone())
                .collect();
        }
        return state
            .new_session
            .models
            .get(&(device.to_owned(), provider.to_owned()))
            .cloned()
            .unwrap_or_default();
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

fn default_efforts(provider: &str, device: &str, state: &State) -> Vec<String> {
    let mut names = Vec::new();
    if provider == "codex"
        && state.new_session.device_id == device
        && state.new_session.provider == provider
    {
        for choice in &state.new_session.choices {
            for level in &choice.efforts {
                if !names.contains(level) {
                    names.push(level.clone());
                }
            }
        }
    }
    if !names.is_empty() {
        return names;
    }
    let levels: &[&str] = match provider {
        "codex" => &["Light", "Standard", "Extended", "Extra High", "Ultra"], // i18n: exact provider AX labels
        "claude" => &["Low", "Medium", "High", "Extra", "Max"],
        _ => &[],
    };
    levels.iter().map(|s| s.to_string()).collect()
}

pub(crate) fn view(state: &State) -> app::NewSessionView {
    let devices = devices(state);
    let device_id = chosen_device(state, &devices);
    let provider = chosen_provider(state, devices.iter().find(|d| d.device_id == device_id));
    let current =
        state.new_session.device_id == device_id && state.new_session.provider == provider;
    let browser = if current && state.new_session.browser.device_id == device_id {
        state.new_session.browser.clone()
    } else {
        app::NewSessionBrowser::default()
    };
    app::NewSessionView {
        auto_translation: translation::switch(state, &device_id, &provider, None),
        place_kind: place_kind(&provider).into(),
        places: if current {
            state.new_session.places.clone()
        } else {
            Vec::new()
        },
        places_loading: current && state.new_session.places_loading,
        places_error: if current {
            state.new_session.places_error.clone()
        } else {
            String::new()
        },
        fixed_target: fixed(&provider),
        requires_unlocked: fixed(&provider) || provider == "orca-ide",
        selects_orca_agent: provider == "orca-ide",
        model_choices: if current {
            state.new_session.choices.clone()
        } else {
            Vec::new()
        },
        gateways: if current {
            state.new_session.gateways.clone()
        } else {
            Vec::new()
        },
        gateway_error: if current {
            state.new_session.gateway_error.clone()
        } else {
            String::new()
        },
        efforts: default_efforts(&provider, &device_id, state),
        models: models(state, &device_id, &provider),
        can_browse: !device_id.is_empty() && can_browse(state, &device_id),
        creating: state.agents.creating || state.agents.native_creating,
        browser: Some(browser),
        devices,
        device_id,
        provider,
    }
}

/// Open, change target or refresh. Never reuse another selection's response.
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
    let provider = chosen_provider(state, devices.iter().find(|d| d.device_id == device));
    translation::refresh(state, ctx, &device, &provider);
    let load = !provider.is_empty()
        && (!matches!(provider.as_str(), "codex" | "claude") || can_browse(state, &device));
    let form = &mut state.new_session;
    form.device_id = device.clone();
    form.provider = provider.clone();
    form.browse_seq += 1;
    form.browser = Default::default();
    form.places_seq += 1;
    form.places.clear();
    form.choices.clear();
    form.gateways.clear();
    form.gateway_error.clear();
    form.places_error.clear();
    form.places_loading = load;
    if !load {
        return;
    }
    let seq = form.places_seq;
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    spawn(ctx, async move {
        let result = async {
            let client = backend.client_for(&device, &self_id).await?;
            if let Some(cli) = muster_core::apps::native_cli(&provider) {
                let mut data = fetch_places(&client, &provider).await.unwrap_or_default();
                let options = async {
                    let Resp::DeviceInfo(info) =
                        unary(&client, Req::DeviceInfo(v1::DeviceInfoRequest {})).await?
                    else {
                        return Err(unexpected());
                    };
                    if !info.services.iter().any(|s| s == muster_proto::CLI_GATEWAY) {
                        return Err(Error::Unavailable(t!(cli::UPDATE_FOR_GATEWAY).into()));
                    }
                    let Resp::GatewayOptions(o) = unary(
                        &client,
                        Req::GatewayOptions(v1::GatewayOptionsRequest {
                            agent: cli.agent.into(),
                        }),
                    )
                    .await?
                    else {
                        return Err(unexpected());
                    };
                    Ok(o.choices)
                }
                .await;
                match options {
                    Ok(list) => data.gateways = list,
                    Err(e) => data.gateway_error = e.shown(),
                }
                Ok(data)
            } else {
                fetch_places(&client, &provider).await
            }
        }
        .await;
        Msg::NewSessionPlaces { seq, result }
    });
}

pub(super) fn refreshed(state: &mut State, seq: u64, result: Result<SessionPlaces, Error>) {
    let form = &mut state.new_session;
    if seq != form.places_seq {
        return;
    }
    form.places_loading = false;
    match result {
        Ok(data) => {
            form.places = data.places;
            form.choices = data.choices;
            form.gateways = data.gateways;
            form.gateway_error = data.gateway_error;
        }
        Err(error) => form.places_error = error.shown(),
    }
}

pub(super) fn browse(state: &mut State, ctx: &Ctx, b: app::NewSessionBrowse) {
    let device = b.device_id;
    let path = b.path;
    if state.new_session.device_id != device
        || !can_browse(state, &device)
        || !devices(state).iter().any(|d| d.device_id == device)
    {
        return;
    }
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
                Req::DirectoryList(v1::DirectoryListRequest {
                    path,
                    ..Default::default()
                }),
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
        Ok(list) => {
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
    let mut gateway_version = String::new();
    if c.retired_gateway || !c.gateway_handle.is_empty() {
        let Some(choice) = state.new_session.gateways.iter().find(|g| {
            !c.retired_gateway
                && !g.handle.is_empty()
                && g.handle == c.gateway_handle
                && c.device_id == state.new_session.device_id
                && c.provider == state.new_session.provider
                && c.model.is_empty()
                && provider.kind != "app"
        }) else {
            state.toast(t!(cli::UPDATE_FOR_GATEWAY), true);
            return;
        };
        gateway_version = choice.version.clone();
    }
    state.new_session.device_id = c.device_id.clone();
    state.new_session.provider = c.provider.clone();
    let directory = c.directory.trim().to_owned();
    let model = c.model.trim().to_owned();
    let effort = c.effort.trim();
    if !effort.is_empty() && !matches!(c.provider.as_str(), "codex" | "claude") {
        state.toast(t!(new_session::CHOOSE_DEVICE_PROVIDER), true);
        return;
    }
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
                auto_translation: c.auto_translation,
                model: choice.into(),
                effort: effort.to_owned(),
            },
        );
    } else {
        cli::create(
            state,
            ctx,
            app::OrcaCreate {
                device_id: c.device_id,
                directory,
                agent: c.provider,
                retired_model: String::new(),
                gateway_handle: c.gateway_handle,
                gateway_version,
                model,
            },
            c.auto_translation,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_session_scopes_registered_places_and_recent_workspaces() {
        let folder = |provider: &str, kind: &str| v1::DirectoryPlace {
            provider: provider.into(),
            kind: kind.into(),
            name: provider.into(),
            path: format!("/srv/{provider}"),
        };
        let all = vec![
            folder("codex", "project"),
            folder("claude", "environment"),
            folder("codex", "project"),
        ];
        let projects = registered("codex", all.clone());
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].path, "/srv/codex");
        assert_eq!(registered("claude", all)[0].path, "/srv/claude");
        let row = |provider: &str, launch: &str, cwd: &str, updated_unix| v1::AgentSession {
            provider: provider.into(),
            launch: launch.into(),
            cwd: cwd.into(),
            updated_unix,
            ..Default::default()
        };
        let rows = vec![
            row("deepseek", "orca-dsh", "/work/hosted", 7),
            row("deepseek", "", "/work/first", 1),
            row("deepseek", "", "/work/second", 2),
            row("deepseek", "", "/work/first", 3),
            row("orca-ide", "orca-codex", "/work/third", 4),
            row("codex-cli", "", "/work/cli", 8),
        ];
        let names = |provider| {
            recent(provider, rows.clone())
                .into_iter()
                .map(|p| p.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names("deepseek"), ["first", "second"]);
        assert_eq!(names("orca-ide"), ["third"]);
        assert_eq!(names("codex-cli"), ["cli"]);
        assert_eq!(place_kind("orca-dsh"), "workspace");
    }
}
