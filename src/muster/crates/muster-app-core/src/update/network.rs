//! Devices, the network, administration, the browser and the desktop app.

use super::*;
use crate::daemon_text::Shown;
use muster_i18n::t;

pub(super) fn browser_result(response: Resp) -> Result<v1::OpResult, Error> {
    match response {
        Resp::OpResult(r) => Ok(r),
        _ => Err(unexpected()),
    }
}

pub(super) fn browser_setup(state: &mut State, ctx: &Ctx, install: bool) {
    if state.browser.busy || state.browser.device.is_empty() {
        return;
    }
    if install && !state.browser.local {
        state.toast(t!(network::INSTALL_EXTENSION_ON_TARGET), true);
        return;
    }
    state.browser.busy = true;
    let device = state.browser.device.clone();
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    spawn(ctx, async move {
        let result = async {
            let client = backend.client_for(&device, &self_id).await?;
            match client
                .call(Req::BrowserSetup(v1::BrowserSetupRequest { install }))
                .await?
            {
                Resp::BrowserStatus(s) => Ok(s),
                _ => Err(unexpected()),
            }
        }
        .await;
        Msg::BrowserStatus { device, result }
    });
}

/// Runs a network/policy request on `device`; remote admin requests go
/// through local authentication first (a presence proof).
pub(super) fn admin_request(
    state: &mut State,
    ctx: &Ctx,
    what: &'static str,
    device: String,
    req: Req,
) {
    let self_id = state.self_id.clone();
    let remote = !state.is_self(&device);
    if remote && musterd::handler::needs_presence(&req) {
        let ctx_backend = ctx.backend.clone();
        spawn(ctx, async move {
            match ctx_backend.client_for(&device, &self_id).await {
                Ok(client) => {
                    let call_id = client.next_id();
                    let message = muster_proto::presence_message(call_id, &req);
                    Msg::PresenceNeeded {
                        response_origin: None,
                        what,
                        device,
                        call_id,
                        request: Box::new(req),
                        message,
                    }
                }
                Err(error) => Msg::Done {
                    what,
                    result: Err(error),
                },
            }
        });
        return;
    }
    state.busy += 1;
    let backend = ctx.backend.clone();
    spawn(ctx, async move {
        let result = async {
            let client = backend.client_for(&device, &self_id).await?;
            match unary(&client, req).await? {
                Resp::NetworkStatus(status) => Ok(Some(status)),
                Resp::Ack(_) | Resp::PresenceInfo(_) => Ok(None),
                Resp::Policy(_) | Resp::OpResult(_) => Ok(None),
                _ => Err(unexpected()),
            }
        }
        .await;
        Msg::Done { what, result }
    });
}

