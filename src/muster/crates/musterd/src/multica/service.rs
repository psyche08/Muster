//! Workspace-selected service policy. Never turns a peer into a local owner.
use crate::{Daemon, Error};
use muster_core::Permission;
use muster_proto::v1;
use muster_rpc::{Context, Principal};

pub(crate) fn authorize(
    daemon: &Daemon,
    ctx: &Context,
    workspace: Option<&str>,
    control: bool,
) -> Result<(), Error> {
    let Principal::Remote(peer) = ctx.principal else {
        return Ok(());
    };
    let permission = Permission::Multica {
        workspace: workspace.map(str::to_owned),
        control,
    };
    if !muster_core::authorize(
        daemon.roster().read().unwrap().state(),
        &peer,
        &permission,
        &daemon.policy().read().unwrap(),
        &crate::desk::target(daemon, control && daemon.platform().locked()),
    )
    .is_allow()
    {
        return Err(Error::Unauthorized(muster_agent::display!(
            daemon_errors::MULTICA_WORKSPACE_ACCESS_DENIED
        )));
    }
    Ok(())
}

pub(crate) async fn configure(
    daemon: &Daemon,
    ctx: &Context,
    request: v1::MulticaServiceRequest,
) -> Result<v1::MulticaService, Error> {
    let local = matches!(ctx.principal, Principal::Local);
    let action = v1::multica_service_request::Action::try_from(request.action).map_err(|_| {
        Error::Invalid(muster_agent::display!(
            daemon_errors::UNKNOWN_MULTICA_SERVICE_ACTION
        ))
    })?;
    if action == v1::multica_service_request::Action::Save {
        if !local {
            return Err(Error::Unauthorized(muster_agent::display!(
                daemon_errors::MULTICA_SHARING_MANAGED_HOST
            )));
        }
        if request.workspaces.len() > 1000
            || request
                .workspaces
                .iter()
                .any(|id| id.is_empty() || id.len() > 128)
        {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::SELECT_VALID_MULTICA_WORKSPACES
            )));
        }
        let selected: std::collections::BTreeSet<_> = request.workspaces.into_iter().collect();
        if request.offered {
            if selected.is_empty() {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::SELECT_AT_LEAST_ONE_WORKSPACE_BEFORE
                )));
            }
            let page = daemon
                .multica
                .browse(v1::MulticaBrowseRequest::default())
                .await?;
            if selected
                .iter()
                .any(|id| !page.workspaces.iter().any(|w| &w.id == id))
            {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::SELECTED_MULTICA_WORKSPACE_NO_LONGER_AVAILABLE
                )));
            }
        }
        let mut policy = daemon.policy().write().unwrap();
        let mut updated = policy.clone();
        updated.offer_multica = request.offered;
        updated.multica_workspaces = selected;
        daemon.store().set_policy(&updated)?;
        *policy = updated;
        let _ = daemon.changed.send(());
    }
    let policy = daemon.policy().read().unwrap().clone();
    let view = authorize(daemon, ctx, None, false).is_ok();
    // This protocol version exposes the read-only workbench. A stored control
    // grant does not advertise an operation path that has not been accepted.
    let control = false;
    let (message, message_text) = if view {
        Default::default()
    } else {
        muster_agent::display!(multica_daemon::SERVICE_NOT_SHARED).split()
    };
    Ok(v1::MulticaService {
        version: 1,
        offered: local && policy.offer_multica || !local && view,
        can_view: view,
        can_control: control,
        can_manage: local,
        workspaces: if local || view {
            policy.multica_workspaces.into_iter().collect()
        } else {
            Vec::new()
        },
        message,
        message_text,
    })
}
