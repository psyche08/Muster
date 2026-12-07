//! Creation uses the same device route and authenticated RPC as every agent action.
use super::*;
pub(super) fn create(state: &mut State, ctx: &Ctx, input: app::OrcaCreate) {
    if state.agents.creating {
        return;
    }
    let Some(cli) = muster_core::apps::native_cli_request(&input.agent) else {
        state.toast("Choose a supported CLI provider", true);
        return;
    };
    if !state
        .reachable_service_devices()
        .iter()
        .any(|d| d.device_id == input.device_id)
        || input.directory.trim().is_empty()
    {
        state.toast("Choose an available device, CLI agent and directory", true);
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
            if !input.catboss_model.is_empty()
                && !info.services.iter().any(|s| s == muster_proto::CLI_CATBOSS)
            {
                return Err(Error::Unavailable(
                    "Update Muster on this device to use CatBoss CLI sessions".into(),
                ));
            }
            if !input.model.is_empty()
                && !info
                    .services
                    .iter()
                    .any(|s| s == muster_proto::CLI_CREATE_MODEL)
            {
                return Err(Error::Unavailable(
                    "Update Muster on this device to choose a model when creating".into(),
                ));
            }
            let capability = format!("agent.{}.v1", cli.provider);
            let specific = info.services.contains(&capability);
            if !specific && !info.services.iter().any(|s| s == "agent.orca.v1") {
                return Err(Error::Unavailable(
                    "Update Muster on this device to use its built-in CLI session manager".into(),
                ));
            }
            let Resp::OpResult(op) = unary(
                &client,
                Req::OrcaCreate(v1::OrcaCreateRequest {
                    op_id,
                    directory: input.directory,
                    agent: if specific { cli.provider } else { cli.agent }.into(),
                    // A session opened from the UI has no external task
                    // behind it, so there is no per-task environment to pass.
                    env: Default::default(),
                    catboss_model: input.catboss_model,
                    model: input.model,
                    ..Default::default()
                }),
            )
            .await?
            else {
                return Err(unexpected());
            };
            if !matches!(
                op.status(),
                v1::op_result::Status::Applied | v1::op_result::Status::Duplicate
            ) {
                return Err(Error::Unavailable(if op.message.is_empty() {
                    "Creation was not confirmed; refresh before creating again".into()
                } else {
                    op.message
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
                .ok_or_else(|| {
                    Error::Unavailable(
                        "Session created; refresh the session list to open it".into(),
                    )
                })?;
            session.device_id = device.clone();
            Ok(session)
        }
        .await;
        Msg::OrcaCreated {
            network,
            device,
            result,
        }
    });
}
