//! Creation uses the same device route and authenticated RPC as every agent action.
use super::*;
use muster_i18n::t;
pub(super) fn create(
    state: &mut State,
    ctx: &Ctx,
    input: app::OrcaCreate,
    auto_translation: Option<bool>,
) {
    if state.agents.creating {
        return;
    }
    let Some(cli) = muster_core::apps::native_cli_request(&input.agent) else {
        state.toast(t!(cli::CHOOSE_PROVIDER), true);
        return;
    };
    if !state
        .reachable_service_devices()
        .iter()
        .any(|d| d.device_id == input.device_id)
        || input.directory.trim().is_empty()
    {
        state.toast(t!(cli::CHOOSE_DEVICE_AGENT_DIRECTORY), true);
        return;
    }
    state.agents.creating = true;
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    let op_id = state.op_id();
    let network = state.network.as_ref().map(|n| n.network_id.clone());
    spawn(ctx, async move {
        let device = input.device_id;
        let result = async {
            let client = backend.client_for(&device, &self_id).await?;
            let Resp::DeviceInfo(info) =
                unary(&client, Req::DeviceInfo(v1::DeviceInfoRequest {})).await?
            else {
                return Err(unexpected());
            };
            if !input.retired_model.is_empty()
                || input.gateway_handle.is_empty() != input.gateway_version.is_empty()
                || !input.gateway_handle.is_empty() && !input.model.is_empty()
                || !input.gateway_handle.is_empty()
                    && !info.services.iter().any(|s| s == muster_proto::CLI_GATEWAY)
            {
                return Err(Error::Unavailable(t!(cli::UPDATE_FOR_GATEWAY).into()));
            }
            if !input.model.is_empty()
                && !info
                    .services
                    .iter()
                    .any(|s| s == muster_proto::CLI_CREATE_MODEL)
            {
                return Err(Error::Unavailable(t!(cli::UPDATE_FOR_MODEL_CHOICE).into()));
            }
            let capability = format!("agent.{}.v1", cli.provider);
            let specific = info.services.contains(&capability);
            if !specific && !info.services.iter().any(|s| s == "agent.orca.v1") {
                return Err(Error::Unavailable(
                    t!(cli::UPDATE_FOR_SESSION_MANAGER).into(),
                ));
            }
            let request = if !input.gateway_handle.is_empty() {
                Req::GatewayCliCreate(v1::GatewayCliCreateRequest {
                    agent: cli.agent.into(),
                    op_id,
                    directory: input.directory,
                    handle: input.gateway_handle,
                    version: input.gateway_version,
                    ..Default::default()
                })
            } else {
                Req::OrcaCreate(v1::OrcaCreateRequest {
                    op_id,
                    directory: input.directory,
                    agent: if specific { cli.provider } else { cli.agent }.into(),
                    model: input.model,
                    ..Default::default()
                })
            };
            let Resp::OpResult(op) = unary(&client, request).await? else {
                return Err(unexpected());
            };
            if !matches!(
                op.status(),
                v1::op_result::Status::Applied | v1::op_result::Status::Duplicate
            ) {
                return Err(Error::Unavailable(if op.message.is_empty() {
                    t!(cli::CREATION_NOT_CONFIRMED).into()
                } else {
                    op.message.into()
                }));
            }
            let Resp::AgentSessions(page) = unary(
                &client,
                Req::AgentList(v1::AgentListRequest {
                    provider: if specific { cli.provider } else { "orca" }.into(),
                    limit: 1000,
                    ..Default::default()
                }),
            )
            .await?
            else {
                return Err(unexpected());
            };
            let mut session = page
                .sessions
                .into_iter()
                .find(|s| s.id == op.result_id)
                .ok_or_else(|| Error::Unavailable(t!(cli::CREATED_REFRESH_TO_OPEN).into()))?;
            session.device_id = device.clone();
            Ok(session)
        }
        .await;
        Msg::OrcaCreated {
            auto_translation,
            network,
            device,
            result,
        }
    });
}