pub(super) fn load_basics(state: &mut State, ctx: &Ctx) {
    let local = ctx.backend.local();
    let c = local.clone();
    spawn(ctx, async move {
        Msg::Info(
            match unary(&c, Req::DeviceInfo(v1::DeviceInfoRequest {})).await {
                Ok(Resp::DeviceInfo(info)) => Ok(info),
                Ok(_) => Err(unexpected()),
                Err(e) => Err(e),
            },
        )
    });
    let c = local.clone();
    spawn(ctx, async move {
        match unary(&c, Req::NetworkStatus(v1::NetworkStatusRequest {})).await {
            Ok(Resp::NetworkStatus(status)) => Msg::Network(status),
            other => Msg::Done {
                what: "status",
                result: other.map(|_| None),
            },
        }
    });
    load_pending(ctx);
    let c = local;
    spawn(ctx, async move {
        Msg::Policy(
            match unary(&c, Req::PolicyGet(v1::PolicyGetRequest {})).await {
                Ok(Resp::Policy(policy)) => Ok(policy),
                Ok(_) => Err(unexpected()),
                Err(e) => Err(e),
            },
        )
    });
    if state.device_watch.is_none() {
        let (watch, token) = state.new_watch();
        state.device_watch = Some(watch);
        let tx = ctx.tx.clone();
        let local = ctx.backend.local();
        tokio::spawn(async move {
            loop {
                let Ok(mut call) = local
                    .start(Req::DeviceWatch(v1::DeviceWatchRequest {}))
                    .await
                else {
                    return;
                };
                loop {
                    tokio::select! {
                        _ = token.cancelled() => { call.cancel().await; return; }
                        ev = call.events.recv() => match ev {
                            Some(v1::event::Ev::NetworkStatus(s)) => { let _ = tx.send(loop_message(Msg::Network(s))); }
                            Some(v1::event::Ev::DeviceState(s)) => { let _ = tx.send(loop_message(Msg::DeviceState(s))); }
                            Some(v1::event::Ev::Policy(p)) => { let _ = tx.send(loop_message(Msg::Policy(Ok(p)))); }
                            Some(_) => {}
                            None => break,
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });
    }
    // Sharing and this Mac's displays (ADR 0017): beside the device watch,
    // on a macOS desktop.
    super::desk::open_watch(state, ctx);
    super::monitors::open_watch(state, ctx);
}

pub(super) fn load_pending(ctx: &Ctx) {
    let c = ctx.backend.local();
    spawn(ctx, async move {
        match unary(&c, Req::NetworkPending(v1::NetworkPendingRequest {})).await {
            Ok(Resp::PendingJoins(p)) => Msg::Pending(p.joins),
            _ => Msg::Pending(Vec::new()),
        }
    });
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
const VIEWER_UPDATES: &str = "gpui-automatic-updates";

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) fn init_desktop_updates(state: &mut State, ctx: &Ctx) {
    use crate::desktop_update::{self, Product};
    use app::desktop_update_action::Action;
    if !state.desktop_update.supported {
        return;
    }
    if ctx.shell.desktop_product() == Product::Muster {
        state.desktop_update.test_updates = desktop_update::test_updates();
        return;
    }
    if let Some(reason) = desktop_update::gpui_unavailable() {
        state.desktop_update = app::DesktopUpdateView {
            status: reason.into(),
            ..Default::default()
        };
        return;
    }
    let enabled = ctx
        .cache
        .get::<app::DesktopUpdateAction>(VIEWER_UPDATES)
        .is_none_or(|a| a.action() == Action::AutoOn);
    if enabled {
        enable_auto_update(state, ctx);
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn enable_auto_update(state: &mut State, ctx: &Ctx) {
    state.desktop_update.automatic = true;
    let schedule = &mut state.auto_update;
    schedule.generation += 1;
    schedule.install_failed = false;
    let first = crate::desktop_update::auto::FIRST_CHECK;
    schedule.next_check = Some(std::time::Instant::now() + first);
    schedule_update_tick(ctx, schedule.generation, first);
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) fn desktop_update_intent(
    state: &mut State,
    ctx: &Ctx,
    action: app::DesktopUpdateAction,
) {
    use app::desktop_update_action::Action;
    if !state.desktop_update.supported {
        return;
    }
    if matches!(action.action(), Action::AutoOn | Action::AutoOff)
        && ctx.shell.desktop_product() == crate::desktop_update::Product::Gpui
        && let Err(error) = ctx.cache.put_durable(VIEWER_UPDATES.into(), &action)
    {
        state.toast(error.shown(), true);
    }
    let action = Action::try_from(action.action);
    if matches!(action, Ok(Action::Download | Action::Install)) {
        refresh_test_updates(state);
    }
    match action {
        Ok(Action::Check) if state.desktop_update.can_check => begin_update_check(state, ctx, true),
        Ok(Action::Download) if state.desktop_update.can_download => {
            let Some(candidate) = state.update_candidate.take() else {
                return;
            };
            state.desktop_update.status = "downloading".into();
            state.desktop_update.can_check = false;
            state.desktop_update.can_download = false;
            spawn(ctx, async {
                Msg::UpdateDownloaded(
                    tokio::task::spawn_blocking(move || candidate.download())
                        .await
                        .unwrap_or_else(|e| Err(e.to_string())),
                )
            });
        }
        Ok(Action::Install) if state.desktop_update.can_install => {
            if !state.can_restart_desktop() {
                state.desktop_update.error = t!(network::FINISH_BEFORE_UPDATE);
                return;
            }
            begin_update_install(state, ctx, false);
        }
        Ok(Action::AutoOn) if !state.desktop_update.automatic => enable_auto_update(state, ctx),
        Ok(Action::AutoOff) if state.desktop_update.automatic => {
            state.desktop_update.automatic = false;
            state.auto_update.generation += 1;
            state.auto_update.next_check = None;
        }
        Ok(Action::TestOn) => change_test_updates(state, ctx, true),
        Ok(Action::TestOff) => change_test_updates(state, ctx, false),
        _ => {}
    }
}

/// Changes whether this PC takes test versions (ADR 0021). No check, download
/// or install runs meanwhile: each of them reads the choice.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn change_test_updates(state: &mut State, ctx: &Ctx, on: bool) {
    let update = &mut state.desktop_update;
    if !update.can_check || update.test_updates != Some(!on) {
        return;
    }
    update.can_check = false;
    update.can_download = false;
    update.can_install = false;
    spawn(ctx, async move {
        // Blocks while Windows shows its own approval.
        let change =
            tokio::task::spawn_blocking(move || crate::desktop_update::set_test_updates(on));
        Msg::TestUpdates(change.await.unwrap_or_else(|e| Err(e.to_string())))
    });
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) fn refresh_test_updates(state: &mut State) {
    if state.desktop_update.test_updates.is_some() {
        observe_test_updates(state, crate::desktop_update::test_updates_allowed());
    }
}

/// The permission can also change outside this window. What was found or
/// downloaded under the old one no longer counts: the service might refuse it
/// after Muster has closed for the installation.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) fn observe_test_updates(state: &mut State, now: Option<bool>) {
    let update = &mut state.desktop_update;
    let (Some(before), Some(now)) = (update.test_updates, now) else {
        return;
    };
    // A step under way reads the permission itself; look again after it.
    if before == now || !update.can_check {
        return;
    }
    log::info!("test updates were changed outside this window");
    update.test_updates = Some(now);
    update.status = "idle".into();
    update.version.clear();
    update.error.clear();
    update.can_download = false;
    update.can_install = false;
    state.update_candidate = None;
    state.update_prepared = None;
    if let Some(next) = &mut state.auto_update.next_check {
        *next = std::time::Instant::now();
    }
}

/// A new choice changes which version is the newest, so it checks at once. A
/// person who declines the approval keeps the old one, and what was found or
/// downloaded with it.
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) fn msg_test_updates(state: &mut State, ctx: &Ctx, result: Result<bool, String>) {
    let before = state.desktop_update.test_updates;
    if let Ok(on) = result {
        state.desktop_update.test_updates = Some(on);
        if before != Some(on) {
            log::info!("test updates turned {}", if on { "on" } else { "off" });
            begin_update_check(state, ctx, true);
            return;
        }
    }
    let update = &mut state.desktop_update;
    update.can_check = true;
    update.can_download = state.update_candidate.is_some();
    update.can_install = state.update_prepared.is_some();
    if let Err(error) = result {
        log::warn!("test updates could not be changed: {error}");
        update.error = t!(desktop_update::TEST_UPDATES_NOT_CHANGED, error = error);
    }
}

/// `attended`: the person pressed Check, so a Windows Installer patch that
/// failed earlier is offered again (ADR 0021).
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn begin_update_check(state: &mut State, ctx: &Ctx, attended: bool) {
    let product = ctx.shell.desktop_product();
    state.desktop_update.error.clear();
    state.desktop_update.version.clear();
    state.desktop_update.status = "checking".into();
    state.desktop_update.can_check = false;
    state.desktop_update.can_install = false;
    state.desktop_update.can_download = false;
    state.update_candidate = None;
    state.update_prepared = None;
    spawn(ctx, async move {
        Msg::UpdateChecked(
            tokio::task::spawn_blocking(move || {
                crate::desktop_update::check_product(product, attended)
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string())),
        )
    });
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn begin_update_install(state: &mut State, ctx: &Ctx, unattended: bool) {
    state.desktop_update.error.clear();
    state.desktop_update.status = "waiting".into();
    state.desktop_update.can_check = false;
    state.desktop_update.can_install = false;
    let client = ctx.backend.local();
    spawn(ctx, async move {
        Msg::UpdateLease(crate::desktop_update::Lease::acquire(client, unattended).await)
    });
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn schedule_update_tick(ctx: &Ctx, generation: u64, after: std::time::Duration) {
    spawn(ctx, async move {
        tokio::time::sleep(after).await;
        Msg::UpdateTick(generation)
    });
}

/// Takes the next unattended step, if one is due, through the same actions
/// as the Settings buttons.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn advance_auto_update(state: &mut State, ctx: &Ctx) {
    use crate::desktop_update::auto;
    use app::desktop_update_action::Action;
    if !state.desktop_update.supported || !state.desktop_update.automatic {
        return;
    }
    refresh_test_updates(state);
    let now = std::time::Instant::now();
    let seen = auto::Observed {
        can_check: state.desktop_update.can_check,
        can_download: state.desktop_update.can_download && state.update_candidate.is_some(),
        can_install: state.desktop_update.can_install && state.update_prepared.is_some(),
        quiet: state.can_update_unattended(),
    };
    match auto::step(&state.auto_update, now, &seen) {
        auto::Step::Check => {
            state.auto_update.next_check = Some(now + auto::CHECK_EVERY);
            state.auto_update.install_failed = false;
            begin_update_check(state, ctx, false);
        }
        auto::Step::Download => desktop_update_intent(state, ctx, action(Action::Download)),
        auto::Step::Install => {
            log::info!("installing the downloaded update unattended");
            begin_update_install(state, ctx, true);
        }
        // Downloaded, but a send, terminal, Locked Use or the cover is
        // active here: install once it ends.
        auto::Step::Wait
            if seen.can_install && !seen.quiet && !state.auto_update.install_failed =>
        {
            state.desktop_update.status = "deferred".into();
        }
        auto::Step::Wait => {}
    }
    fn action(action: Action) -> app::DesktopUpdateAction {
        app::DesktopUpdateAction {
            action: action as i32,
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) fn msg_update_tick(state: &mut State, ctx: &Ctx, generation: u64) {
    if generation != state.auto_update.generation || !state.desktop_update.automatic {
        return;
    }
    advance_auto_update(state, ctx);
    schedule_update_tick(ctx, generation, crate::desktop_update::auto::TICK);
}

pub(super) fn intent_open_browser(state: &mut State, ctx: &Ctx, open: app::OpenBrowser) {
    if state.browser.busy || state.presence.is_some() {
        state.toast(t!(network::WAIT_FOR_OPERATION), true);
        return;
    }
    let devices = state.service_devices();
    let wanted = if open.device.is_empty() {
        state.target()
    } else {
        open.device
    };
    let matches: Vec<_> = devices
        .iter()
        .filter(|m| m.device_id == wanted || m.name == wanted)
        .collect();
    if matches.len() != 1 {
        state.toast(t!(network::CHOOSE_BROWSER_DEVICE), true);
        return;
    }
    let member = matches[0];
    state.browser = app::BrowserView {
        device: member.device_id.clone(),
        local: member.is_self,
        draft: if open.draft.is_empty() {
            "{\"op\":\"tabs\"}".into()
        } else {
            open.draft
        },
        ..Default::default()
    };
    state.go(Screen::Browser);
    browser_setup(state, ctx, false);
}

pub(super) fn intent_browser_run(state: &mut State, ctx: &Ctx, r: app::BrowserRun) {
    if state.browser.busy || state.presence.is_some() || !state.foreground {
        return;
    }
    if let Err(error) = musterd::browser::parse(&r.json) {
        state.toast(error.shown(), true);
        return;
    }
    state.browser.draft = r.json.clone();
    state.browser.result.clear();
    state.browser.busy = true;
    let device = state.browser.device.clone();
    let remote = !state.is_self(&device);
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    let request = Req::BrowserCall(v1::BrowserCallRequest {
        op_id: state.op_id(),
        json: r.json,
    });
    spawn(ctx, async move {
        let result = async {
            let client = backend.client_for(&device, &self_id).await?;
            if remote {
                let call_id = client.next_id();
                return Ok(Msg::PresenceNeeded {
                    response_origin: None,
                    what: "browser",
                    device: device.clone(),
                    call_id,
                    message: muster_proto::presence_message(call_id, &request),
                    request: Box::new(request),
                });
            }
            let response = client.call(request).await?;
            Ok(Msg::BrowserResult {
                device: device.clone(),
                result: browser_result(response),
            })
        }
        .await;
        result.unwrap_or_else(|error| Msg::BrowserResult {
            device,
            result: Err(error),
        })
    });
}

pub(super) fn intent_create_network(state: &mut State, ctx: &Ctx, c: app::CreateNetwork) {
    admin_request(
        state,
        ctx,
        "create",
        String::new(),
        Req::NetworkCreate(v1::NetworkCreateRequest {
            name: c.name,
            vnet_cidr: c.vnet_cidr,
        }),
    );
}

pub(super) fn intent_show_invite(state: &mut State, ctx: &Ctx, i: app::ShowInvite) {
    if !state.can_invite() {
        state.toast(t!(network::ADMIN_ONLY_INVITE), true);
        return;
    }
    state.invite = None;
    state.go(Screen::Invite);
    let c = ctx.backend.local();
    spawn(ctx, async move {
        Msg::Invite(
            match unary(
                &c,
                Req::NetworkInvite(v1::NetworkInviteRequest {
                    ttl_secs: i.ttl_secs,
                }),
            )
            .await
            {
                Ok(Resp::InviteText(t)) => Ok(t),
                Ok(_) => Err(unexpected()),
                Err(e) => Err(e),
            },
        )
    });
}

pub(super) fn intent_join_network(state: &mut State, ctx: &Ctx, j: app::JoinNetwork) {
    if j.invite_text.trim().is_empty() {
        effect(
            state,
            ctx,
            EffectKind::ScanQr,
            app::effect::Ef::ScanQr(app::ScanQr {}),
        );
        return;
    }
    state.go(Screen::Join);
    state.join = app::JoinView {
        phase: "connecting".into(),
        message: String::new(),
    };
    let tx = ctx.tx.clone();
    let local = ctx.backend.local();
    tokio::spawn(async move {
        let result = async {
            let mut call = local
                .start(Req::NetworkJoin(v1::NetworkJoinRequest {
                    invite_text: j.invite_text.trim().to_string(),
                    device_name: j.device_name,
                    device_kind: j.device_kind,
                }))
                .await?;
            while let Some(ev) = call.events.recv().await {
                if let v1::event::Ev::JoinProgress(p) = ev {
                    let phase = match v1::join_progress::Phase::try_from(p.phase) {
                        Ok(v1::join_progress::Phase::Connecting) => "connecting",
                        Ok(v1::join_progress::Phase::WaitingApproval) => "waiting_approval",
                        Ok(v1::join_progress::Phase::Joined) => "joined",
                        _ => "failed",
                    };
                    let _ = tx.send(loop_message(Msg::JoinProgress(phase.into(), p.message)));
                }
            }
            match call.finish().await? {
                Resp::NetworkStatus(s) => Ok(s),
                _ => Err(unexpected()),
            }
        }
        .await;
        let _ = tx.send(loop_message(Msg::JoinDone(result)));
    });
}

pub(super) fn intent_decide_join(state: &mut State, ctx: &Ctx, d: app::DecideJoin) {
    admin_request(
        state,
        ctx,
        "decide",
        String::new(),
        Req::NetworkDecide(v1::NetworkDecideRequest {
            device_id: d.device_id,
            approve: d.approve,
            scopes: d.scopes,
            reason: d.reason,
        }),
    )
}

pub(super) fn intent_remove_device(state: &mut State, ctx: &Ctx, r: app::RemoveDevice) {
    admin_request(
        state,
        ctx,
        "remove",
        String::new(),
        Req::NetworkRemove(v1::NetworkRemoveRequest {
            device_id: r.device_id,
        }),
    )
}

pub(super) fn intent_set_scopes(state: &mut State, ctx: &Ctx, mut s: app::SetScopes) {
    // Multica control requires view. Module provider choices can stay dormant.
    if !s.scopes.iter().any(|scope| scope == "multica.view") {
        s.scopes.retain(|scope| scope != "multica.control");
    }
    // While a Basic grant remains selected, keep its hidden Advanced rules.
    if !s.clear_saved_port_rules
        && s.scopes.iter().any(|scope| scope == "net:*")
        && let Some(network) = &state.network
        && network.access_mode != "advanced"
        && let Some(member) = network.members.iter().find(|m| m.device_id == s.device_id)
    {
        s.scopes.extend(
            member
                .scopes
                .iter()
                .filter(|scope| scope.starts_with("net:") && *scope != "net:*")
                .cloned(),
        );
    }
    admin_request(
        state,
        ctx,
        "scopes",
        String::new(),
        Req::NetworkSetScopes(v1::NetworkSetScopesRequest {
            device_id: s.device_id,
            scopes: s.scopes,
            role: s.role,
        }),
    )
}

pub(super) fn intent_set_network_access_mode(
    state: &mut State,
    ctx: &Ctx,
    request: v1::NetworkSetAccessModeRequest,
) {
    admin_request(
        state,
        ctx,
        "network access mode",
        String::new(),
        Req::NetworkSetAccessMode(request),
    );
}

pub(super) fn edit_application_access(state: &mut State, edit: app::EditApplicationAccess) {
    let Some(policy) = state.policy.as_ref() else {
        return;
    };
    let id = edit.bundle_id.trim();
    if state.screen != Screen::Settings || id.is_empty() {
        return;
    }
    let list = state
        .application_access_draft
        .get_or_insert_with(|| policy.ax_allowlist.clone());
    if edit.enabled {
        if !list.iter().any(|bundle| bundle == id) {
            list.push(id.to_owned());
        }
    } else {
        list.retain(|bundle| bundle != id);
    }
    if *list == policy.ax_allowlist {
        state.application_access_draft = None;
    }
}

pub(super) fn intent_set_policy(state: &mut State, ctx: &Ctx, mut p: app::SetPolicy) {
    if let (Some(policy), Some(list)) = (&mut p.policy, &state.application_access_draft) {
        policy.ax_allowlist.clone_from(list);
    }
    // Settings loads its policy from the local daemon even after viewing another member.
    admin_request(
        state,
        ctx,
        "policy",
        state.self_id.clone(),
        Req::PolicySet(v1::PolicySetRequest {
            policy: p.policy,
            expected: None,
        }),
    );
}

pub(super) fn intent_select_device(state: &mut State, s: app::SelectDevice) {
    let known = state.is_self(&s.device_id)
        || state
            .network
            .as_ref()
            .is_some_and(|n| n.members.iter().any(|m| m.device_id == s.device_id));
    if !known {
        state.toast(t!(network::UNKNOWN_DEVICE), true);
        return;
    }
    state.selected = if state.is_self(&s.device_id) {
        String::new()
    } else {
        s.device_id
    };
    state.go(Screen::Device);
}

pub(super) fn intent_set_cover(state: &mut State, ctx: &Ctx, c: app::SetCover) {
    let device = if c.device_id.is_empty() || state.is_self(&c.device_id) {
        state.self_id.clone()
    } else {
        c.device_id.clone()
    };
    if state.is_self(&device) && !c.on && state.covered() {
        // Nobody drops this desktop's cover without being here.
        effect(
            state,
            ctx,
            EffectKind::Uncover,
            app::effect::Ef::LocalAuth(app::LocalAuth {
                reason: t!(network::UNCOVER_REASON),
            }),
        );
        return;
    }
    admin_request(
        state,
        ctx,
        "cover",
        device,
        Req::DeviceSetCover(v1::DeviceSetCoverRequest { on: c.on }),
    );
}

pub(super) fn intent_desktop_update_action(
    state: &mut State,
    ctx: &Ctx,
    action: app::DesktopUpdateAction,
) {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    desktop_update_intent(state, ctx, action);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = (state, ctx, action);
}

pub(super) fn intent_desktop_setup_action(
    state: &mut State,
    ctx: &Ctx,
    action: app::DesktopSetupAction,
) {
    use app::desktop_setup_action::Action;

    if state.embedded {
        return;
    }
    match Action::try_from(action.action) {
        Ok(Action::RetryVnet) => {
            if state.screen != Screen::Settings
                || state.busy > 0
                || !state
                    .self_info
                    .as_ref()
                    .and_then(|info| info.state.as_ref())
                    .is_some_and(|local| local.can_retry_vnet)
            {
                return;
            }
            state.busy += 1;
            let client = ctx.backend.local();
            spawn(ctx, async move {
                let result = match unary(
                    &client,
                    Req::NetworkRetryVnet(v1::NetworkRetryVnetRequest {}),
                )
                .await
                {
                    Ok(Resp::Ack(_)) => Ok(None),
                    Ok(_) => Err(unexpected()),
                    Err(error) => Err(error),
                };
                Msg::Done {
                    what: "vnet retry",
                    result,
                }
            });
        }
        _ if !state
            .self_info
            .as_ref()
            .is_some_and(|info| info.platform == "macos") => {}
        Ok(Action::Restart) => {
            if !state.can_restart_desktop() {
                state.desktop_setup_error = t!(network::FINISH_BEFORE_RESTART);
                return;
            }
            state.desktop_setup_error.clear();
            effect(
                state,
                ctx,
                EffectKind::DesktopHelper,
                app::effect::Ef::RestartDesktop(app::RestartDesktop {}),
            );
        }
        Ok(Action::Check) => {
            load_basics(state, ctx);
        }
        Ok(Action::Show) => state.desktop_setup_dismissed = false,
        Ok(Action::Dismiss) => state.desktop_setup_dismissed = true,
        Ok(Action::Install) => {
            state.desktop_setup_error.clear();
            effect(
                state,
                ctx,
                EffectKind::DesktopHelper,
                app::effect::Ef::AuthorizeDesktopHelper(app::AuthorizeDesktopHelper {}),
            );
        }
        Err(_) => {}
    }
}

/// The Terminals page's own request, not part of the setup dialog: macOS
/// Automation for the terminal source this Mac offers, and iTerm2's Python
/// API where that is the source. The daemon checks both and reports what is
/// still outstanding.
pub(super) fn intent_request_terminal_authorization(state: &mut State, ctx: &Ctx) {
    if state.embedded
        || state.busy > 0
        || !state
            .self_info
            .as_ref()
            .is_some_and(|i| i.platform == "macos")
    {
        return;
    }
    state.desktop_setup_error.clear();
    state.busy += 1;
    let client = ctx.backend.local();
    spawn(ctx, async move {
        let result = unary(
            &client,
            Req::DeviceRequestAutomation(v1::DeviceRequestAutomationRequest {}),
        )
        .await
        .map(|_| None);
        Msg::Done {
            what: "accessibility",
            result,
        }
    });
    effect(
        state,
        ctx,
        EffectKind::Other,
        app::effect::Ef::OpenUrl(app::OpenUrl {
            url: "x-apple.systempreferences:com.apple.preference.security?Privacy_Automation"
                .into(),
        }),
    );
}

pub(super) fn intent_request_accessibility(state: &mut State, ctx: &Ctx) {
    if ctx.backend.daemon().is_some() {
        log::debug!("accessibility is a desktop matter; ignored");
        return;
    }
    // Already granted: no system prompt and no Settings pane (ADR 0018).
    if state
        .self_info
        .as_ref()
        .and_then(|i| i.state.as_ref())
        .is_some_and(|s| s.accessibility == "granted")
    {
        log::debug!("accessibility already granted; not asking again");
        return;
    }
    state.busy += 1;
    let client = ctx.backend.local();
    spawn(ctx, async move {
        let result = async {
            unary(
                &client,
                Req::DeviceRequestAccessibility(v1::DeviceRequestAccessibilityRequest {}),
            )
            .await?;
            Ok(None)
        }
        .await;
        Msg::Done {
            what: "accessibility",
            result,
        }
    });
    // The prompt only appears once per denial; the pane is where the
    // user finishes.
    if state
        .self_info
        .as_ref()
        .is_some_and(|i| i.platform == "macos")
    {
        effect(
            state,
            ctx,
            EffectKind::Other,
            app::effect::Ef::OpenUrl(app::OpenUrl {
                url:
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
                        .into(),
            }),
        );
    }
}

/// Screen Recording is granted per process and musterd is the process that
/// captures, so the daemon raises the prompt. It appears once per denial, so
/// the pane is where the user finishes, exactly as for Accessibility.
pub(super) fn intent_request_screen_recording(state: &mut State, ctx: &Ctx) {
    if ctx.backend.daemon().is_some() {
        log::debug!("screen recording is a desktop matter; ignored");
        return;
    }
    state.desktop_setup_error.clear();
    state.busy += 1;
    let client = ctx.backend.local();
    spawn(ctx, async move {
        let result = unary(
            &client,
            Req::DeviceRequestScreenRecording(v1::DeviceRequestScreenRecordingRequest {}),
        )
        .await
        .map(|_| None);
        Msg::Done {
            what: "screen recording",
            result,
        }
    });
    if state
        .self_info
        .as_ref()
        .is_some_and(|i| i.platform == "macos")
    {
        effect(
            state,
            ctx,
            EffectKind::Other,
            app::effect::Ef::OpenUrl(app::OpenUrl {
                url:
                    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
                        .into(),
            }),
        );
    }
}

pub(super) fn intent_set_relay(state: &mut State, ctx: &Ctx, r: app::SetRelay) {
    let relay = r.relay.trim().to_string();
    if relay.is_empty() {
        state.toast(t!(network::RELAY_ADDRESS_REQUIRED), true);
        return;
    }
    state.busy += 1;
    match ctx.backend.daemon() {
        Some(daemon) => {
            let daemon = daemon.clone();
            spawn(ctx, async move {
                let result = daemon
                    .restart_node(&relay)
                    .await
                    .map(|_| None)
                    .map_err(|e| Error::Unavailable(e.to_string().into()));
                Msg::Done {
                    what: "relay",
                    result,
                }
            });
        }
        None => {
            let client = ctx.backend.local();
            spawn(ctx, async move {
                let result = async {
                    unary(
                        &client,
                        Req::DeviceSetRelay(v1::DeviceSetRelayRequest { relay }),
                    )
                    .await?;
                    Ok(None)
                }
                .await;
                Msg::Done {
                    what: "relay",
                    result,
                }
            });
        }
    }
}

pub(super) fn intent_set_push_token(state: &mut State, ctx: &Ctx, t: app::SetPushToken) {
    match ctx.backend.daemon() {
        Some(daemon) => {
            if let Err(error) = daemon.set_push_token(t.kind as u8, &t.token) {
                state.toast(format!("push token: {error}"), true);
            }
        }
        None => log::debug!("push tokens are for the embedded link; ignored"),
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) fn msg_update_checked(
    state: &mut State,
    ctx: &Ctx,
    result: Result<Option<crate::desktop_update::Candidate>, String>,
) {
    state.desktop_update.can_check = true;
    match result {
        Ok(Some(candidate)) => {
            state.desktop_update.version = candidate.version();
            state.desktop_update.status = "available".into();
            log::info!("desktop update check completed: available");
            state.desktop_update.can_download = true;
            state.update_candidate = Some(candidate);
        }
        Ok(None) => {
            state.desktop_update.status = "current".into();
            log::info!("desktop update check completed: current");
        }
        // Settings shows the error only while it is open; app.log keeps it
        // for the unattended checks nobody watches (ADR 0021).
        Err(e) => {
            log::warn!("desktop update check failed: {e}");
            state.desktop_update.status = "error".into();
            state.desktop_update.error = e;
        }
    }
    advance_auto_update(state, ctx);
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) fn msg_update_downloaded(
    state: &mut State,
    ctx: &Ctx,
    result: Result<crate::desktop_update::Prepared, String>,
) {
    state.desktop_update.can_check = true;
    match result {
        Ok(prepared) => {
            state.desktop_update.version = prepared.version();
            state.update_prepared = Some(Arc::new(prepared));
            state.desktop_update.status = "ready".into();
            state.desktop_update.can_install = true;
        }
        Err(e) => {
            let version = &state.desktop_update.version;
            log::warn!("desktop update download of {version} failed: {e}");
            state.desktop_update.status = "error".into();
            state.desktop_update.error = e;
        }
    }
    advance_auto_update(state, ctx);
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) fn msg_update_lease(
    state: &mut State,
    ctx: &Ctx,
    result: Result<crate::desktop_update::Lease, crate::desktop_update::LeaseError>,
) {
    use crate::desktop_update::LeaseError;
    match result {
        Ok(lease) => {
            state.update_lease = Some(lease);
            state.desktop_update.status = "installing".into();
            effect(
                state,
                ctx,
                EffectKind::PrepareUpdate,
                app::effect::Ef::PrepareDesktopUpdate(app::PrepareDesktopUpdate {}),
            );
        }
        // Work is in progress on this Mac: keep the downloaded update and
        // try again on the next tick, without an error (ADR 0021).
        Err(LeaseError::Busy(reason)) => {
            log::info!("unattended update deferred: {reason}");
            state.desktop_update.status = "deferred".into();
            state.desktop_update.can_check = true;
            state.desktop_update.can_install = state.update_prepared.is_some();
        }
        Err(LeaseError::Failed(error)) => {
            let version = &state.desktop_update.version;
            log::warn!("desktop update install of {version} could not start: {error}");
            state.desktop_update.status = "ready".into();
            state.desktop_update.error = error;
            state.desktop_update.can_check = true;
            state.desktop_update.can_install = state.update_prepared.is_some();
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(super) fn msg_update_applied(state: &mut State, ctx: &Ctx, result: Result<(), String>) {
    state.update_lease = None;
    let exit = result.is_ok();
    if let Err(e) = result {
        let version = &state.desktop_update.version;
        log::warn!("desktop update install of {version} failed: {e}");
        state.auto_update.install_failed = true;
        state.desktop_update.error = e;
        state.desktop_update.status = "error".into();
        state.desktop_update.can_check = true;
        state.desktop_update.can_install = state.update_prepared.is_some();
    }
    effect(
        state,
        ctx,
        EffectKind::Other,
        app::effect::Ef::FinishDesktopUpdate(app::FinishDesktopUpdate { exit }),
    );
}

pub(super) fn msg_info(state: &mut State, ctx: &Ctx, result: Result<v1::DeviceInfo, Error>) {
    match result {
        Ok(info) => {
            if state.self_id.is_empty() {
                state.self_id = info.device_id.clone();
            }
            if info.platform == "macos" {
                if let Some(device) = &info.state {
                    state.observe_desktop_permissions(device);
                }
            }
            let covered = info.state.as_ref().is_some_and(|s| s.covered);
            follow_cover(state, ctx, covered);
            state.self_info = Some(info);
        }
        Err(error) => state.toast(format!("daemon: {error}"), true),
    }
}

pub(super) fn msg_network(state: &mut State, ctx: &Ctx, status: v1::NetworkStatus) {
    let had = state.has_network();
    let previous_members: Vec<_> = state
        .network
        .as_ref()
        .map(|n| n.members.iter().map(|m| m.device_id.clone()).collect())
        .unwrap_or_default();
    let members_changed = previous_members
        != status
            .members
            .iter()
            .map(|m| m.device_id.clone())
            .collect::<Vec<_>>();
    // Members whose offline verdict changed: their sessions appear (after a
    // fresh load) or disappear.
    let offline = |status: Option<&v1::NetworkStatus>| -> Vec<(String, bool)> {
        status
            .map(|n| {
                n.members
                    .iter()
                    .map(|m| (m.device_id.clone(), crate::state::member_offline(m)))
                    .collect()
            })
            .unwrap_or_default()
    };
    let was_offline = offline(state.network.as_ref());
    let presence_changed = was_offline != offline(Some(&status));
    let returned: Vec<String> = status
        .members
        .iter()
        .filter(|m| {
            !crate::state::member_offline(m)
                && was_offline
                    .iter()
                    .any(|(device, off)| *off && *device == m.device_id)
        })
        .map(|m| m.device_id.clone())
        .collect();
    if status.pending_joins as usize != state.pending.len() {
        load_pending(ctx);
    }
    state.network = Some(status);
    super::manual_locked_use::watch(state, ctx);
    if !state.can_invite() {
        state.invite = None;
        state.stack.retain(|screen| *screen != Screen::Invite);
        if state.screen == Screen::Invite {
            state.screen = Screen::Agents;
        }
    }
    super::agents::rewatch_returned_member(state, ctx, &returned);
    let has = state.has_network();
    if has && !had && matches!(state.screen, Screen::Onboarding) {
        state.screen = Screen::Agents;
        state.stack.clear();
        state.agents.device_id = "*".into();
        open_agents(state, ctx);
    }
    if has && had && (members_changed || presence_changed) {
        match state.screen {
            Screen::Home | Screen::Agents => open_agents(state, ctx),
            _ if state.workspace() == Screen::Agents => load_catalog(state, ctx),
            Screen::Terminals if presence_changed => super::terminals::open_terminals(state, ctx),
            _ if presence_changed && state.workspace() == Screen::DesktopChats => {
                super::desktop_chats::load_desktop_chats(state, ctx)
            }
            _ => {}
        }
    }
    if !has && !matches!(state.screen, Screen::Onboarding | Screen::Join) {
        state.screen = Screen::Onboarding;
        state.stack.clear();
        state.selected.clear();
    }
}

pub(super) fn msg_device_state(state: &mut State, ctx: &Ctx, s: v1::DeviceState) {
    if state
        .self_info
        .as_ref()
        .is_some_and(|i| i.platform == "macos")
    {
        state.observe_desktop_permissions(&s);
    }
    let covered = s.covered;
    if let Some(info) = &mut state.self_info {
        info.state = Some(s);
    }
    follow_cover(state, ctx, covered);
}

pub(super) fn msg_pending(state: &mut State, ctx: &Ctx, p: Vec<v1::PendingJoin>) {
    // A device that just scanned the invite: the admin is usually
    // still looking at the QR code, so bring the approval into view
    // and say who is waiting.
    let known: std::collections::HashSet<&str> =
        state.pending.iter().map(|j| j.device_id.as_str()).collect();
    let new: Vec<_> = p
        .iter()
        .filter(|j| !known.contains(j.device_id.as_str()))
        .cloned()
        .collect();
    state.pending = p;
    for join in new {
        let name = if join.name.is_empty() {
            join.fingerprint.clone()
        } else {
            join.name.clone()
        };
        state.toast(t!(network::JOIN_WAITING, name = name), false);
        if crate::desktop_alerts::join(state, ctx, &join) {
            continue;
        }
        effect(
            state,
            ctx,
            EffectKind::Other,
            app::effect::Ef::Notify(app::Notify {
                title: t!(network::JOIN_REQUEST),
                body: t!(
                    network::JOIN_REQUEST_BODY,
                    name = name,
                    fingerprint = join.fingerprint
                ),
                session: String::new(),
            }),
        );
    }
    if !state.pending.is_empty() && matches!(state.screen, Screen::Invite) {
        state.back();
    }
}

pub(super) fn msg_browser_status(
    state: &mut State,
    device: String,
    result: Result<v1::BrowserStatus, Error>,
) {
    if state.browser.device != device {
        return;
    }
    state.browser.busy = false;
    match result {
        Ok(status) => state.browser.status = Some(status),
        Err(error) => state.browser.result = error.to_string(),
    }
}

pub(super) fn msg_browser_result(
    state: &mut State,
    device: String,
    result: Result<v1::OpResult, Error>,
) {
    if state.browser.device != device {
        return;
    }
    state.browser.busy = false;
    state.browser.result = match result {
        Ok(r)
            if matches!(
                v1::op_result::Status::try_from(r.status),
                Ok(v1::op_result::Status::Applied | v1::op_result::Status::Duplicate)
            ) =>
        {
            r.result_id
        }
        Ok(r) => format!(
            "{:?}: {}",
            v1::op_result::Status::try_from(r.status),
            r.message
        ),
        Err(e) => e.to_string(),
    };
}

pub(super) fn msg_invite(state: &mut State, result: Result<v1::InviteText, Error>) {
    match result {
        Ok(invite) => {
            if !state.can_invite() {
                return;
            }
            state.invite = Some(app::InviteView {
                text: invite.text,
                expires_unix: invite.expires_unix,
            })
        }
        Err(error) => {
            state.toast(format!("invite: {error}"), true);
            state.back();
        }
    }
}

pub(super) fn msg_join_done(
    state: &mut State,
    ctx: &Ctx,
    result: Result<v1::NetworkStatus, Error>,
) {
    match result {
        Ok(status) => {
            state.join = app::JoinView {
                phase: "joined".into(),
                message: status.name.clone(),
            };
            state.network = Some(status);
            super::manual_locked_use::watch(state, ctx);
            state.screen = Screen::Agents;
            state.stack.clear();
            state.agents.device_id = "*".into();
            open_agents(state, ctx);
            load_basics(state, ctx);
        }
        Err(error) => {
            state.join = app::JoinView {
                phase: "failed".into(),
                message: error.to_string(),
            };
        }
    }
}

pub(super) fn msg_done(
    state: &mut State,
    ctx: &Ctx,
    what: &'static str,
    result: Result<Option<v1::NetworkStatus>, Error>,
) {
    if what == "accessibility" {
        state.desktop_setup_error = result
            .as_ref()
            .err()
            .map(ToString::to_string)
            .unwrap_or_default();
    }
    state.busy = state.busy.saturating_sub(1);
    match result {
        Ok(Some(status)) => {
            state.network = Some(status);
            super::manual_locked_use::watch(state, ctx);
            if what == "create" {
                state.screen = Screen::Agents;
                state.stack.clear();
                state.agents.device_id = "*".into();
                open_agents(state, ctx);
                load_basics(state, ctx);
            }
        }
        Ok(None) => {
            if what == "native terminal" {
                state.toast(t!(network::NATIVE_WINDOW_OPENED), false);
            }
            if matches!(
                what,
                "relay" | "accessibility" | "Presence enrollment" // i18n: operation tag
            ) {
                load_basics(state, ctx);
            }
        }
        Err(error) => {
            if what == "Forced mask" // i18n: operation tag
                || what == "admin"
            {
                super::device_blackout::failed(state, None);
            }
            state.toast(format!("{what}: {error}"), true)
        }
    }
    if what == "vnet retry" {
        load_basics(state, ctx);
    }
    if what == "decide" {
        load_pending(ctx);
    }
    if what == "policy" {
        let c = ctx.backend.local();
        spawn(ctx, async move {
            Msg::Policy(
                match unary(&c, Req::PolicyGet(v1::PolicyGetRequest {})).await {
                    Ok(Resp::Policy(policy)) => Ok(policy),
                    Ok(_) => Err(unexpected()),
                    Err(e) => Err(e),
                },
            )
        });
    }
}

/// Sends this device's diagnostics (the shell read them, e.g. its iOS
/// performance log) to a member, whose daemon saves them under
/// /tmp/muster-reports and answers with the path.
pub(super) fn intent_upload_diagnostics(state: &mut State, ctx: &Ctx, u: app::UploadDiagnostics) {
    let name = state
        .network
        .as_ref()
        .and_then(|n| n.members.iter().find(|m| m.device_id == u.device_id))
        .map(|m| m.name.clone())
        .unwrap_or_else(|| u.device_id.chars().take(8).collect());
    if u.data.is_empty() || u.data.len() > muster_proto::MAX_DIAGNOSTICS {
        state.toast(
            t!(
                network::LOG_SIZE_LIMIT,
                max_mb = muster_proto::MAX_DIAGNOSTICS / (1024 * 1024)
            ),
            true,
        );
        return;
    }
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    spawn(ctx, async move {
        let result = tokio::time::timeout(Duration::from_secs(60), async {
            let client = backend.client_for(&u.device_id, &self_id).await?;
            match unary(
                &client,
                Req::DiagnosticsUpload(v1::DiagnosticsUploadRequest {
                    kind: u.kind,
                    data: u.data,
                }),
            )
            .await?
            {
                Resp::DiagnosticsSaved(saved) => Ok(saved.path),
                _ => Err(unexpected()),
            }
        })
        .await
        .unwrap_or_else(|_| Err(Error::Unavailable(t!(network::UPLOAD_TIMED_OUT).into())));
        Msg::DiagnosticsUploaded { name, result }
    });
}

pub(super) fn msg_diagnostics_uploaded(
    state: &mut State,
    name: String,
    result: Result<String, Error>,
) {
    match result {
        Ok(path) => state.toast(t!(network::LOG_SENT, name = name, path = path), false),
        Err(error) => state.toast(t!(network::LOG_NOT_SENT, name = name, error = error), true),
    }
}

#[cfg(target_os = "macos")]
pub(super) fn orca_history(state: &mut State, home: &std::path::Path, enabled: bool) {
    if crate::orca_history::set(home, enabled).is_err() {
        state.toast(t!(network::ORCA_HISTORY_NOT_SAVED), true);
    }
    state.orca_separate_history = crate::orca_history::enabled(home);
}
