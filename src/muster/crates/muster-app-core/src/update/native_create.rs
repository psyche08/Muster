//! A new desktop (Code mode) session in the provider's own app on a Mac,
//! started by its first message (ADR 0007). It is one ledgered operation on
//! that Mac, run through Locked Use when the Mac is locked, so it goes
//! through `op_request_from` and settles as OpDone("native_create").
use super::*;
use crate::daemon_text::Shown;
use muster_i18n::t;

/// The desktop apps a session can be created in, in the order offered:
/// the registry's answer, so an app joins by its driver saying so.
pub(crate) fn apps() -> Vec<&'static str> {
    muster_agent::route::creatable()
}

/// The apps offered on the Mac `device`: Orca only where the Mac says Orca
/// keeps its data there, since most Macs have no Orca (ADR 0011).
pub(crate) fn apps_on(state: &State, device: &str) -> Vec<&'static str> {
    let offers = |service: &str| {
        crate::render::host_services(state, device)
            .is_some_and(|(_, s)| s.iter().any(|x| x == service))
    };
    apps()
        .into_iter()
        .filter(|app| match *app {
            "orca-ide" => offers(muster_proto::ORCA_IDE_CREATE),
            "deepseek" => offers(muster_proto::DSH_CREATE),
            _ => true,
        })
        .collect()
}

/// The members a desktop session can be created on, judged by what each last
/// reported: a Windows PC is not offered while it reconnects either.
pub(crate) fn hosts(state: &State) -> Vec<v1::MemberView> {
    state
        .reachable_service_devices()
        .into_iter()
        .filter(|m| {
            let platform = if m.is_self {
                state.self_info.as_ref().map(|i| i.platform.as_str())
            } else {
                crate::render::host_services(state, &m.device_id).map(|(platform, _)| platform)
            };
            m.kind == "desktop" && platform.is_none_or(|p| p.is_empty() || p == "macos")
        })
        .collect()
}

pub(super) fn create(state: &mut State, ctx: &Ctx, input: app::NativeCreate) {
    if state.agents.native_creating {
        return;
    }
    let directory = input.directory.trim().to_owned();
    if !hosts(state).iter().any(|m| m.device_id == input.device_id)
        || !apps_on(state, &input.device_id).contains(&input.provider.as_str())
        || !directory.starts_with('/')
        || input.prompt.trim().is_empty()
    {
        state.toast(t!(native::CHOOSE_HOST_APP_DIRECTORY_MESSAGE), true);
        return;
    }
    // A Mac that cannot choose would ignore the model (for Orca, the agent)
    // and use its own.
    let choice = if input.provider == "orca-ide" {
        muster_proto::ORCA_AGENT_CREATE
    } else {
        "agent.native_create.options.v1"
    };
    if (!input.model.trim().is_empty() || !input.effort.trim().is_empty())
        && crate::render::host_services(state, &input.device_id)
            .is_some_and(|(_, services)| !services.iter().any(|s| s == choice))
    {
        state.toast(t!(native::UPDATE_FOR_MODEL_CHOICE), true);
        return;
    }
    state.agents.native_creating = true;
    // Kept until the Mac answers: a refusal leaves it to correct and resubmit.
    state.agents.native_create_draft = Some(app::NativeCreate {
        directory: directory.clone(),
        ..input.clone()
    });
    if !translation::intercept_first(state, ctx, &input) {
        dispatch(state, ctx, input);
    }
}

pub(super) fn dispatch(state: &mut State, ctx: &Ctx, input: app::NativeCreate) {
    let directory = input.directory.trim().to_owned();
    let (model, orca_agent) = if input.provider == "orca-ide" {
        (String::new(), input.model)
    } else {
        (input.model, String::new())
    };
    let request = v1::AgentNativeCreateRequest {
        op_id: state.op_id(),
        provider: input.provider,
        directory,
        prompt: input.prompt,
        // Empty keeps the Mac app's current choice (ADRs 0007 and 0020).
        model,
        orca_agent,
        effort: input.effort,
    };
    super::operations::op_request_from(
        state,
        ctx,
        "native_create",
        input.device_id,
        Req::AgentNativeCreate(request),
        None,
    );
}

/// Authorization ended before the creation was sent: nothing was created.
pub(super) fn not_dispatched(state: &mut State, what: &str) {
    if what == "native_create" {
        state.agents.native_creating = false;
    }
}

/// The Mac's answer. Only an applied creation names its session; an unknown
/// one may still have reached the app, so its input is not offered again.
pub(super) fn done(
    state: &mut State,
    ctx: &Ctx,
    device: String,
    result: Result<v1::OpResult, Error>,
) {
    state.agents.native_creating = false;
    let provider = state
        .agents
        .native_create_draft
        .as_ref()
        .map(|d| d.provider.clone())
        .unwrap_or_default();
    use v1::op_result::Status;
    let status = |r: &v1::OpResult| Status::try_from(r.status).unwrap_or(Status::Unknown);
    match result {
        Ok(r)
            if matches!(
                status(&r),
                Status::Applied | Status::Duplicate | Status::UserConfirmed
            ) && !r.result_id.is_empty() =>
        {
            let choice = state
                .agents
                .native_create_draft
                .take()
                .and_then(|d| d.auto_translation);
            let pair = state.translation.first_pair.take();
            translation::created(state, ctx, &device, &provider, &r.result_id, choice, pair);
            open(state, ctx, device, provider, r.result_id);
        }
        Ok(r) if status(&r) == Status::Rejected => {
            state.toast(t!(native::NOT_CREATED, error = r.message), true)
        }
        Ok(r) => {
            state.agents.native_create_draft = None;
            super::agents::load_catalog(state, ctx);
            state.toast(
                if r.message.is_empty() {
                    t!(native::MAY_HAVE_STARTED)
                } else {
                    t!(native::MAY_HAVE_STARTED_WITH, detail = r.message)
                },
                true,
            );
        }
        Err(error) => state.toast(t!(native::NOT_CREATED, error = error), true),
    }
}

/// Opens the created session once its Mac lists it.
fn open(state: &mut State, ctx: &Ctx, device: String, provider: String, session: String) {
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    let network = state.network.as_ref().map(|n| n.network_id.clone());
    spawn(ctx, async move {
        let result = async {
            let client = backend.client_for(&device, &self_id).await?;
            let Resp::AgentSessions(page) = unary(
                &client,
                Req::AgentList(v1::AgentListRequest {
                    provider,
                    limit: 100,
                    ..Default::default()
                }),
            )
            .await?
            else {
                return Err(unexpected());
            };
            let mut found = page
                .sessions
                .into_iter()
                .find(|s| s.id == session)
                .ok_or_else(|| Error::Unavailable(t!(native::CREATED_APPEARS_SHORTLY).into()))?;
            found.device_id = device.clone();
            Ok(found)
        }
        .await;
        Msg::NativeCreated {
            network,
            device,
            result,
        }
    });
}

pub(super) fn opened(
    state: &mut State,
    ctx: &Ctx,
    network: Option<String>,
    device: String,
    result: Result<v1::AgentSession, Error>,
) {
    if state.network.as_ref().map(|n| n.network_id.clone()) != network {
        return;
    }
    super::agents::load_catalog(state, ctx);
    match result {
        Ok(session) => super::agents::show_chat(state, ctx, device, session),
        Err(error) => state.toast(error.shown(), false),
    }
}
